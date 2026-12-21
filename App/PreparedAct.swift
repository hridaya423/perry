import CoreGraphics
import Foundation
import PerryBrain
import PerryGuide

/// Opt-in execution for the prepared search rule. Off unless `PERRY_PREPARED_ACT=1`: then the model tool is never
/// registered, so the ordinary path is the only path. When on, the tool still selects one row and nothing else.
enum PreparedAct {
    static let environmentKey = "PERRY_PREPARED_ACT"
    static var enabledInEnvironment: Bool { ProcessInfo.processInfo.environment[environmentKey] == "1" }

    /// A result row is a search hit only inside the window's main scroll area. Sidebar entries, toolbar items and
    /// other rows that happen to share the query's name sit outside it and can never match.
    static let minimumResultsShare = 0.25

    static func resultsRegion(in captured: ScreenCapturedWindow) -> CGRect? {
        let target = captured.target
        let window = CGRect(x: target.x, y: target.y, width: target.width, height: target.height)
        guard window.width > 0, window.height > 0 else { return nil }
        let areas = (captured.accessibilitySnapshotModel?.elements ?? [])
            .filter { $0.rawRole == "AXScrollArea" }
            .map { CGRect(x: $0.frame.x, y: $0.frame.y, width: $0.frame.width, height: $0.frame.height).intersection(window) }
            .filter { !$0.isNull && $0.width > 0 && $0.height > 0 }
        guard let largest = areas.max(by: { $0.width * $0.height < $1.width * $1.height }),
              largest.width * largest.height >= minimumResultsShare * window.width * window.height else { return nil }
        return largest
    }
}

struct PreparedActTiming: Sendable, Equatable {
    var lifetime = 20.0
    var deadline = 5.0
    var poll = 0.2
    /// The chosen row must survive this long with no accessibility change anywhere in the app before it is used,
    /// so a result list still streaming in can never be acted on at its first single hit.
    var quiet = 0.3
    var maxEvidenceAge = 1.5
}

extension PreparedElement {
    init(_ element: ObservedElement) {
        self.init(
            id: element.id, role: element.role, label: element.label, value: element.value, frame: element.frame,
            windowID: Int64(element.windowID), enabled: nil
        )
    }
}

extension PreparedObservation {
    init(captured: ScreenCapturedWindow, runID: UUID, sequence: Int, at: Double, changeCount: Int?) {
        let target = captured.target
        self.init(
            runID: runID, sequence: sequence, window: PreparedWindow(target),
            bounds: CGRect(x: target.x, y: target.y, width: target.width, height: target.height),
            elements: observedElements(captured).map(PreparedElement.init), at: at,
            treeComplete: captured.treeComplete, changeCount: changeCount
        )
    }
}

struct PreparedFieldHint: Sendable, Equatable {
    let role: String
    let label: String
}

enum PreparedFieldProblem: Error, Equatable {
    case missing
    case ambiguous(Int)
    case notEmpty
}

extension PreparedAct {
    /// The one search field the query will be typed into. With a hint (the field the model named) only a field of the
    /// same role and label counts. It must be empty: typing inserts at the cursor and never replaces, so any existing
    /// text would make the echoed query differ from what was asked.
    static func searchField(in elements: [ObservedElement], hint: PreparedFieldHint?) -> Result<ObservedElement, PreparedFieldProblem> {
        let fields = elements.filter { element in
            guard PreparedGuards.isSearchField(role: element.role, label: element.label) else { return false }
            guard let hint else { return true }
            return element.role == hint.role && PreparedText.key(element.label) == PreparedText.key(hint.label)
        }
        guard !fields.isEmpty else { return .failure(.missing) }
        guard fields.count == 1 else { return .failure(.ambiguous(fields.count)) }
        guard (fields[0].value ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return .failure(.notEmpty) }
        return .success(fields[0])
    }
}

struct PreparedActPorts: Sendable {
    /// One fresh observation, numbered by the loop. Its `changeCount` must be read before the capture starts.
    var observe: @Sendable (_ sequence: Int) async throws -> PreparedObservation
    var changeCount: @Sendable () -> Int?
    var now: @Sendable () -> Double
    var waitForChange: @Sendable (_ timeout: Double) async throws -> Void
    var pause: @Sendable (_ seconds: Double) async throws -> Void
}

enum PreparedAwaitResult: Sendable, Equatable {
    case ready(PreparedCandidate, changeCount: Int)
    case refused(PreparedRefusal)
    case timedOut(last: PreparedRefusal?)
}

enum PreparedAwait {
    /// Refusals that wait cannot cure: the window moved on, a dialog opened, or the one match is a sensitive control.
    static func isFinal(_ refusal: PreparedRefusal) -> Bool {
        switch refusal {
        case .windowMismatch, .windowUnknown, .runMismatch, .modalPresent, .sensitiveTarget, .sensitiveSubject, .unsupportedRole: true
        default: refusal.isTerminal
        }
    }

    /// Polls observations until the rule fires, then insists the same row holds still: a later observation with no
    /// accessibility change since the firing one, passing every guard again. Nothing here touches the app.
    static func result(
        _ intent: PreparedIntent, baseline: PreparedObservation, ports: PreparedActPorts, timing: PreparedActTiming = .init()
    ) async throws -> PreparedAwaitResult {
        var state = PreparedRuleState(intent, baseline: baseline)
        var sequence = baseline.sequence
        let deadline = min(ports.now() + timing.deadline, intent.expiresAt)
        var last: PreparedRefusal?
        var held: (candidate: PreparedCandidate, changeCount: Int)?
        try await ports.waitForChange(timing.poll)
        while true {
            try Task.checkCancellation()
            guard ports.now() < deadline else { return .timedOut(last: last) }
            sequence += 1
            let observation = try await ports.observe(sequence)
            try Task.checkCancellation()
            guard let seen = observation.changeCount else { return .refused(.incompleteEvidence) }
            let decision: PreparedDecision
            if let held {
                decision = state.confirm(
                    held.candidate, intent, observation, now: ports.now(), changeCount: ports.changeCount(),
                    maxEvidenceAge: timing.maxEvidenceAge
                )
            } else {
                decision = state.evaluate(
                    intent, observation, now: ports.now(), changeCount: ports.changeCount(), maxEvidenceAge: timing.maxEvidenceAge
                )
            }
            switch decision {
            case .refuse(let refusal):
                last = refusal
                if isFinal(refusal) { return .refused(refusal) }
                if held != nil, refusal != .staleEvidence, refusal != .incompleteEvidence, refusal != .geometryChanged {
                    return .refused(refusal == .staleResult ? .staleEvidence : refusal)
                }
                if held == nil { try await ports.waitForChange(timing.poll) }
                else { try await ports.pause(timing.quiet) }
            case .wouldAct(let candidate):
                if let earlier = held, earlier.changeCount == seen, earlier.candidate.isSame(as: candidate) {
                    return .ready(candidate, changeCount: seen)
                }
                held = (candidate, seen)
                try await ports.pause(timing.quiet)
            }
        }
    }
}

enum PreparedSelectionMethod: String, Sendable, Equatable {
    case accessibility, driver
}

enum PreparedSelectionState: Sendable, Equatable {
    case selected, notSelected, unknown
}

enum PreparedAXSelectResult: Sendable, Equatable {
    /// Written, then read back as the only selection.
    case selected
    /// Nothing was written. The accessibility route cannot be used here, so the driver may try.
    case unavailable(String)
    /// Nothing was written because the row under the spot is not the named one. No other route may try.
    case contradicted(String)
    /// Written, but the read-back does not show the row as the only selection. The effect is unknown.
    case unconfirmed
}

enum PreparedClickError: Error, Equatable {
    case notSent(String)
}

enum PreparedSelectionOutcome: Sendable, Equatable {
    case verified(PreparedSelectionMethod)
    case unconfirmed(PreparedSelectionMethod)
    case notAttempted(String)
}

struct PreparedSelectionPorts: Sendable {
    var select: @Sendable (PreparedCandidate) async -> PreparedAXSelectResult
    /// Throws `PreparedClickError.notSent` when it is certain nothing reached the app. Any other error means the
    /// click may have landed.
    var click: @Sendable (PreparedCandidate) async throws -> Void
    var probe: @Sendable (PreparedCandidate) async -> PreparedSelectionState
}

enum PreparedSelect {
    /// Selects the candidate once. The accessibility route comes first because it needs no pointer and names the row
    /// by identity. The driver click is tried only when the accessibility route wrote nothing, and nothing is ever
    /// sent twice: any error after a send ends in `unconfirmed`, never in another attempt.
    static func perform(_ candidate: PreparedCandidate, ports: PreparedSelectionPorts) async throws -> PreparedSelectionOutcome {
        try Task.checkCancellation()
        switch await ports.select(candidate) {
        case .selected:
            return .verified(.accessibility)
        case .unconfirmed:
            return .unconfirmed(.accessibility)
        case .contradicted(let reason):
            return .notAttempted(reason)
        case .unavailable(let reason):
            try Task.checkCancellation()
            do {
                try await ports.click(candidate)
            } catch PreparedClickError.notSent(let why) {
                return .notAttempted("\(reason); \(why)")
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                return .unconfirmed(.driver)
            }
            return await ports.probe(candidate) == .selected ? .verified(.driver) : .unconfirmed(.driver)
        }
    }
}

extension PreparedRefusal {
    var explanation: String {
        switch self {
        case .expired: "the search took too long"
        case .exhausted: "the one allowed selection was already used"
        case .revoked(let reason):
            switch reason {
            case .paused: "the task was paused"
            case .stopped: "the task was stopped"
            case .userOverride: "you took over"
            case .permissionLost: "a permission was lost"
            case .runEnded: "the task ended"
            }
        case .runMismatch: "the window belongs to a different task"
        case .windowUnknown: "I could not tell which window this is"
        case .windowMismatch: "the window changed"
        case .replayedObservation: "I got a repeated view of the window"
        case .staleEvidence: "the window kept changing"
        case .incompleteEvidence: "I could not read the whole window"
        case .geometryChanged: "the window moved or resized"
        case .modalPresent: "a dialog or sheet is open"
        case .queryNotEchoed: "the search field does not show what was typed"
        case .queryMismatch: "the search field shows different text than the query"
        case .staleResult: "the matching row was already showing before the search"
        case .noMatch: "no result row has exactly that name"
        case .ambiguous(let count): "\(count) result rows have exactly that name"
        case .notEnabled: "the control is disabled"
        case .enabledUnknown: "I could not tell whether the control is enabled"
        case .noTransition: "the results never changed after the search"
        case .sensitiveTarget: "the matching row looks like an action, not an item"
        case .sensitiveSubject: "the query looks like an action"
        case .unsupportedRole: "the match is not a result row"
        }
    }
}

extension PreparedArmError {
    var explanation: String {
        switch self {
        case .emptySubject: "query is empty"
        case .subjectTooLong: "query is longer than \(PreparedIntent.maxSubjectLength) characters"
        case .sensitiveSubject: "the query reads like an action (delete, send, pay, install, and similar), so this fast path will not run it; use ui.type and ui.click so each step is reviewed"
        case .badLifetime, .badBudget: "internal timing error"
        }
    }
}

extension PreparedFieldProblem {
    var explanation: String {
        switch self {
        case .missing: "I can't find a search field in the window"
        case .ambiguous(let count): "the window has \(count) search fields, so I can't tell which to use; pass elementID"
        case .notEmpty: "the search field already has text, and typing would add to it instead of replacing it; clear it first"
        }
    }
}
