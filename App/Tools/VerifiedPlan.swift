import CoreGraphics
import Foundation
import PerryBrain

/// One element from the latest read. `id` is opaque and only valid for the read that produced it.
struct VerifiedControl: Sendable, Equatable {
    let id: String
    let role: String
    let label: String
    let value: String?
    let enabled: Bool
    let frame: CGRect

    func matches(_ target: String, spoken: Bool) -> Bool {
        label == target || (spoken && label.caseInsensitiveCompare(target) == .orderedSame)
    }

    fileprivate func looksLike(_ other: Self) -> Bool {
        role == other.role && label == other.label && value == other.value && enabled == other.enabled && frame == other.frame
    }

    var isVisible: Bool {
        !frame.isNull && !frame.isInfinite
            && frame.origin.x.isFinite && frame.origin.y.isFinite && frame.size.width.isFinite && frame.size.height.isFinite
            && frame.size.width > 0 && frame.size.height > 0
    }
}

enum VerifiedAction: Sendable, Equatable {
    case setValue(String)
    case click
}

/// The step failed before it reached the app, so it can be tried again.
struct NothingSent: Error {}

/// Describes the failing step only: `verified` steps before it are done, and `possibleSideEffect` says whether the
/// failing step may already have changed the app. Never carries labels or values from the screen or the plan.
struct VerifiedPlanError: ToolEffectError, Equatable, Sendable, CustomStringConvertible, LocalizedError {
    enum Reason: String, Sendable {
        case invalidPlan, sensitiveTarget
        case labelMissing, labelAmbiguous, wrongRole, disabled
        case valueMismatch, readbackMismatch, alreadyHoldsValue
        case expectationAlreadyPresent, expectationNotReached, nothingChanged
        case planTimedOut, readFailed, actionFailed
    }

    let reason: Reason
    /// Zero-based. Nil only when the plan has no addressable step.
    let step: Int?
    let verified: Int
    let possibleSideEffect: Bool
    var needsReconciliation: Bool { possibleSideEffect || verified > 0 }
    let detail: String?
    var blockedReason: String? = nil

    var description: String {
        let place = step.map { "Plan step index \($0)" } ?? "Plan"
        let effect = possibleSideEffect ? "The failing step may have changed the app." : "The failing step changed nothing."
        return "\(place) stopped: \(Self.text(reason))\(detail.map { " (\($0))" } ?? ""). \(verified) step(s) verified. \(effect)"
    }

    var errorDescription: String? { description }

    private static func text(_ reason: Reason) -> String {
        switch reason {
        case .invalidPlan: "the plan is invalid"
        case .sensitiveTarget: "the target is too sensitive to act on"
        case .labelMissing: "no visible control has the exact label"
        case .labelAmbiguous: "more than one visible control has the exact label"
        case .wrongRole: "the control is not the required kind"
        case .disabled: "the control is disabled"
        case .valueMismatch: "the field did not hold the expected value"
        case .readbackMismatch: "the field did not read back the new value"
        case .alreadyHoldsValue: "the field already holds the requested value"
        case .expectationAlreadyPresent: "the expected label was already visible before the click"
        case .expectationNotReached: "the expected label did not appear after the click"
        case .nothingChanged: "nothing visible changed after the press"
        case .planTimedOut: "the plan ran out of time"
        case .readFailed: "the screen could not be read"
        case .actionFailed: "the action failed"
        }
    }
}

/// A small interpreter for steps that are each checked against a fresh read before and after they act.
/// Labels must match one visible control exactly. There is no coordinate fallback and no retry of an action.
struct VerifiedPlan: Sendable {
    struct Timing: Sendable {
        var now: @Sendable () -> Duration
        var sleep: @Sendable (Duration) async throws -> Void
        var evidenceTimeout: Duration = .seconds(4)
        var pressTimeout: Duration = .milliseconds(1000)
        var clearTimeout: Duration = .milliseconds(80)
        var searchTimeout: Duration = .milliseconds(600)
        var totalTimeout: Duration = .seconds(45)
        var initialPoll: Duration = .milliseconds(25)
        var maxPoll: Duration = .milliseconds(200)

        static var live: Timing {
            let epoch = ContinuousClock.now
            return Timing(now: { epoch.duration(to: .now) }, sleep: { try await Task.sleep(for: $0) })
        }
    }

    static let maxSteps = 12
    static let pressableRoles: Set<String> = [
        "AXButton", "AXLink", "AXCheckBox", "AXRadioButton", "AXPopUpButton", "AXMenuButton", "AXRow", "AXMenuItem", "AXImage",
    ]
    static let maxLabelBytes = 400

    static func isField(_ role: String) -> Bool { role == "AXTextField" || role == "AXTextField.AXSearchField" }

    /// Boxes that have to be typed in. A page that is handed the words for one shows them and then acts as if it were empty, and one with
    /// suggestions never makes any.
    static let typedRoles: Set<String> = ["AXComboBox", "AXTextField.AXComboBox", "AXTextField.AXTextArea"]

    /// Anything that takes words.
    static func isBox(_ role: String) -> Bool { isField(role) || typedRoles.contains(role) }

    /// Search boxes, and the browser bars that open whatever is put in them.
    static func runsWhenFilled(_ control: VerifiedControl) -> Bool { control.role == "AXTextField.AXSearchField" || isAddressBar(control) }

    /// "30" in a field that shows "100%", or "12" in one that shows "11 pt": the app puts the unit back.
    static func isSameAmount(_ typed: String, _ shown: String?, original: String? = nil) -> Bool {
        func parse(_ text: String) -> (number: String, unit: Substring)? {
            guard let match = text.wholeMatch(of: #/(?:(\p{Sc})\h*)?([+−-]?)([0-9]*)(?:\.([0-9]+))?(?:\h*(%|°[CF]?|[A-Za-z]{1,3}))?/#),
                  !match.3.isEmpty || match.4 != nil,
                  match.1 == nil || match.5 == nil else { return nil }
            let sign = match.2 == "−" ? "-" : String(match.2)
            let whole = match.3.isEmpty ? "0" : match.3
            var fraction = match.4 ?? ""
            while fraction.last == "0" { fraction.removeLast() }
            return ("\(sign)\(whole).\(fraction)", match.1 ?? match.5 ?? "")
        }

        guard let shown, let input = parse(typed), let output = parse(shown),
              input.number == output.number else { return false }
        if !input.unit.isEmpty { return input.unit == output.unit }
        guard let prior = parse(original ?? "0") else { return false }
        if prior.unit.isEmpty { return ["", "%", "pt", "°"].contains(output.unit) }
        return prior.unit == output.unit && (prior.unit.wholeMatch(of: #/\p{Sc}/#) != nil
            || ["%", "pt", "°", "°C", "°F", "kg", "g", "lb", "ms", "s", "px", "mm", "cm", "m", "MB", "Mb"].contains(prior.unit))
    }

    static func amount(_ text: String) -> Double? {
        let parts = text.split { !($0.isASCII && $0.isNumber) && !"+-.".contains($0) }
        guard parts.count == 1, text.count(where: \.isLetter) <= 3 else { return nil }
        return Double(parts[0])
    }

    static func isAddressBar(_ control: VerifiedControl) -> Bool {
        control.role == "AXTextField" && ["smart search field", "address and search bar"].contains(control.label.lowercased())
    }

    /// Calculator's two keys. Only `OnePlan`, which checks that this is a calculator, may ask for them.
    static func isHarmlessClear(_ label: String) -> Bool { label == "All Clear" || label == "Clear" }

    static let maxValueBytes = 4000

    private enum Step: Sendable, Equatable {
        /// A nil `expectedValue` writes over whatever the fresh read shows, which must be readable and different.
        case setValue(label: String, value: String, expectedValue: String?)
        case click(label: String, expectLabel: String, alternative: String? = nil)
        case otherwise(String)
        case join(String)
        case wait(label: String)
        /// Only Perry's own quick pick may use this. The proof is any visible change, not a named one.
        case press(label: String, role: String)
    }

    private struct Abort: Error {
        let reason: VerifiedPlanError.Reason
        var leftWindow = false
        /// The window was mid-change, so another look can succeed.
        var midChange = false
        init(_ reason: VerifiedPlanError.Reason, leftWindow: Bool = false, midChange: Bool = false) {
            self.reason = reason
            self.midChange = midChange
            self.leftWindow = leftWindow
        }
    }

    private enum Poll<T> {
        case done(T)
        case pending(VerifiedPlanError.Reason)
    }

    private var steps: [Step]
    private let timing: Timing
    private let jumps: [Int: Int]
    private struct Reads: Sendable {
        var before = Set<String>()
        var after = Set<String>()
    }
    private let reads: [Reads]
    var branches: Bool { !jumps.isEmpty }

    init(wire: JSONValue, timing: Timing = .live) throws {
        guard case .object(let root) = wire, root.count == 1, case .array(let rows)? = root["steps"],
              (1...Self.maxSteps).contains(rows.count) else { throw Self.invalid(nil, "expected 1 to 12 steps") }
        steps = try rows.enumerated().map { try Self.parse($1, index: $0) }
        self.timing = timing
        // Both routes must be complete and forward-only before the first input.
        var open: [(start: Int, button: String, second: String, split: Int?)] = []
        var edges: [Int: Int] = [:]
        for (i, step) in steps.enumerated() {
            switch step {
            case .click(let button, _, let second?):
                open.append((i, button, second, nil))
            case .otherwise(let label):
                guard var branch = open.popLast(), branch.second == label, branch.split == nil,
                      i > branch.start + 1 else { throw Self.invalid(i, "unmatched else") }
                branch.split = i
                edges[branch.start] = i + 1
                open.append(branch)
            case .join(let label):
                guard let branch = open.popLast(), branch.button == label,
                      let split = branch.split, i > split + 1 else { throw Self.invalid(i, "unmatched end") }
                edges[split] = i + 1
            default: break
            }
        }
        guard open.isEmpty else { throw Self.invalid(nil, "incomplete branch") }
        jumps = edges

        // Walk the forward graph backwards. Read only the current proof and the next
        // precondition on this path. A branch has no successor until the app chooses one.
        var reads = Array(repeating: Reads(), count: steps.count + 1)
        for i in steps.indices.reversed() {
            let next = reads[i + 1].before
            switch steps[i] {
            case .otherwise: reads[i].before = reads[edges[i] ?? steps.count].before
            case .join, .wait: reads[i].before = next
            case .setValue(let label, _, _), .press(let label, _):
                reads[i] = Reads(before: [label], after: next.union([label]))
            case .click(_, _, nil): reads[i].after = next
            case .click: break
            }
        }
        self.reads = reads
    }

    var count: Int { steps.count }

    /// Tabs, rows and checkboxes say themselves whether they were pressed.
    var endsWithPlainPress: Bool {
        if case .press(_, let role) = steps.last { !["AXCheckBox", "AXRadioButton", "AXRow"].contains(role) } else { false }
    }

    var isQuickPress: Bool {
        steps.contains { if case .press = $0 { true } else { false } }
    }

    /// Only Perry's local compiler may omit an old value. Keep the actual values out of the tool transcript.
    func boundForExecution(to initial: [String: String]) throws -> Self {
        var plan = self
        plan.steps = try steps.enumerated().map { index, step in
            guard case .setValue(let label, let value, nil) = step else { return step }
            guard let old = initial[label], old != value else { throw Self.invalid(index, "missing local field observation") }
            return .setValue(label: label, value: value, expectedValue: old)
        }
        return plan
    }

    func receipt(matching goal: String) -> String? {
        guard let intent = VerifiedPlanCompiler.parse(goal),
              steps.count == intent.edits.count + (intent.click == nil ? 0 : 1) else { return nil }
        for (step, edit) in zip(steps, intent.edits) {
            guard case .setValue(let label, let value, let expected) = step, label == edit.label, value == edit.value,
                  edit.old == nil || expected == edit.old else { return nil }
        }
        if let click = intent.click {
            guard case .click(let button, let expectLabel, nil)? = steps.last,
                  button == click.button, expectLabel == click.expected else { return nil }
        }
        return intent.receipt
    }

    private static func invalid(_ step: Int?, _ detail: String) -> VerifiedPlanError {
        VerifiedPlanError(reason: .invalidPlan, step: step, verified: 0, possibleSideEffect: false, detail: detail)
    }

    private static func parse(_ value: JSONValue, index: Int) throws -> Step {
        guard case .array(let row) = value, (2...4).contains(row.count),
              case .string(let action) = row[0] else { throw invalid(index, "expected a step array") }
        func text(_ position: Int, label: Bool = false) throws -> String {
            guard case .string(let string) = row[position],
                  string.utf8.count <= (label ? maxLabelBytes : maxValueBytes),
                  !label || !string.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                throw invalid(index, "invalid label or field value")
            }
            return string
        }
        let label = try text(1, label: true)
        if action == "wait", row.count == 2 { return .wait(label: label) }
        guard ["set", "fill"].contains(action) ? !PreparedText.isPassword(label) : !PreparedText.isSensitive(label) || (action == "press" && isHarmlessClear(label)) else {
            throw VerifiedPlanError(reason: .sensitiveTarget, step: index, verified: 0, possibleSideEffect: false, detail: nil)
        }
        switch (action, row.count) {
        case ("set", 4):
            let expected = try text(2)
            let newValue = try text(3)
            guard newValue.utf16.count <= 2000, newValue.rangeOfCharacter(from: .controlCharacters) == nil,
                  newValue != expected else { throw invalid(index, "expected a different single-line value") }
            return .setValue(label: label, value: newValue, expectedValue: expected)
        case ("fill", 3):
            let newValue = try text(2)
            guard !newValue.isEmpty, newValue.utf16.count <= 2000, newValue.rangeOfCharacter(from: .controlCharacters) == nil
            else { throw invalid(index, "expected a non-empty single-line value") }
            return .setValue(label: label, value: newValue, expectedValue: nil)
        case ("branch", 4):
            let first = try text(2, label: true), second = try text(3, label: true)
            guard Set([label, first, second]).count == 3 else { throw invalid(index, "expected distinct outcomes") }
            return .click(label: label, expectLabel: first, alternative: second)
        case ("else", 2): return .otherwise(label)
        case ("end", 2): return .join(label)
        case ("click", 3):
            let expect = try text(2, label: true)
            guard expect != label else { throw invalid(index, "expected a new label") }
            return .click(label: label, expectLabel: expect)
        case ("press", 3):
            let role = try text(2, label: true)
            guard pressableRoles.contains(role) else { throw invalid(index, "unknown control kind") }
            return .press(label: label, role: role)
        default:
            throw invalid(index, "unknown action or wrong argument count")
        }
    }

    /// Returns the number of verified steps, which is every step on success. Both closures must honor cancellation.
    func run(
        spokenLabels: Bool = false,
        anchored: Bool = false,
        runID: UUID? = nil,
        confirmPress: (@Sendable (VerifiedControl) async throws -> Bool)? = nil,
        read: @Sendable (_ valueLabels: Set<String>) async throws -> [VerifiedControl],
        perform: @Sendable (VerifiedAction, VerifiedControl) async throws -> Void,
        wake: (@Sendable (Duration) async throws -> Void)? = nil
    ) async throws -> Int {
        let planDeadline = timing.now() + timing.totalTimeout
        var verified = 0
        var index = 0
        var acted = false
        var conditions: [(chosen: String, other: String)] = []
        // A successful readback is the next step's preflight. perform revalidates the live control.
        var evidence: [VerifiedControl]?

        func visible(_ label: String, in controls: [VerifiedControl]) -> [VerifiedControl] {
            controls.filter { $0.isVisible && $0.matches(label, spoken: spokenLabels) }
        }

        func snapshot() async throws -> [VerifiedControl] {
            try Task.checkCancellation()
            let valueLabels = acted ? reads[index].after : reads[index].before
            do { return try await read(valueLabels) } catch let error as CancellationError {
                throw error
            } catch {
                try Task.checkCancellation()
                let failure = error as? VerifiedAXSession.Failure
                throw Abort(.readFailed, leftWindow: failure == .windowChanged || failure == .modalPresent, midChange: failure == .staleControl)
            }
        }

        func act(_ action: VerifiedAction, _ control: VerifiedControl) async throws {
            try Task.checkCancellation()
            guard timing.now() < planDeadline else { throw Abort(.planTimedOut) }
            if let controls = evidence {
                for condition in conditions {
                    guard visible(condition.chosen, in: controls).count == 1,
                          visible(condition.other, in: controls).isEmpty else { throw Abort(.expectationNotReached) }
                }
            }
            conditions.removeAll()
            evidence = nil
            acted = true
            do { try await perform(action, control) } catch let error as CancellationError {
                throw error
            } catch {
                try Task.checkCancellation()
                if error is NothingSent { acted = false }
                throw Abort(.actionFailed)
            }
        }

        func poll<T>(afterPress: Bool = false, within limit: Duration? = nil, rereads: Bool = false, _ evaluate: ([VerifiedControl]) throws -> Poll<T>) async throws -> T {
            let deadline = min(timing.now() + (limit ?? timing.evidenceTimeout), planDeadline)
            var delay = afterPress ? min(.milliseconds(1), timing.initialPoll) : timing.initialPoll
            while true {
                try Task.checkCancellation()
                let controls: [VerifiedControl]
                if let evidence { controls = evidence } else {
                    do { controls = try await snapshot() } catch let abort as Abort where rereads && abort.midChange && timing.now() < deadline {
                        try await timing.sleep(delay)
                        continue
                    }
                }
                evidence = nil
                try Task.checkCancellation()
                guard timing.now() < planDeadline else { throw Abort(.planTimedOut) }
                switch try evaluate(controls) {
                case .done(let value):
                    evidence = controls
                    return value
                case .pending(let reason):
                    let remaining = deadline - timing.now()
                    guard remaining > .zero else {
                        throw Abort(timing.now() >= planDeadline ? .planTimedOut : reason)
                    }
                    try await (wake ?? timing.sleep)(min(delay, remaining))
                    delay = min(delay * 2, timing.maxPoll)
                }
            }
        }

        do {
            var next = 0
            while next < steps.count {
                let position = next, step = steps[position]
                next += 1
                index = position
                acted = false
                if let runID, PerfMark.isRecording { PerfMark.write("plan.step.\(position).begin", runID: runID) }
                switch step {
                case .setValue(let label, let value, let expected):
                    var before: [VerifiedControl] = []
                    func fields(in controls: [VerifiedControl]) -> [VerifiedControl] {
                        // A search box and its magnifier button often share a name.
                        // So do a box and the words beside it, which can't be filled.
                        let named = visible(label, in: controls), matches = named.contains { Self.isField($0.role) } ? named.filter { $0.role != "AXStaticText" } : named
                        let boxes = matches.filter(Self.runsWhenFilled)
                        return boxes.count == 1 && matches.count(where: { Self.isField($0.role) }) == 1 ? boxes : matches
                    }
                    let field = try await poll { controls -> Poll<VerifiedControl> in
                        let matches = fields(in: controls)
                        guard matches.count <= 1 else { throw Abort(.labelAmbiguous) }
                        guard let control = matches.first else { return .pending(.labelMissing) }
                        guard Self.isField(control.role) else { throw Abort(.wrongRole) }
                        guard control.enabled else { return .pending(.disabled) }
                        if let expected {
                            guard control.value?.utf8.elementsEqual(expected.utf8) == true else { throw Abort(.valueMismatch) }
                        } else {
                            guard let current = control.value else { throw Abort(.readFailed) }
                            guard current != value else { throw Abort(.alreadyHoldsValue) }
                        }
                        before = controls.filter { $0.label != label }
                        return .done(control)
                    }
                    try await act(.setValue(value), field)
                    let filledAt = timing.now(), runs = Self.runsWhenFilled(field), opensPage = Self.isAddressBar(field)
                    var changed = false
                    do {
                        try await poll(within: opensPage ? timing.pressTimeout : runs ? timing.searchTimeout : nil) { controls -> Poll<Void> in
                            let matches = fields(in: controls)
                            guard matches.count <= 1 else { throw Abort(.labelAmbiguous) }
                            guard let control = matches.first, Self.isField(control.role),
                                  opensPage || control.value?.utf8.elementsEqual(value.utf8) == true
                                    || (Self.amount(field.value ?? "") != nil && Self.isSameAmount(value, control.value, original: field.value)) else {
                                // Some boxes take nothing but typing, and say so by not changing at all.
                                guard matches.first?.value != field.value || timing.now() - filledAt < .seconds(1) else { throw Abort(.readbackMismatch) }
                                return .pending(.readbackMismatch)
                            }
                            guard runs else { return .done(()) }
                            // The next step needs the results, not just the words in the box. Suggestions under an address
                            // bar are not a page, so that one waits for the window to change its title.
                            changed = !controls.filter { $0.label != label }.elementsEqual(before) { $0.looksLike($1) }
                            return changed && !opensPage ? .done(()) : .pending(.nothingChanged)
                        }
                    } catch let abort as Abort where runs && abort.reason == .nothingChanged && (changed || !opensPage) {
                        // Two searches can both find nothing, and two pages can share a title.
                        evidence = nil
                    } catch let abort as Abort where runs && abort.leftWindow && position == steps.count - 1 {
                        evidence = nil
                    }
                case .otherwise:
                    guard let join = jumps[position] else { throw Abort(.invalidPlan) }
                    next = join
                    continue
                case .join: continue
                case .click(let label, let expectLabel, let alternative):
                    let button = try await poll { controls -> Poll<VerifiedControl> in
                        guard visible(expectLabel, in: controls).isEmpty,
                              alternative.map({ visible($0, in: controls).isEmpty }) ?? true else { throw Abort(.expectationAlreadyPresent) }
                        let matches = visible(label, in: controls)
                        guard matches.count <= 1 else { throw Abort(.labelAmbiguous) }
                        guard let control = matches.first else {
                            if anchored { throw Abort(.labelMissing) }
                            return .pending(.labelMissing)
                        }
                        guard control.role == "AXButton" else { throw Abort(.wrongRole) }
                        guard control.enabled else {
                            if anchored { throw Abort(.disabled) }
                            return .pending(.disabled)
                        }
                        return .done(control)
                    }
                    try await act(.click, button)
                    let first = try await poll(afterPress: true) { controls -> Poll<Bool> in
                        let a = visible(expectLabel, in: controls).count
                        let b = alternative.map { visible($0, in: controls).count } ?? 0
                        guard a + b <= 1 else { throw Abort(.labelAmbiguous) }
                        return a + b == 0 ? .pending(.expectationNotReached) : .done(a == 1)
                    }
                    if let alternative, let second = jumps[position] {
                        if !first { next = second }
                        conditions.append(first ? (expectLabel, alternative) : (alternative, expectLabel))
                        if !reads[next].before.isEmpty { evidence = nil }
                    }
                case .press(let label, let role):
                    var before: [VerifiedControl] = []
                    let control = try await poll { controls -> Poll<VerifiedControl> in
                        let key = PreparedText.spokenLabel(label)
                        let matches = controls.filter { $0.isVisible && PreparedText.spokenLabel($0.label) == key }
                        guard matches.count <= 1 else { throw Abort(.labelAmbiguous) }
                        guard let control = matches.first, control.role == role, control.label == label else { throw Abort(.labelMissing) }
                        guard control.enabled else { throw Abort(.disabled) }
                        before = controls
                        return .done(control)
                    }
                    try await act(.click, control)
                    if steps.count == 1, try await confirmPress?(control) == true {
                        try Task.checkCancellation()
                        guard timing.now() < planDeadline else { throw Abort(.planTimedOut) }
                        break
                    }
                    do {
                        try await poll(afterPress: true, within: Self.isHarmlessClear(label) ? timing.clearTimeout : timing.pressTimeout, rereads: true) { controls -> Poll<Void> in
                            // A selectable control proves itself: it must end up selected, or a checkbox must flip.
                            if let was = control.value, let now = controls.first(where: { $0.label == label && $0.role == role })?.value {
                                let landed = role == "AXCheckBox" ? now != was : now == "1"
                                return landed ? .done(()) : .pending(.nothingChanged)
                            }
                            return controls.elementsEqual(before) { $0.looksLike($1) } ? .pending(.nothingChanged) : .done(())
                        }
                    } catch let abort as Abort where abort.leftWindow {
                        // A dialog or a new window in the same app can be the result.
                        evidence = nil
                    } catch let abort as Abort where abort.reason == .nothingChanged && Self.isHarmlessClear(label) {
                        // It was already clear.
                        evidence = nil
                    }
                case .wait(let label):
                    try await poll { controls -> Poll<Void> in
                        let matches = visible(label, in: controls)
                        guard matches.count <= 1 else { throw Abort(.labelAmbiguous) }
                        return matches.isEmpty ? .pending(.labelMissing) : .done(())
                    }
                }
                verified += 1
                if let runID, PerfMark.isRecording { PerfMark.write("plan.step.\(position).verified", runID: runID) }
            }
            return verified
        } catch let abort as Abort {
            var failure = VerifiedPlanError(reason: abort.reason, step: index, verified: verified, possibleSideEffect: acted, detail: nil)
            if isQuickPress || anchored, !failure.needsReconciliation {
                switch abort.reason {
                case .labelAmbiguous: failure.blockedReason = QuickPick.Blocked.ambiguous.rawValue
                case .disabled: failure.blockedReason = QuickPick.Blocked.disabled.rawValue
                case .labelMissing, .wrongRole, .readFailed, .actionFailed, .planTimedOut, .expectationAlreadyPresent:
                    failure.blockedReason = QuickPick.Blocked.changed.rawValue
                default: break
                }
            }
            throw failure
        }
    }
}
