import Foundation
import PerryBrain

/// Steps as models write them, and as they are told back.
extension NamedStepsTool {
    private static let maxTextBytes = 40_000
    private static let shortcut = #/(?i)^(?:cmd|command|ctrl|control|opt|option|alt|shift)\+\S{1,9}$/#

    static func parse(_ text: String) -> [OnePlan.Step]? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.utf8.count <= 300, let spot = Spot(text) { return [.spot(spot)] }
        if let match = text.wholeMatch(of: #/(?i)((?:click|tap|press)\s.{1,200}?),?\s+(\d{1,3})\s+times/#), let count = Int(match.2), (1...500).contains(count), let once = parse(String(match.1)) {
            return Array(repeating: once, count: count).flatMap(\.self)
        }
        if let match = text.wholeMatch(of: #/(?i)wait\s+(?:for\s+)?(\d{1,3}(?:\.\d+)?)\s*(?:s|secs?|seconds?)?/#), let seconds = Double(match.1) { return [.wait(seconds, nil)] }
        if let match = text.wholeMatch(of: #/(?i)wait\s+(?:for|until)\s+(.{1,200}?)(?:,\s*(\d{1,3})|,?\s+(?:for\s+)?(?:up to\s+|at most\s+)?(\d{1,3})\s*(?:s|secs?|seconds?))?/#) {
            return [.wait((match.2 ?? match.3).flatMap { Double($0) } ?? 8, plain(String(match.1)))]
        }
        if let match = text.wholeMatch(of: #/(?i)(?:hold|key|press)\s+(?:down\s+)?(\S{1,30})\s+(?:for\s+)?(\d{1,2}(?:\.\d+)?)\s*(?:s|secs?|seconds?)/#), Keys.parse(plain(String(match.1))) != nil, let seconds = Double(match.2) {
            return [.hold(plain(String(match.1)), seconds)]
        }
        if text.contains(shortcut) { return Keys.presses(text)?.map { .key($0) } }
        guard let match = text.wholeMatch(of: #/(?is)(open|press|click|select|choose|tap|type|write|menu|key|hotkey)\s+(.+)/#) else { return nil }
        let isText = ["type", "write"].contains(match.1.lowercased())
        guard text.utf8.count <= (isText ? maxTextBytes : 2000) else { return nil }
        var rest = String(match.2).trimmingCharacters(in: .whitespaces)
        switch match.1.lowercased() {
        case "open": return [.open(plain(rest))]
        case "type", "write":
            // Some models escape a line break twice. In code, which has quotes of its own, \n can be meant.
            if !rest.contains("\n"), !plain(rest).contains("\"") { rest = rest.replacing("\\n", with: "\n").replacing("\\t", with: "\t") }
            // Or its quotes, though a string within a string keeps its own.
            if let words = unescaped(rest) { return [.type(words)] }
            guard match.1.lowercased() == "type" else { return [.type(plain(rest))] }
            let whole = plain(rest)
            guard whole == rest || whole.contains(where: { "\"“”".contains($0) }) else { return [.type(whole)] }
            // The words can hold "into" as well, so the last one names the field.
            guard let split = rest.range(of: " into ", options: [.backwards, .caseInsensitive]) else { return [.type(plain(rest))] }
            return [.press(plain(String(rest[split.upperBound...]))), .type(plain(String(rest[..<split.lowerBound])))]
        case "menu": return [.menu(plain(rest))]
        case "key", "hotkey": return Keys.presses(plain(rest))?.map { .key($0) }
        default:
            // The number is from the list of controls, and the name says the same thing for longer.
            if let numbered = rest.wholeMatch(of: #/\[?\d{1,5}\]?[:\s]\s*(\p{L}{2}.*)/#), rest.contains(#/^\[?\d+\]?:|^\[/#) { rest = String(numbered.1) }
            if plain(rest).contains(shortcut), let keys = Keys.presses(plain(rest)) { return keys.map { .key($0) } }
            return [.press(plain(rest))]
        }
    }

    static func told(_ step: OnePlan.Step) -> String { goal([step]) }

    static func unreadable(_ text: String) -> String {
        "can't read the step \"\(text.prefix(80))\". Start each step with open, press, write, type, menu, key, click, drag, scroll, hover, hold, wait or chase."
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
        guard let match = text.wholeMatch(of: #/(?s)"((?:[^"\\]|\\.)*\\"(?:[^"\\]|\\.)*)"/#) else { return nil }
        return String(match.1).replacing(#/\\(["\\])/#) { $0.1 }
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
            case .hold(let keys, let seconds): "hold \(keys) \(seconds.formatted(.number.locale(Locale(identifier: "en_US_POSIX")))) seconds"
            }
        }.joined(separator: ", ")
    }

    static func missing(_ step: OnePlan.Step) -> String {
        switch step {
        case .press(let name): "no single control you can use here is called \"\(name)\"."
        case .type: "the cursor isn't in anything that says it takes words. Press a field or document first, or name the field. If it does take them, send the same step again and Perry types anyway."
        case .open(let name), .menu(let name), .key(let name), .hold(let name, _): "\"\(name)\" was not found."
        case .spot(let spot): "\(spot.told) can't be done here."
        case .wait(_, let text): "“\(text ?? "")” hasn't come up."
        }
    }
}
