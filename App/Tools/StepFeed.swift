import CoreGraphics
import Foundation
import PerryBrain

/// A step at a place in the latest picture, or on a control by the number it has in the latest list.
struct Spot: Equatable, Sendable {
    enum Action: String, Sendable { case click, doubleclick, rightclick, scroll, chase, drag }

    let action: Action
    var point: CGPoint?
    /// Where a drag ends.
    var end: CGPoint?
    var control: String?
    var held: [String] = []
    var direction: String?
    var amount: Int?

    /// "click 412,310", "shift click 412,310", "click 3:12", "doubleclick Report.pdf" and "scroll down 5 at 412,310" and "drag 412,310 to 600,480".
    init?(_ text: String) {
        if let match = text.wholeMatch(of: #/(?i)((?:(?:cmd|command|shift|option|alt|ctrl|control)[+\- ])*)(click|tap|press|double[- ]?click|right[- ]?click)\s+(?:at\s+|on\s+)?(.+)/#) {
            let verb = match.2.lowercased().filter(\.isLetter), place = String(match.3).trimmingCharacters(in: .whitespaces)
            action = Action(rawValue: verb) ?? .click
            held = match.1.lowercased().split { !$0.isLetter }.map(String.init)
            if let point = Self.point(place) {
                self.point = point
            } else if let number = place.wholeMatch(of: #/\[?(\d{1,9}:\d{1,5})\]?/#), verb != "press" {
                control = String(number.1)
            } else if action != .click {
                control = NamedStepsTool.plain(place)
            } else { return nil }
        } else if let match = text.wholeMatch(of: #/(?i)scroll\s+(up|down|left|right)(?:\s+(?:by\s+)?(\d{1,3}))?(?:\s+(?:lines?|times|clicks?))?(?:\s+(?:at|in|over)\s+(.+))?/#) {
            action = .scroll
            direction = match.1.lowercased()
            amount = match.2.flatMap { Int($0) }
            if let place = match.3 {
                guard let point = Self.point(String(place)) else { return nil }
                self.point = point
            }
        } else if let match = text.wholeMatch(of: #/(?i)chase\s+(?:at\s+)?(\(?\s*[\d.]+\s*,\s*[\d.]+\s*\)?)(?:\s+(\d{1,3})(?:\s+times)?)?/#) {
            guard let point = Self.point(String(match.1)) else { return nil }
            action = .chase
            self.point = point
            amount = match.2.flatMap { Int($0) }
        } else if let match = text.wholeMatch(of: #/(?i)((?:(?:cmd|command|shift|option|alt|ctrl|control)[+\- ])*)drag\s+(?:from\s+)?(\(?\s*[\d.]+\s*,\s*[\d.]+\s*\)?)\s*(?:to|->|→)\s*(\(?\s*[\d.]+\s*,\s*[\d.]+\s*\)?)/#) {
            guard let start = Self.point(String(match.2)), let end = Self.point(String(match.3)), start != end else { return nil }
            action = .drag
            (point, self.end) = (start, end)
            held = match.1.lowercased().split { !$0.isLetter }.map(String.init)
        } else { return nil }
    }

    init(clicking name: String) {
        (action, control) = (.click, name)
    }

    private static func point(_ text: String) -> CGPoint? {
        guard let match = text.wholeMatch(of: #/\(?\s*(\d{1,5})(?:\.\d+)?\s*,\s*(\d{1,5})(?:\.\d+)?\s*\)?/#), let x = Double(match.1), let y = Double(match.2) else { return nil }
        return CGPoint(x: x, y: y)
    }

    /// The same step for `ui.steps`.
    var wire: JSONValue {
        var fields: [String: JSONValue] = ["action": .string(action.rawValue)]
        if let point { (fields["x"], fields["y"]) = (.number(point.x), .number(point.y)) }
        if let control { fields["elementID"] = .string(control) }
        if !held.isEmpty { fields["modifiers"] = .array(held.map(JSONValue.string)) }
        if let direction { fields["direction"] = .string(direction) }
        if let amount { fields["amount"] = .number(Double(amount)) }
        return .object(fields)
    }

    var told: String {
        let place = point.map { "\(Int($0.x)),\(Int($0.y))" } ?? control
        if action == .chase { return "chase \(place ?? "") \(amount ?? 20) times" }
        if action == .drag { return held.map { $0 + " " }.joined() + "drag \(place ?? "") to \(end.map { "\(Int($0.x)),\(Int($0.y))" } ?? "")" }
        return action == .scroll ? "scroll \(direction ?? "down") \(amount ?? 3)" + (place.map { " at \($0)" } ?? "")
            : (held.map { $0 + " " }.joined() + action.rawValue + " " + (place ?? ""))
    }

    var receipt: String {
        let place = point.map { "at \(Int($0.x)), \(Int($0.y))" } ?? control ?? ""
        let verb = switch action { case .click: "Clicked"; case .doubleclick: "Double-clicked"; case .rightclick: "Right-clicked"; case .scroll: "Scrolled \(direction ?? "down")"; case .chase: "Chased the thing"; case .drag: "Dragged" }
        if action == .drag, let end { return "Dragged from \(place.dropFirst(3)) to \(Int(end.x)), \(Int(end.y))." }
        return "\(verb) \(place)".trimmingCharacters(in: .whitespaces) + "."
    }
}

/// The steps of one call, which the model may still be writing.
struct StepFeed {
    private(set) var steps: [OnePlan.Step]
    private(set) var call: ToolCall
    private(set) var isOpen = false
    /// The model was cut off before the end of the call.
    private(set) var isCut = false
    /// A text step that is still being written, as far as it goes.
    private(set) var writing: String?
    private let draft: ToolDraft?
    private var states: AsyncStream<ToolDraft.State>.Iterator?
    private var taken = 0

    init(_ steps: [OnePlan.Step], call: ToolCall) { (self.steps, self.call, draft) = (steps, call, nil) }

    init(call: ToolCall, draft: ToolDraft) {
        (steps, self.call, self.draft, isOpen, states) = ([], call, draft, true, draft.states.makeAsyncIterator())
    }

    mutating func removeFirst(_ count: Int = 1) { steps.removeFirst(count) }
    mutating func replaceFirst(with step: OnePlan.Step) { steps[0] = step }

    /// Takes in what has arrived, without waiting.
    mutating func refresh() throws { if isOpen, let draft { try take(draft.state) } }

    /// Waits for more to arrive.
    mutating func wait() async throws {
        guard isOpen else { return }
        let state = await states?.next()
        try Task.checkCancellation()
        if let state { try take(state) } else { try refresh() }
    }

    mutating func waitForEnd() async throws { while isOpen { try await wait() } }

    private mutating func take(_ state: ToolDraft.State) throws {
        for text in state.items.dropFirst(taken) {
            taken += 1
            guard let read = NamedStepsTool.parse(text) else { throw NamedStepsTool.Stopped(reason: NamedStepsTool.unreadable(text)) }
            steps += read
        }
        writing = state.partial.flatMap(Self.text)
        if let whole = state.call {
            (call, isOpen) = (whole, false)
            guard whole.arguments["steps"]?.arrayValue?.count == taken else { throw NamedStepsTool.Stopped(reason: NamedStepsTool.unreadable("not a line of text")) }
        }
        if state.isCut { (isCut, isOpen) = (true, false) }
    }

    /// Quotes and escaped line breaks only make sense once all of it is there.
    private static func text(_ partial: String) -> String? {
        guard let match = partial.prefixMatch(of: #/(?i)\s*write\s+(?=\S)/#) else { return nil }
        let text = partial[match.range.upperBound...]
        return text.count < 24 || text.contains("\\") || "\"“".contains(text.first ?? "\"") ? nil : String(text)
    }

    /// As much of a text as ends with a whole word.
    static func wholeWords(_ text: String) -> String {
        guard let end = text.lastIndex(where: \.isWhitespace) else { return "" }
        return String(text[..<end].reversed().drop(while: \.isWhitespace).reversed())
    }
}
