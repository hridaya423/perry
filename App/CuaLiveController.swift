import Foundation
import PerryBrain
import PerryCore

final class CuaLiveGate: @unchecked Sendable {
    private let lock = NSLock()
    private var open = true
    private var closed: ContinuousClock.Instant?

    var isOpen: Bool { lock.withLock { open } }

    var closedAt: ContinuousClock.Instant? { lock.withLock { closed } }

    func close() {
        lock.withLock {
            if open { closed = .now }
            open = false
        }
    }

    func requireOpen() throws {
        guard isOpen else { throw ScreenLiveError.stopped }
    }
}

enum CuaLiveCapabilityCache {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var rejected: [String: String] = [:]
    nonisolated(unsafe) private static var verified: Set<String> = []

    static func schemaKey(executable: URL?, version: String) -> String? {
        guard let executable, !version.isEmpty else { return nil }
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: executable.path),
              let modified = attributes[.modificationDate] as? Date,
              let inode = attributes[.systemFileNumber] as? NSNumber else { return nil }
        return "\(executable.path)|\(version)|\(inode)|\(modified.timeIntervalSince1970)"
    }

    static func isSchemaVerified(_ key: String?) -> Bool {
        guard let key else { return false }
        return lock.withLock { verified.contains(key) }
    }

    static func markSchemaVerified(_ key: String?) {
        guard let key else { return }
        lock.withLock { _ = verified.insert(key) }
    }

    static func rejection(for driver: URL) -> String? {
        lock.withLock { rejected[driver.path] }
    }

    static func reject(_ driver: URL, reason: String) {
        lock.withLock { rejected[driver.path] = reason }
    }

    static func reset() {
        lock.withLock {
            rejected.removeAll()
            verified.removeAll()
        }
    }
}

actor CuaLiveController {
    typealias Launcher = @Sendable (ScreenWindowTarget) async throws -> any CuaLiveChannel

    nonisolated let gate = CuaLiveGate()

    private struct SessionKey: Equatable {
        let processID: Int32
        let bundleID: String

        init(_ target: ScreenWindowTarget) {
            processID = target.processID
            bundleID = target.bundleID.lowercased()
        }
    }

    private struct Session {
        let channel: any CuaLiveChannel
        let key: SessionKey
        var processID: Int32 { key.processID }
    }

    private struct Current {
        let token: ScreenLiveViewToken
        let target: ScreenWindowTarget
        let imageSize: CGSize?
        let outline: String
        let observedAt: ContinuousClock.Instant

        init(_ observation: ScreenLiveObservation) {
            token = observation.token
            target = observation.target
            imageSize = observation.imageSize
            outline = observation.outline
            observedAt = observation.observedAt
        }

        func age(now: ContinuousClock.Instant) -> Duration { observedAt.duration(to: now) }
    }

    private let configuration: CuaLiveConfiguration
    private let driverURL: URL?
    private let launcher: Launcher?
    private let windowProbe: CuaLiveWindowProbe.Read
    private let clock: @Sendable () -> ContinuousClock.Instant
    private let sessionID = UUID()
    private var session: Session?
    private var launching: (key: SessionKey, task: Task<Session, Error>)?
    private var current: Current?
    private var resolved: (target: ScreenWindowTarget, at: ContinuousClock.Instant)?
    private var inFlight = false
    private var launches = 0
    private var degraded: ScreenLiveAvailability?
    private var windowMismatches = 0
    private var driverVersion = ""

    init(
        configuration: CuaLiveConfiguration,
        driverURL: URL?,
        launcher: Launcher?,
        windowProbe: @escaping CuaLiveWindowProbe.Read = CuaLiveWindowProbe.read,
        clock: @escaping @Sendable () -> ContinuousClock.Instant = { .now }
    ) {
        self.configuration = configuration
        self.driverURL = driverURL
        self.launcher = launcher
        self.windowProbe = windowProbe
        self.clock = clock
    }

    func availability() -> ScreenLiveAvailability {
        guard configuration.mode == .auto else { return .disabled }
        guard gate.isOpen else { return .unavailable("screen control was stopped") }
        if let degraded { return degraded }
        guard launcher != nil else { return .unavailable("the driver isn’t bundled") }
        if let driverURL, let reason = CuaLiveCapabilityCache.rejection(for: driverURL) { return .unsupported(reason) }
        return .available
    }

    func recentTarget(matching hint: ScreenTargetHint?) -> ScreenWindowTarget? {
        guard gate.isOpen, session != nil, let resolved, Self.matches(resolved.target, hint) else { return nil }
        let pinned = hint?.windowID != nil
        let horizon = pinned ? max(configuration.titleRecheck, configuration.pinnedTargetReuse) : configuration.titleRecheck
        guard resolved.at.duration(to: clock()) <= horizon else { return nil }
        return resolved.target
    }

    func noteResolved(_ target: ScreenWindowTarget) {
        resolved = (target, clock())
    }

    /// Starts the per-process driver while the caller is still finding the window. Starts nothing a stopped,
    /// unavailable or blocked target would refuse, and nothing when a session already exists. It captures nothing.
    func prewarm(for hint: ScreenTargetHint?) {
        guard gate.isOpen, !inFlight, session == nil, launching == nil, availability().isAvailable,
              let hint, let processID = hint.processID, let bundleID = hint.bundleID, !bundleID.isEmpty,
              !TrustGuard().isWindowBlocked(WindowContext(appBundleID: bundleID, title: hint.windowTitle ?? "")) else { return }
        let provisional = ScreenWindowTarget(
            bundleID: bundleID, processID: processID, windowID: hint.windowID ?? 0, connectionGeneration: 0, sessionID: "",
            title: hint.windowTitle ?? "", x: 0, y: 0, width: 0, height: 0, zIndex: nil, isOnScreen: true, isOnCurrentSpace: true
        )
        _ = beginLaunch(for: provisional)
    }

    /// `reused` marks a target that was not just resolved. Its title and frame are proved current, in parallel with
    /// the capture, or the view is dropped with `.staleView` so the caller resolves the window again.
    func observe(target: ScreenWindowTarget, reused: Bool = false) async throws -> ScreenLiveObservation {
        let started = clock()
        CuaLiveTrace.record("observe.begin", run: sessionID, [
            "pid": Int(target.processID), "window": target.windowID, "reused": reused,
        ])
        do {
            let observation = try await performObserve(target: target, reused: reused)
            CuaLiveTrace.record("observe.end", run: sessionID, [
                "route": "live", "ms": CuaLiveTrace.milliseconds(started.duration(to: clock())),
                "view": observation.token.id, "source": observation.source ?? "",
                "window_changed": observation.windowChanged, "partial": observation.partial,
                "driver": driverVersion,
            ])
            return observation
        } catch {
            CuaLiveTrace.record("observe.failed", run: sessionID, [
                "route": "fallback", "reason": (error as? ScreenLiveError)?.traceName ?? String(describing: type(of: error)),
                "ms": CuaLiveTrace.milliseconds(started.duration(to: clock())),
            ])
            throw error
        }
    }

    func act(_ actions: [ScreenLiveAction], on token: ScreenLiveViewToken, settle: ScreenLiveSettle? = nil) async throws -> ScreenLiveTurn {
        let started = clock()
        CuaLiveTrace.record("act.begin", run: sessionID, [
            "view": token.id, "actions": actions.map(\.name), "view_age_ms": current.map { CuaLiveTrace.milliseconds($0.age(now: started)) } ?? -1,
        ])
        do {
            let turn = try await performAct(actions, on: token, settle: settle)
            CuaLiveTrace.record("act.end", run: sessionID, [
                "route": "live", "ms": CuaLiveTrace.milliseconds(started.duration(to: clock())),
                "outcome": String(describing: turn.outcome), "requested": turn.requested, "attempted": turn.attempted,
                "completed": turn.completed, "unconfirmed": turn.sentUnconfirmed, "driver_ms": turn.durationMilliseconds ?? -1,
                "next_view": turn.next?.token.id ?? -1, "settle_ms": settle?.milliseconds ?? 0,
                "timeline": (try? turn.timeline?.data()).flatMap { try? JSONSerialization.jsonObject(with: $0) } ?? [:],
            ])
            return turn
        } catch {
            CuaLiveTrace.record("act.failed", run: sessionID, [
                "reason": (error as? ScreenLiveError)?.traceName ?? String(describing: type(of: error)),
                "ms": CuaLiveTrace.milliseconds(started.duration(to: clock())),
            ])
            throw error
        }
    }

    private func performObserve(target: ScreenWindowTarget, reused: Bool) async throws -> ScreenLiveObservation {
        try gate.requireOpen()
        try requireAvailable()
        guard !inFlight else { throw ScreenLiveError.busy }
        inFlight = true
        defer { inFlight = false }
        try ensureAllowed(bundleID: target.bundleID, title: target.title)
        let probe: Task<ScreenWindowTarget?, Never>? = reused ? Task { [windowProbe] in await windowProbe(target) } : nil
        defer { probe?.cancel() }
        var attempt = 0
        while true {
            attempt += 1
            let live = try await ensureSession(for: target)
            try Task.checkCancellation()
            try gate.requireOpen()
            current = nil
            let arguments: JSONValue = .object(["window": .number(Double(target.windowID))])
            let raw: JSONValue
            do {
                raw = try await live.channel.computer(arguments, timeout: attempt == 1 ? min(configuration.firstObserveTimeout, configuration.observeTimeout) : configuration.observeTimeout)
            } catch let error as CuaLiveChannelError {
                await discard(live)
                guard attempt == 1, gate.isOpen else { throw ScreenLiveError.unavailable("the driver stopped answering") }
                continue
            } catch is CancellationError {
                await stopAfterCancellation(live)
                throw CancellationError()
            }
            let reply = CuaLiveReply(raw)
            let built: ScreenLiveObservation?
            do {
                built = try observation(from: reply, base: target)
            } catch {
                await discard(live)
                throw error
            }
            guard let observation = built else {
                let detail = Self.firstLine(reply.texts)
                if Self.deniedByPolicy(detail) {
                    degraded = .unavailable("the driver’s permissions don’t cover this app")
                    await discard(live)
                } else if detail.contains("outside authorized app") {
                    windowMismatches += 1
                    if windowMismatches >= 2 { degraded = .unsupported("the driver numbers windows differently") }
                    throw ScreenLiveError.windowMismatch
                }
                // The driver ends a session for good once its app has no window, such as between closing one and opening the next.
                if detail.contains("session ended") || detail.contains("no visible windows") {
                    await discard(live)
                    if attempt == 1, detail.contains("session ended"), gate.isOpen { continue }
                }
                throw ScreenLiveError.unavailable(detail.isEmpty ? "no view came back" : detail)
            }
            guard observation.token.windowID == target.windowID else {
                await discard(live)
                throw ScreenLiveError.windowMismatch
            }
            if let probe {
                let fresh = await probe.value
                let reported = reply.windows[observation.token.windowID]
                let confirmed = fresh.map { CuaLiveWindowProbe.agrees($0, observation.target) }
                    ?? (reported?.title.isEmpty == false && reported?.bounds?.isEmpty == false)
                guard confirmed, gate.isOpen else {
                    resolved = nil
                    throw gate.isOpen ? ScreenLiveError.staleView : ScreenLiveError.stopped
                }
            }
            windowMismatches = 0
            try Task.checkCancellation()
            try gate.requireOpen()
            resolved = (observation.target, clock())
            current = Current(observation)
            return observation
        }
    }

    private func performAct(_ actions: [ScreenLiveAction], on token: ScreenLiveViewToken, settle: ScreenLiveSettle?) async throws -> ScreenLiveTurn {
        try gate.requireOpen()
        guard !inFlight else { throw ScreenLiveError.busy }
        guard let view = current, view.token == token, token.session == sessionID, let live = session else {
            throw ScreenLiveError.staleView
        }
        guard view.age(now: clock()) <= configuration.maxViewAge else {
            current = nil
            throw ScreenLiveError.staleView
        }
        try validate(actions, against: view)
        inFlight = true
        defer { inFlight = false }
        current = nil
        try Task.checkCancellation()
        try gate.requireOpen()
        var fields: [String: JSONValue] = [
            "view": .number(Double(token.id)),
            "actions": .array(actions.map(\.wire)),
        ]
        if let settle { fields.merge(settle.wire) { _, new in new } }
        let arguments: JSONValue = .object(fields)
        let raw: JSONValue
        do {
            raw = try await live.channel.computer(arguments, timeout: configuration.actionTimeout)
        } catch is CancellationError {
            await stopAfterCancellation(live)
            throw ScreenLiveError.outcomeUncertain("stopped while sending")
        } catch {
            await discard(live)
            let reason = (error as? CuaLiveChannelError) == .timedOut ? "the driver didn’t answer in time" : "the driver stopped or failed"
            throw ScreenLiveError.outcomeUncertain(reason)
        }
        let reply = CuaLiveReply(raw)
        var messages = reply.notes.filter { !$0.hasPrefix("Windows: ") }
        var next: ScreenLiveObservation?
        do {
            next = try observation(from: reply, base: view.target)
        } catch ScreenLiveError.protectedTarget {
            messages.append("The window now holds sensitive information, so I discarded its picture.")
            await discard(live)
        } catch {
            next = nil
        }
        if next != nil, !gate.isOpen { next = nil }
        if let next {
            current = Current(next)
            resolved = (next.target, clock())
        }
        if reply.outcome == .uncertain { messages.insert("The outcome is unknown. Look again before repeating anything.", at: 0) }
        return ScreenLiveTurn(
            outcome: reply.outcome,
            requested: reply.meta.requested,
            attempted: reply.meta.attempted,
            completed: reply.meta.completed,
            receipts: reply.receipts,
            sentUnconfirmed: reply.sentUnconfirmed,
            messages: messages,
            next: next,
            durationMilliseconds: reply.meta.durationMilliseconds,
            timeline: reply.meta.timeline
        )
    }

    func stop() async {
        gate.close()
        launching?.task.cancel()
        launching = nil
        let entered = clock()
        let cutoff = gate.closedAt.map { CuaLiveTrace.milliseconds($0.duration(to: entered)) } ?? 0
        current = nil
        guard let live = session else {
            CuaLiveTrace.record("stop", run: sessionID, ["session": false, "cutoff_to_stop_ms": cutoff])
            return
        }
        session = nil
        await live.channel.signalStop()
        let signalled = clock()
        try? await live.channel.terminate()
        CuaLiveTrace.record("stop", run: sessionID, [
            "session": true, "cutoff_to_stop_ms": cutoff,
            "signal_ms": CuaLiveTrace.milliseconds(entered.duration(to: signalled)),
            "exit_ms": CuaLiveTrace.milliseconds(entered.duration(to: clock())),
        ])
    }

    private func requireAvailable() throws {
        switch availability() {
        case .available: return
        case .disabled: throw ScreenLiveError.disabled
        case .unsupported(let reason): throw ScreenLiveError.unsupported(reason)
        case .unavailable(let reason): throw ScreenLiveError.unavailable(reason)
        }
    }

    private func ensureSession(for target: ScreenWindowTarget) async throws -> Session {
        let key = SessionKey(target)
        if let session, session.key == key { return session }
        if let pending = launching, pending.key != key {
            _ = try? await pending.task.value
            if let session, session.key == key { return session }
        }
        guard let stale = session else { return try await launch(for: target) }
        self.session = nil
        current = nil
        async let ended: Void = Self.end(stale)
        do {
            let live = try await launch(for: target)
            await ended
            return live
        } catch {
            await ended
            throw error
        }
    }

    private func launch(for target: ScreenWindowTarget) async throws -> Session {
        if let launching, launching.key == SessionKey(target) { return try await launching.task.value }
        return try await beginLaunch(for: target).value
    }

    private func beginLaunch(for target: ScreenWindowTarget) -> Task<Session, Error> {
        let key = SessionKey(target)
        let task = Task { [self] in
            defer { if launching?.key == key { launching = nil } }
            return try await launchSession(for: target)
        }
        launching = (key, task)
        return task
    }

    private static func end(_ session: Session) async {
        try? await session.channel.terminate()
    }

    private func launchSession(for target: ScreenWindowTarget) async throws -> Session {
        guard let launcher else { throw ScreenLiveError.unavailable("the driver isn’t bundled") }
        launches += 1
        guard launches <= configuration.maxRespawns + 1 else {
            degraded = .unavailable("the driver keeps stopping")
            throw ScreenLiveError.unavailable("the driver keeps stopping")
        }
        let launchStarted = clock()
        let channel = try await launcher(target)
        let handshake: CuaLiveHandshake
        do {
            handshake = try await channel.initialize()
        } catch {
            try? await channel.terminate()
            throw error is ScreenLiveError ? error : ScreenLiveError.unavailable("the driver didn’t answer")
        }
        if let reason = unsupportedReason(handshake) {
            try? await channel.terminate()
            if let driverURL { CuaLiveCapabilityCache.reject(driverURL, reason: reason) }
            degraded = .unsupported(reason)
            throw ScreenLiveError.unsupported(reason)
        }
        guard gate.isOpen else {
            try? await channel.terminate()
            throw ScreenLiveError.stopped
        }
        let live = Session(channel: channel, key: SessionKey(target))
        session = live
        driverVersion = handshake.version
        CuaLiveTrace.record("session.start", run: sessionID, [
            "driver": handshake.version, "pid": Int(target.processID), "launch_ms": CuaLiveTrace.milliseconds(launchStarted.duration(to: clock())),
            "launch_count": launches,
        ])
        return live
    }

    private func unsupportedReason(_ handshake: CuaLiveHandshake) -> String? {
        guard let version = CuaLiveVersion.parse(handshake.version),
              CuaLiveVersion.atLeast(version, configuration.minimumDriverVersion) else {
            return "driver \(handshake.version.isEmpty ? "version unknown" : handshake.version) predates the live surface Perry needs"
        }
        guard handshake.hasComputerTool, handshake.computerSchemaIsCurrent else {
            return "the driver doesn’t offer the live computer tool Perry expects"
        }
        return nil
    }

    private func discard(_ live: Session) async {
        if session?.processID == live.processID { session = nil }
        current = nil
        try? await live.channel.terminate()
    }

    private func stopAfterCancellation(_ live: Session) async {
        gate.close()
        current = nil
        if session?.processID == live.processID { session = nil }
        await live.channel.signalStop()
        try? await live.channel.terminate()
    }

    private func observation(from reply: CuaLiveReply, base: ScreenWindowTarget) throws -> ScreenLiveObservation? {
        guard let id = reply.meta.view, let window = reply.meta.window, let image = reply.image, !image.data.isEmpty else {
            return nil
        }
        let windowChanged = Int64(window) != base.windowID
        let known = reply.windows[window]
        let title = known.map(\.title).flatMap { $0.isEmpty ? nil : $0 } ?? (windowChanged ? "" : base.title)
        let bounds = known?.bounds ?? (windowChanged ? nil : CGRect(x: base.x, y: base.y, width: base.width, height: base.height))
        let target = ScreenWindowTarget(
            bundleID: base.bundleID,
            processID: base.processID,
            windowID: window,
            connectionGeneration: base.connectionGeneration,
            sessionID: base.sessionID,
            title: title,
            x: bounds.map { Double($0.minX) } ?? base.x,
            y: bounds.map { Double($0.minY) } ?? base.y,
            width: bounds.map { Double($0.width) } ?? base.width,
            height: bounds.map { Double($0.height) } ?? base.height,
            zIndex: base.zIndex,
            isOnScreen: windowChanged ? true : base.isOnScreen,
            isOnCurrentSpace: windowChanged ? true : base.isOnCurrentSpace
        )
        try ensureAllowed(bundleID: target.bundleID, title: target.title)
        return ScreenLiveObservation(
            token: ScreenLiveViewToken(id: id, windowID: window, processID: base.processID, session: sessionID),
            target: target,
            image: image.data,
            imageMIMEType: image.mimeType,
            imageSize: CuaLiveReply.imageSize(image.data),
            outline: reply.outline,
            notes: reply.notes,
            partial: reply.partial,
            source: reply.meta.source,
            windowChanged: windowChanged,
            observedAt: clock()
        )
    }

    private func ensureAllowed(bundleID: String, title: String) throws {
        guard !TrustGuard().isWindowBlocked(WindowContext(appBundleID: bundleID, title: title)) else {
            throw ScreenLiveError.protectedTarget
        }
    }

    private func validate(_ actions: [ScreenLiveAction], against view: Current) throws {
        guard (1...12).contains(actions.count) else {
            throw ScreenLiveError.invalidAction("a turn needs 1 to 12 actions")
        }
        let size = view.imageSize
        let rows = actions.contains(where: \.writesText) ? Self.rows(view.outline) : [:]
        let secureRows = rows.filter { Self.isSecure($0.value) }
        for action in actions {
            for point in action.points {
                guard point.x >= 0, point.y >= 0 else { throw ScreenLiveError.invalidAction("a point is outside the picture") }
                if let size, Double(point.x) >= size.width || Double(point.y) >= size.height {
                    throw ScreenLiveError.invalidAction("a point is outside the picture")
                }
            }
            if case .row(let row)? = action.control, row < 0 {
                throw ScreenLiveError.invalidAction("a control number can’t be negative")
            }
            if case .name(let name)? = action.control, name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                throw ScreenLiveError.invalidAction("a control name can’t be empty")
            }
            switch action {
            case .insert(let text) where text.isEmpty,
                 .set(_, let text) where text.count > 10_000,
                 .type(_, let text) where text.count > 10_000,
                 .insert(let text) where text.count > 10_000:
                throw ScreenLiveError.invalidAction("text is empty or too long")
            default:
                break
            }
            guard action.writesText else { continue }
            switch action {
            case .insert:
                if !secureRows.isEmpty { throw ScreenLiveError.protectedTarget }
            default:
                switch action.control {
                case .row(let row)?:
                    if let line = rows[row], Self.isSecure(line) { throw ScreenLiveError.protectedTarget }
                case .name(let name)?:
                    let quoted = "\"\(name.lowercased())\""
                    if secureRows.contains(where: { $0.value.lowercased().contains(quoted) }) { throw ScreenLiveError.protectedTarget }
                case .point?:
                    if !secureRows.isEmpty { throw ScreenLiveError.protectedTarget }
                case nil:
                    break
                }
            }
        }
    }

    static func isSecure(_ line: String) -> Bool {
        let lowered = line.lowercased()
        return lowered.contains("secure") || lowered.contains("password")
    }

    static func rows(_ outline: String) -> [Int: String] {
        var rows: [Int: String] = [:]
        for line in outline.split(separator: "\n", omittingEmptySubsequences: true) {
            guard let open = line.firstIndex(of: "["), let close = line[open...].firstIndex(of: "]"),
                  let index = Int(line[line.index(after: open)..<close]) else { continue }
            rows[index] = String(line)
        }
        return rows
    }

    static func matches(_ target: ScreenWindowTarget, _ hint: ScreenTargetHint?) -> Bool {
        guard let hint else { return true }
        if let bundleID = hint.bundleID, bundleID.caseInsensitiveCompare(target.bundleID) != .orderedSame { return false }
        if let processID = hint.processID, processID != target.processID { return false }
        if let windowID = hint.windowID, windowID != target.windowID { return false }
        if let title = hint.windowTitle?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty,
           title.caseInsensitiveCompare(target.title) != .orderedSame { return false }
        return true
    }

    static func firstLine(_ texts: [String]) -> String {
        let line = texts.first { !$0.isEmpty }?.split(separator: "\n").first.map(String.init) ?? ""
        return String(line.prefix(200))
    }

    static func deniedByPolicy(_ detail: String) -> Bool {
        let lowered = detail.lowercased()
        return lowered.contains("capability manifest") || lowered.contains("permission") || lowered.contains("not authorized")
    }
}
