import CoreGraphics
import Foundation
import PerryBrain

extension PreparedWindow {
    init(_ target: ScreenWindowTarget) {
        self.init(
            bundleID: target.bundleID, processID: target.processID, windowID: target.windowID,
            connectionGeneration: target.connectionGeneration
        )
    }
}

struct PreparedChangeWatch: Sendable {
    let count: @Sendable () -> Int?
    let release: @Sendable () -> Void

    static func observing(_ monitor: AXAppChangeMonitor) -> PreparedChangeWatch {
        PreparedChangeWatch(count: { monitor.changeCount }, release: { monitor.release() })
    }

    /// Arms off the caller's thread because AX observer setup can wait on a hung app. The count is nil until it is armed.
    static func accessibility(pid: Int32) -> PreparedChangeWatch {
        let watch = PreparedAXWatch(pid: pid)
        return PreparedChangeWatch(count: { watch.count }, release: { watch.release() })
    }
}

private final class PreparedAXWatch: @unchecked Sendable {
    private let monitor = AXAppChangeMonitor()
    private let lock = NSLock()
    private var armed = false
    private var released = false

    init(pid: Int32) {
        Task.detached(priority: .utility) { [self] in arm(pid) }
    }

    private func arm(_ pid: Int32) {
        let ok = monitor.arm(pid: pid) != nil
        let abandoned = lock.withLock {
            armed = ok && !released
            return released
        }
        if abandoned { monitor.release() }
    }

    var count: Int? {
        lock.lock()
        defer { lock.unlock() }
        return armed ? monitor.changeCount : nil
    }

    func release() {
        lock.withLock {
            released = true
            armed = false
        }
        monitor.release()
    }
}

/// What the ordinary, model-driven path is about to do. Typed text is turned into a digest on arrival and never kept.
enum PreparedOrdinary: Sendable, Equatable {
    case click(label: String?, at: CGPoint?)
    case type(String, label: String?, at: CGPoint?)
    case other

    init(_ operation: ComputerAction.Operation, label: String?, at point: ComputerCoordinates?) {
        let location = point.map { CGPoint(x: $0.x, y: $0.y) }
        switch operation {
        case .click: self = .click(label: label, at: location)
        case .typeText(let text, _): self = .type(text, label: label, at: location)
        case .setValue(let value, _): self = .type(value, label: label, at: location)
        default: self = .other
        }
    }
}

/// Counts only. Armed intents resolve against the next ordinary click, so every ratio comes from a rule that was bound
/// before its target existed. Clicks nobody prepared for appear in `clicks` and nowhere else.
struct PreparedCoverage: Codable, Equatable, Sendable {
    static let gateMinimumSamples = 20
    static let gateThreshold = 0.7

    var observations = 0
    var armed = 0
    var evaluations = 0
    var wouldAct = 0
    var refusals: [String: Int] = [:]
    var clicks = 0
    var agreed = 0
    var disagreed = 0
    var invalidated = 0
    var missed = 0
    var missedReasons: [String: Int] = [:]
    var unresolved: [String: Int] = [:]
    var notArmed: [String: Int] = [:]

    var resolved: Int { agreed + disagreed + invalidated + missed }
    /// Prepared decisions that named a different target than the ordinary path chose.
    var falseAuthorizations: Int { disagreed }
    var eligibleCoverage: Double? { resolved > 0 ? Double(agreed) / Double(resolved) : nil }
    var allStepCoverage: Double? { clicks > 0 ? Double(agreed) / Double(clicks) : nil }
    var meetsGate: Bool {
        resolved >= Self.gateMinimumSamples && falseAuthorizations == 0 && (eligibleCoverage ?? 0) >= Self.gateThreshold
    }

    var isEmpty: Bool { armed == 0 && clicks == 0 && notArmed.isEmpty }

    mutating func add(_ other: PreparedCoverage) {
        observations += other.observations
        armed += other.armed
        evaluations += other.evaluations
        wouldAct += other.wouldAct
        clicks += other.clicks
        agreed += other.agreed
        disagreed += other.disagreed
        invalidated += other.invalidated
        missed += other.missed
        refusals.merge(other.refusals, uniquingKeysWith: +)
        missedReasons.merge(other.missedReasons, uniquingKeysWith: +)
        unresolved.merge(other.unresolved, uniquingKeysWith: +)
        notArmed.merge(other.notArmed, uniquingKeysWith: +)
    }
}

/// Shadow evaluation of prepared search rules against the observations the agent really makes. Off unless `enabled`:
/// then every entry point returns at once, nothing is retained and no accessibility observer is created. When on, a
/// typed search term arms one intent before the next observation, later observations are checked against it, and the
/// next ordinary click is compared with what the rule would have done. It never acts.
final class PreparedShadow: @unchecked Sendable {
    typealias Clock = @Sendable () -> Double
    typealias WatchFactory = @Sendable (Int32) -> PreparedChangeWatch?

    static let environmentKey = "PERRY_PREPARED_SHADOW"
    static var enabledInEnvironment: Bool { ProcessInfo.processInfo.environment[environmentKey] == "1" }
    static let searchLifetime = 30.0

    private struct Seen {
        let sequence: Int
        let at: Double
        let window: PreparedWindow?
        let bounds: CGRect?
        let index: ElementIndex
        let treeComplete: Bool
        let changeCount: Int?
    }

    private struct Armed {
        let intent: PreparedIntent
        var state: PreparedRuleState
        var pending: (candidate: PreparedCandidate, changeCount: Int?)?
        var lastRefusal: String?
    }

    private struct Run {
        var sequence = 0
        var latest: Seen?
        var armed: [UUID: Armed] = [:]
        var watch: (pid: Int32, watch: PreparedChangeWatch)?
        var focusedSearch = false
        var coverage = PreparedCoverage()
    }

    let enabled: Bool
    private let now: Clock
    private let makeWatch: WatchFactory?
    private let lock = NSLock()
    private var runs: [UUID: Run] = [:]
    private var ended = PreparedCoverage()

    init(enabled: Bool = false, now: @escaping Clock = { ProcessInfo.processInfo.systemUptime }, changes: WatchFactory? = nil) {
        self.enabled = enabled
        self.now = now
        makeWatch = changes
    }

    func report() -> PreparedCoverage {
        lock.lock()
        defer { lock.unlock() }
        return runs.values.reduce(into: ended) { $0.add($1.coverage) }
    }

    func coverage(runID: UUID) -> PreparedCoverage? {
        lock.lock()
        defer { lock.unlock() }
        return runs[runID]?.coverage
    }

    /// Arms an explicit intent against the run's latest observation. Real runs arm through `ordinary(.type)`.
    func arm(_ intent: PreparedIntent) {
        guard enabled else { return }
        lock.lock()
        var run = runs[intent.runID] ?? Run()
        let baseline = run.latest.flatMap { Self.prepare($0, runID: intent.runID) }
        run.armed[intent.id] = Armed(intent: intent, state: PreparedRuleState(intent, baseline: baseline))
        run.coverage.armed += 1
        runs[intent.runID] = run
        lock.unlock()
        ensureWatch(runID: intent.runID, pid: intent.window.processID)
    }

    func revoke(runID: UUID, _ reason: PreparedRevocation) {
        guard enabled else { return }
        lock.lock()
        defer { lock.unlock() }
        guard var run = runs[runID] else { return }
        for id in run.armed.keys { run.armed[id]?.state.revoke(reason) }
        runs[runID] = run
    }

    func endRun(runID: UUID) {
        guard enabled else { return }
        lock.lock()
        let removed = runs.removeValue(forKey: runID)
        var finished = removed
        if var run = removed {
            for armed in run.armed.values {
                run.coverage.unresolved[armed.state.terminal?.key ?? "ended", default: 0] += 1
            }
            ended.add(run.coverage)
            finished = run
        }
        lock.unlock()
        guard let run = finished else { return }
        run.watch?.watch.release()
        if !run.coverage.isEmpty, let data = try? Self.encoder.encode(run.coverage) {
            PerfMark.markDynamic("prepared.shadow " + String(decoding: data, as: UTF8.self))
        }
    }

    func observe(_ snapshot: AgentObservationStore.Snapshot, runID: UUID) {
        guard enabled else { return }
        let at = now()
        lock.lock()
        defer { lock.unlock() }
        var run = runs[runID] ?? Run()
        run.sequence += 1
        let seen = Seen(
            sequence: run.sequence, at: at, window: snapshot.window.map(PreparedWindow.init), bounds: snapshot.windowBoundsAX,
            index: snapshot.index, treeComplete: snapshot.treeComplete, changeCount: run.watch?.watch.count()
        )
        run.coverage.observations += 1
        if !run.armed.isEmpty, let observation = Self.prepare(seen, runID: runID) {
            for id in run.armed.keys {
                guard var armed = run.armed[id] else { continue }
                let decision = armed.state.evaluate(armed.intent, observation, now: at, changeCount: observation.changeCount)
                run.coverage.evaluations += 1
                switch decision {
                case .wouldAct(let candidate):
                    run.coverage.wouldAct += 1
                    armed.pending = (candidate, observation.changeCount)
                    armed.lastRefusal = nil
                case .refuse(let refusal):
                    run.coverage.refusals[refusal.key, default: 0] += 1
                    armed.lastRefusal = refusal.key
                }
                run.armed[id] = armed
            }
        }
        run.latest = seen
        runs[runID] = run
    }

    func ordinary(_ action: PreparedOrdinary, runID: UUID) {
        guard enabled else { return }
        lock.lock()
        var run = runs[runID] ?? Run()
        var watchPID: Int32?
        switch action {
        case .type(let text, let label, let point):
            watchPID = armSearch(text, label: label, at: point, runID: runID, in: &run)
        case .click(let label, let point):
            click(label: label, at: point, in: &run)
        case .other:
            break
        }
        runs[runID] = run
        lock.unlock()
        if let watchPID { ensureWatch(runID: runID, pid: watchPID) }
    }

    private func armSearch(_ text: String, label: String?, at point: CGPoint?, runID: UUID, in run: inout Run) -> Int32? {
        func refuse(_ reason: String) -> Int32? {
            run.coverage.notArmed[reason, default: 0] += 1
            return nil
        }
        guard let latest = run.latest else { return refuse("noObservation") }
        guard let window = latest.window else { return refuse("windowUnknown") }
        guard latest.treeComplete else { return refuse("incompleteEvidence") }
        if point != nil {
            guard let field = Self.resolve(label: label, at: point, in: latest) else { return refuse("unresolvedTarget") }
            guard Self.isSearchField(field) else { return refuse("notSearchField") }
        } else if !run.focusedSearch {
            return refuse("focusedFieldUnknown")
        }
        let query: PreparedQuery
        do {
            query = try PreparedQuery(text)
        } catch PreparedArmError.sensitiveSubject {
            return refuse("sensitive")
        } catch {
            return refuse("badQuery")
        }
        guard let intent = try? PreparedIntent(
            runID: runID, window: window, rule: .searchResult(query), armedAt: now(), lifetime: Self.searchLifetime
        ) else { return refuse("badIntent") }
        if !run.armed.isEmpty { run.coverage.unresolved["superseded", default: 0] += run.armed.count }
        let baseline = Self.prepare(latest, runID: runID)
        run.armed = [intent.id: Armed(intent: intent, state: PreparedRuleState(intent, baseline: baseline))]
        run.coverage.armed += 1
        return window.processID
    }

    private func click(label: String?, at point: CGPoint?, in run: inout Run) {
        run.coverage.clicks += 1
        let element = Self.resolve(label: label, at: point, in: run.latest)
        let isField = element.map { PreparedGuards.textFieldRoles.contains($0.role) } ?? false
        run.focusedSearch = element.map(Self.isSearchField) ?? false
        guard !isField, !run.armed.isEmpty else { return }
        let currentCount = run.watch?.watch.count()
        let clock = now()
        for armed in run.armed.values {
            if clock >= armed.intent.expiresAt {
                run.coverage.unresolved["expired", default: 0] += 1
            } else if let pending = armed.pending {
                if let seen = pending.changeCount, let currentCount, currentCount > seen {
                    run.coverage.invalidated += 1
                } else if let element, Self.sameTarget(pending.candidate, element) {
                    run.coverage.agreed += 1
                } else {
                    run.coverage.disagreed += 1
                }
            } else {
                run.coverage.missed += 1
                run.coverage.missedReasons[armed.lastRefusal ?? "none", default: 0] += 1
            }
        }
        run.armed = [:]
    }

    private func ensureWatch(runID: UUID, pid: Int32) {
        guard let makeWatch else { return }
        lock.lock()
        let current = runs[runID]?.watch?.pid
        lock.unlock()
        guard current != pid, let watch = makeWatch(pid) else { return }
        lock.lock()
        let stale = runs[runID]?.watch?.watch
        let kept = runs[runID] != nil
        if kept { runs[runID]?.watch = (pid, watch) }
        lock.unlock()
        stale?.release()
        if !kept { watch.release() }
    }

    private static func prepare(_ seen: Seen, runID: UUID) -> PreparedObservation? {
        let elements = seen.index.entries.map { PreparedElement($0.element) }
        return PreparedObservation(
            runID: runID, sequence: seen.sequence, window: seen.window, bounds: seen.bounds, elements: elements, at: seen.at,
            treeComplete: seen.treeComplete, changeCount: seen.changeCount
        )
    }

    private static func isSearchField(_ element: ObservedElement) -> Bool {
        PreparedGuards.isSearchField(role: element.role, label: element.label)
    }

    private static func resolve(label: String?, at point: CGPoint?, in seen: Seen?) -> ObservedElement? {
        guard let seen else { return nil }
        let labeled = seen.index.entries.map(\.element).filter { !$0.label.isEmpty }
        let wanted = label.map(PreparedText.key)
        guard let point else {
            guard let wanted else { return nil }
            let matches = labeled.filter { PreparedText.key($0.label) == wanted }
            return matches.count == 1 ? matches[0] : nil
        }
        var hits = labeled.filter { $0.frame.contains(point) }
        if let wanted { hits = hits.filter { PreparedText.key($0.label) == wanted } }
        return hits.min { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
    }

    private static func sameTarget(_ candidate: PreparedCandidate, _ element: ObservedElement) -> Bool {
        if candidate.elementID == element.id { return true }
        return PreparedText.key(candidate.label) == PreparedText.key(element.label)
            && (candidate.frame.contains(element.frame) || element.frame.contains(candidate.frame))
    }

    private static let encoder: JSONEncoder = {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return encoder
    }()
}
