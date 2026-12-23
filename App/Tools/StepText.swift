import Foundation
import PerryBrain

/// Steps as models write them, and as they are told back.
extension NamedStepsTool {
    private static let maxTextBytes = 40_000

    static func parse(_ text: String) -> [OnePlan.Step]? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.utf8.count <= 300, let spot = Spot(text) { return [.spot(spot)] }
        if let match = text.wholeMatch(of: #/(?i)((?:click|tap|press)\s.{1,200}?),?\s+(\d{1,2})\s+times/#), let count = Int(match.2), (1...50).contains(count), let once = parse(String(match.1)) {
            return Array(repeating: once, count: count).flatMap(\.self)
        }
        if text.contains(#/(?i)^(?:cmd|command|ctrl|control|opt|option|alt|shift)\+\S{1,9}$/#) { return Keys.presses(text)?.map { .key($0) } }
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
            return [.press(plain(rest))]
        }
    }

    static func told(_ step: OnePlan.Step) -> String { goal([step]) }

    static func unreadable(_ text: String) -> String {
        "can't read the step \"\(text.prefix(80))\". Start each step with open, press, write, type, menu, key, click, drag, scroll or chase."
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
            }
        }.joined(separator: ", ")
    }

    static func missing(_ step: OnePlan.Step) -> String {
        switch step {
        case .press(let name): "no single control you can use here is called \"\(name)\"."
        case .type: "the cursor isn't in anything Perry can type into. Press a field or document first, or name the field."
        case .open(let name), .menu(let name), .key(let name): "\"\(name)\" was not found."
        case .spot(let spot): "\(spot.told) can't be done here."
        }
    }
}
