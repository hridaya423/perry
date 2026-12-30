import Foundation
import PerryBrain

/// Turns a request into a verified plan only when the whole sentence is explicit, complete and unconditional.
/// Anything else returns nil and takes the normal model path. Parsing never reads the screen.
///
///     Set City to Oslo
///     Set "First name" to "Ada Lovelace", Region from West to East
///     Set the City field to Oslo, then click Overview and wait for Details
///     Click Overview and wait for Details
///
/// Values and labels are one bare word or one double-quoted phrase. Extra words, conditions, a second sentence or
/// anything after the plan make the request ambiguous, so none of them parse.
enum VerifiedPlanCompiler {
    struct Edit: Sendable, Equatable {
        let label: String
        let value: String
        /// Set only when the request states what the field must hold now. Otherwise the field is written over
        /// whatever the run's own fresh read shows.
        let old: String?
    }

    struct Click: Sendable, Equatable {
        let button: String
        let expected: String
        var receipt: String { "Clicked \(button). \(expected) appeared." }
    }

    struct Intent: Sendable, Equatable {
        let edits: [Edit]
        let click: Click?

        var receipt: String {
            let summary = edits.isEmpty ? nil : edits.count == 1 ? "Set one field." : "Set \(edits.count) fields."
            return [summary, click?.receipt].compactMap { $0 }.joined(separator: " ")
        }

        /// True when one cheap read shows every named control exactly once, usable, and the transition not yet done.
        /// This only decides whether the local route is worth trying. The plan re-checks every step itself.
        func isReady(in controls: [VerifiedControl], spokenLabels: Bool = false) -> Bool {
            func only(_ label: String) -> VerifiedControl? {
                let matches = controls.filter { $0.label.compare(label, options: [.caseInsensitive, .widthInsensitive]) == .orderedSame }
                guard matches.count == 1, let match = matches.first, match.matches(label, spoken: spokenLabels) else { return nil }
                return match
            }
            for edit in edits {
                guard let field = only(edit.label), field.role == "AXTextField", field.enabled,
                      let current = field.value, current != edit.value, edit.old == nil || current == edit.old
                else { return false }
            }
            guard let click else { return true }
            guard let button = only(click.button), button.role == "AXButton", button.enabled else { return false }
            return !controls.contains { $0.matches(click.expected, spoken: spokenLabels) }
        }
    }

    struct Compiled: Sendable {
        let goal: String
        let intent: Intent
        let call: ToolCall
        let receipt: String
    }

    static let maxGoalBytes = 480
    static let maxEdits = 8
    static let maxQuotedValueCharacters = 200

    /// Between drain and consensus, Apple may finish the last word of the expected label.
    /// A changed button, new word or correction must go through the full recognizer.
    static func completesSpokenClick(_ checked: String, with transcript: String) -> Bool {
        guard transcript.utf8.starts(with: checked.utf8),
              let before = FirstEvidence.verifiedClick(checked),
              let after = FirstEvidence.verifiedClick(transcript),
              before.button == after.button, after.expected.hasPrefix(before.expected),
              !TranscriptStability.hasRiskyEnding(transcript) else { return false }
        return after.expected.dropFirst(before.expected.count).allSatisfy(\.isLetter)
    }

    static func compile(_ goal: String, reusing prepared: Compiled?) -> Compiled? {
        if let prepared, prepared.goal.utf8.elementsEqual(goal.utf8) { return prepared }
        return compile(goal)
    }

    static func compile(_ goal: String) -> Compiled? {
        guard let intent = parse(goal), intent.edits.isEmpty || !PreparedText.isSensitive(goal) else { return nil }
        var steps = intent.edits.map { edit -> JSONValue in
            let words = edit.old.map { ["set", edit.label, $0, edit.value] } ?? ["fill", edit.label, edit.value]
            return .array(words.map(JSONValue.string))
        }
        if let click = intent.click {
            steps.append(.array([.string("click"), .string(click.button), .string(click.expected)]))
        }
        let wire = JSONValue.object(["steps": .array(steps)])
        guard let plan = try? VerifiedPlan(wire: wire), let receipt = plan.receipt(matching: goal) else { return nil }
        return Compiled(goal: goal, intent: intent, call: ToolCall(id: UUID().uuidString, name: VerifiedPlanTool.name, arguments: wire), receipt: receipt)
    }

    static func parse(_ goal: String) -> Intent? {
        let goal = goal.trimmingCharacters(in: .whitespacesAndNewlines)
        guard goal.utf8.count <= maxGoalBytes, !goal.isEmpty,
              goal.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) }) else { return nil }
        if goal.range(of: #"^(?:click|tap) "#, options: [.regularExpression, .caseInsensitive]) != nil {
            return FirstEvidence.verifiedClick(goal).map { Intent(edits: [], click: Click(button: $0.button, expected: $0.expected)) }
        }
        guard let (head, tail) = splitAtThen(goal) else { return nil }
        var click: Click?
        if let tail {
            guard let next = FirstEvidence.verifiedClick(tail) else { return nil }
            click = Click(button: next.button, expected: next.expected)
        }
        guard let edits = parseEdits(head, allowFinalPeriod: tail == nil) else { return nil }
        return Intent(edits: edits, click: click)
    }

    /// Nil when ", then " appears twice or a quote is left open. The tail is nil when it never appears.
    private static func splitAtThen(_ goal: String) -> (head: String, tail: String?)? {
        var quoted = false
        var found: Range<String.Index>?
        var index = goal.startIndex
        while index < goal.endIndex {
            if goal[index] == "\"" {
                quoted.toggle()
            } else if !quoted, let range = goal[index...].range(of: ", then ", options: [.anchored, .caseInsensitive]) {
                guard found == nil else { return nil }
                found = range
                index = range.upperBound
                continue
            }
            index = goal.index(after: index)
        }
        guard !quoted else { return nil }
        guard let found else { return (goal, nil) }
        return (String(goal[..<found.lowerBound]), String(goal[found.upperBound...]))
    }

    private static func parseEdits(_ text: String, allowFinalPeriod: Bool) -> [Edit]? {
        var reader = Reader(rest: Substring(text))
        guard reader.take("set ") || reader.take("change ") else { return nil }
        var edits: [Edit] = []
        var seen = Set<String>()
        repeat {
            _ = reader.take("the ")
            guard let label = reader.token(.label) else { return nil }
            _ = reader.take(" field")
            var old: String?
            if reader.take(" from ") {
                guard let current = reader.token(.value) else { return nil }
                old = current
            }
            guard reader.take(" to "), let value = reader.token(.value), value != old,
                  edits.count < maxEdits, seen.insert(PreparedText.key(label)).inserted else { return nil }
            edits.append(Edit(label: label, value: value, old: old))
        } while reader.take(", ") || reader.take(" and ")
        if allowFinalPeriod { _ = reader.take(".") }
        return reader.rest.isEmpty ? edits : nil
    }

    private struct Reader {
        enum Kind { case label, value }
        private static let token = #/[\p{L}\p{N}_-]+/#
        private static let label = #/[\p{L}\p{N}_-]+(?: [\p{L}\p{N}_-]+)*/#
        var rest: Substring

        mutating func take(_ literal: String) -> Bool {
            guard let range = rest.range(of: literal, options: [.anchored, .caseInsensitive]) else { return false }
            rest = rest[range.upperBound...]
            return true
        }

        mutating func token(_ kind: Kind) -> String? {
            if rest.first == "\"" {
                let body = rest.dropFirst()
                guard let end = body.firstIndex(of: "\"") else { return nil }
                let text = String(body[..<end])
                guard Self.accepts(quoted: text, kind) else { return nil }
                rest = body[body.index(after: end)...]
                return text
            }
            guard let match = rest.prefixMatch(of: Self.token) else { return nil }
            rest = rest[match.range.upperBound...]
            return String(match.output)
        }

        private static func accepts(quoted text: String, _ kind: Kind) -> Bool {
            guard !text.isEmpty, text == text.trimmingCharacters(in: .whitespaces) else { return false }
            switch kind {
            case .label:
                return text.wholeMatch(of: Self.label) != nil
            case .value:
                return text.count <= VerifiedPlanCompiler.maxQuotedValueCharacters && text.unicodeScalars.allSatisfy { scalar in
                    guard scalar != "\\", scalar != "\"" else { return false }
                    switch scalar.properties.generalCategory {
                    case .control, .format, .surrogate, .privateUse, .unassigned, .lineSeparator, .paragraphSeparator:
                        return false
                    case .spaceSeparator: return scalar == " "
                    default: return true
                    }
                }
            }
        }
    }
}
