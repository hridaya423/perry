import Foundation
import PerryBrain

/// Steps as models write them, and as they are told back.
extension NamedStepsTool {
    private static let maxTextBytes = 40_000
    static let documentPrefix = "document-"

    static func documentWrite(_ text: String, goal: String, observations: AgentObservationStore, runID: UUID) -> QuickPick.Choice? {
        let line = told(.type(text))
        guard line.utf8.count <= maxTextBytes, text.contains(where: { !$0.isWhitespace }),
              CursorText.typable(text) == text, OnePlan.mayWrite(text, for: goal) else { return nil }
        let call = ToolCall(id: documentPrefix + UUID().uuidString, name: name, arguments: .object(["steps": .array([.string(line)]), "quiet": .bool(true)]))
        observations.prepareDocumentWrite(text, call: call, runID: runID)
        return .init(call: call, receipt: CursorText.receipt(text), preparation: nil)
    }

    private static let shortcut = #/(?i)^(?:cmd|command|ctrl|control|opt|option|alt|shift)\+\S{1,9}$/#

    private enum Pattern {
        static let calculation = #/(?i)(?:work out|calculate|compute)\s+(.{1,300})/#
        static let fileSearch = #/(?i)(?:find|look for|locate|search for)\s+(.{0,200}?\b(?:files?|documents?|folders?|pdfs?|photos?|pictures?|screenshots?|videos?|spreadsheets?|presentations?)\b.{0,200})/#
        static let keyPress = #/(?i)(?:press|hit|tap)\s+(?:the\s+)?(?:key\s+(\S+)|(left|right|up|down)\s+arrow(?:\s+key)?|(\S+)\s+key)((?:\s+\d{1,3}\s+times)?)/#
        static let indirectSpot = #/(?i)(?:press|do|perform|mouse)\s+(.*(?:click|tap|drag|scroll|hover)\b.+)/#
        static let repetition = #/(?i)((?:click|tap|press)\s.{1,200}?),?\s+(\d{1,3})\s+times/#
        static let timedWait = #/(?i)wait\s+(for\s+)?(\d{1,3}(?:\.\d+)?)\s*(s|secs?|seconds?)?/#
        static let conditionalWait = #/(?i)wait\s+(?:for|until)\s+(.{1,200}?)(?:,\s*(\d{1,3})|,?\s+(?:for\s+)?(?:up to\s+|at most\s+)?(\d{1,3})\s*(?:s|secs?|seconds?))?/#
        static let hold = #/(?i)(?:hold|key|press)\s+(?:down\s+)?(\S{1,30})\s+(?:for\s+)?(\d{1,2}(?:\.\d+)?)\s*(?:s|secs?|seconds?)/#
        static let selectAll = #/(?i)select\s+(?:all|everything)/#
        static let navigation = #/(?i)(?:go|navigate|switch|change)\s+to\s+(.+)|(?:visit|launch|start|activate|focus)\s+(.+)/#
        static let setting = #/(?i)set\s+(?:the\s+)?(\S.*)\s+to\s+(\S.*)/#
        static let enter = #/(?is)enter\s+(.+)/#
        static let command = #/(?is)(open|press|click|select|choose|pick|push|hit|tick|check|tap|type|write|menu|key|hotkey)\s+(.+)/#
        static let filePrefix = #/^(?i)(?:the\s+)?(?:file|folder|document)\s+(?=["“']?[~\/])/#
        static let numberedControl = #/\[?\d{1,5}\]?[:\s]\s*(\p{L}{2}.*)/#
        static let numberPrefix = #/^\[?\d+\]?:|^\[/#
        static let escapedText = #/(?s)"((?:[^"\\]|\\.)*\\"(?:[^"\\]|\\.)*)"/#
        static let escapedCharacter = #/\\(["\\])/#
        static let quotedField = #/(?:"[^"]*"|“[^”]*”)( in )\S.*/#
    }

    static func parse(_ text: String) -> [OnePlan.Step]? {
        let text = Sum.filled(text).trimmingCharacters(in: .whitespacesAndNewlines)
        if text.lowercased() == "keep selected text" { return [.keepText] }
        if text.lowercased() == "paste kept text" { return [.pasteText] }
        if let match = text.wholeMatch(of: Pattern.calculation) { return [.sum(plain(String(match.1)))] }
        if text.utf8.count <= 2000, let step = FileStep(text) { return [.file(step)] }
        if let match = text.wholeMatch(of: Pattern.fileSearch) { return [.find(plain(String(match.1)))] }
        if let match = text.wholeMatch(of: Pattern.keyPress),
           let keys = Keys.presses("\(match.1 ?? match.2 ?? match.3 ?? "")\(match.4)") { return keys.map { .key($0) } }
        if text.utf8.count <= 300, let spot = Spot(text) { return [.spot(spot)] }
        if text.utf8.count <= 300, let match = text.wholeMatch(of: Pattern.indirectSpot), let spot = Spot(String(match.1)), spot.point != nil || spot.action == .scroll { return [.spot(spot)] }
        if let match = text.wholeMatch(of: Pattern.repetition), let count = Int(match.2), (1...500).contains(count), let once = parse(String(match.1)) {
            // A button called Left isn't pressed twenty times, and the arrow is.
            if count > 1, case .press(let name)? = once.first, once.count == 1, ["left", "right", "up", "down"].contains(name.lowercased()) { return Array(repeating: .key(name.lowercased()), count: count) }
            return Array(repeating: once, count: count).flatMap(\.self)
        }
        if let match = text.wholeMatch(of: Pattern.timedWait), let seconds = Double(match.2) {
            // "Wait for 299" is for a price or a count to show up.
            return [match.1 != nil && match.3 == nil && seconds > 15 ? .wait(8, String(match.2)) : .wait(seconds, nil)]
        }
        if let match = text.wholeMatch(of: Pattern.conditionalWait) {
            return [.wait((match.2 ?? match.3).flatMap { Double($0) } ?? 8, plain(String(match.1)))]
        }
        if let match = text.wholeMatch(of: Pattern.hold), Keys.parse(plain(String(match.1))) != nil, let seconds = Double(match.2) {
            return [.hold(plain(String(match.1)), seconds)]
        }
        if text.contains(shortcut) { return Keys.presses(text)?.map { .key($0) } }
        if text.wholeMatch(of: Pattern.selectAll) != nil { return Keys.presses("cmd+a")?.map { .key($0) } }
        if let match = text.wholeMatch(of: Pattern.navigation), let place = match.1 ?? match.2 { return [.open(plain(String(place)))] }
        if let match = text.wholeMatch(of: Pattern.setting) {
            let value = plain(String(match.2))
            return [.press(plain(String(match.1))), value.contains(where: \.isNumber) ? .type(value) : .press(value)]
        }
        if let match = text.wholeMatch(of: Pattern.enter) { return parse("type \(match.1)") }
        guard let match = text.wholeMatch(of: Pattern.command) else { return nil }
        let isText = ["type", "write"].contains(match.1.lowercased())
        guard text.utf8.count <= (isText ? maxTextBytes : 2000) else { return nil }
        var rest = String(match.2).trimmingCharacters(in: .whitespaces)
        switch match.1.lowercased() {
        case "open": return [.open(plain(rest.replacing(Pattern.filePrefix, with: "")))]
        case "type", "write":
            // Some models escape a line break twice. In code, which has quotes of its own, \n can be meant, but never in front of a formula.
            if !rest.contains("\n"), !plain(rest).contains("\"") || rest.contains("\\t=") { rest = rest.replacing("\\n", with: "\n").replacing("\\t", with: "\t") }
            // Or its quotes, though a string within a string keeps its own.
            if let words = unescaped(rest) { return [.type(words)] }
            guard match.1.lowercased() == "type" else { return [.type(plain(rest))] }
            let whole = plain(rest)
            guard whole == rest || whole.contains(where: { "\"“”".contains($0) }) else { return [.type(whole)] }
            // The words can hold "into" as well, so the last one names the field.
            guard let split = rest.range(of: " into ", options: [.backwards, .caseInsensitive]) ?? afterQuoted(rest) else { return [.type(plain(rest))] }
            return [.press(plain(String(rest[split.upperBound...]))), .type(plain(String(rest[..<split.lowerBound])))]
        case "menu": return [.menu(plain(rest))]
        case "key", "hotkey": return Keys.presses(plain(rest))?.map { .key($0) }
        default:
            // The number is from the list of controls, and the name says the same thing for longer.
            if let numbered = rest.wholeMatch(of: Pattern.numberedControl), rest.contains(Pattern.numberPrefix) { rest = String(numbered.1) }
            if plain(rest).contains(shortcut), let keys = Keys.presses(plain(rest)) { return keys.map { .key($0) } }
            return [.press(plain(rest))]
        }
    }

    static func told(_ step: OnePlan.Step) -> String { goal([step]) }

    static func unreadable(_ text: String) -> String {
        "can't read the step \"\(text.prefix(80))\". Start each step with open, press, write, type, menu, key, click, drag, scroll, hover, hold, wait, find file, copy file, move file, attach file, make folder, bin, work out or chase."
    }

    /// Perry's own plan, all in one call. It was made before any of its windows opened, so what it says at the end is told to the
    /// user only where Perry can read the result.
    static func planned(_ steps: [OnePlan.Step], say: String?) -> QuickPick.Choice {
        .init(call: ToolCall(id: UUID().uuidString, name: name, arguments: .object([
            "steps": .array(steps.map { .string(told($0)) }), "say": .string(say ?? ""), "planned": .bool(true),
        ])), receipt: "", preparation: nil)
    }

    /// One step of a plan, with what to tell the user once it is done.
    static func one(_ step: OnePlan.Step, told receipt: String) -> QuickPick.Choice {
        .init(call: ToolCall(id: UUID().uuidString, name: name, arguments: .object(["steps": .array([.string(told(step))]), "quiet": .bool(true)])), receipt: receipt, preparation: nil)
    }

    private static func unescaped(_ text: String) -> String? {
        guard let match = text.wholeMatch(of: Pattern.escapedText) else { return nil }
        return String(match.1).replacing(Pattern.escapedCharacter) { $0.1 }
    }

    /// Words in quotes end where the quotes do, so what follows says where they go: "Ann" in Name.
    private static func afterQuoted(_ text: String) -> Range<String.Index>? {
        text.wholeMatch(of: Pattern.quotedField).map { $0.1.startIndex..<$0.1.endIndex }
    }

    static func plain(_ text: String) -> String {
        for (open, close) in [("\"", "\""), ("“", "”"), ("<", ">")] where text.count > 2 && text.hasPrefix(open) && text.hasSuffix(close) {
            return String(text.dropFirst().dropLast())
        }
        return text
    }

    static func goal(_ steps: [OnePlan.Step]) -> String {
        steps.map { step in
            switch step {
            case .open(let name): "open \(name)"
            case .press(let name): "press \(name)"
            case .type(let text): "type \(text)"
            case .menu(let path): "menu \(path)"
            case .key(let keys): "key \(keys)"
            case .spot(let spot): spot.told
            case .wait(let seconds, let text): text.map { "wait for \($0), \(Int(seconds)) seconds" } ?? "wait \(seconds.formatted(.number.locale(Locale(identifier: "en_US_POSIX"))))"
            case .sum(let text): "work out \(text)"
            case .find(let text): "find file \(text)"
            case .file(let step): step.told
            case .keepText, .pasteText: step.name
            case .hold(let keys, let seconds): "hold \(keys) \(seconds.formatted(.number.locale(Locale(identifier: "en_US_POSIX")))) seconds"
            }
        }.joined(separator: ", ")
    }

    static func missing(_ step: OnePlan.Step) -> String {
        switch step {
        case .press(let name): "no single control you can use here is called \"\(name)\"."
        case .type: "the cursor isn't in anything that says it takes words. Press a field or document first, or name the field. If it does take them, send the same step again and Perry types anyway."
        case .open(let name), .menu(let name), .key(let name), .hold(let name, _), .sum(let name), .find(let name): "\"\(name)\" was not found."
        case .spot(let spot): "\(spot.told) can't be done here."
        case .keepText, .pasteText: "The selected text could not be transferred."
        case .file(let step): "\(step.told) can't be done here."
        case .wait(_, let text): "“\(text ?? "")” hasn't come up."
        }
    }
}
