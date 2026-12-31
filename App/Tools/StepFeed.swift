import CoreGraphics
import Foundation
import PerryBrain

/// A step at a place in the latest picture, or on something by its name.
struct Spot: Equatable, Sendable {
    static func == (one: Spot, other: Spot) -> Bool { one.told == other.told }

    enum Action: String, Sendable { case click, doubleclick, tripleclick, rightclick, hover, scroll, chase, drag }

    let action: Action
    var point: CGPoint?
    /// Where a drag ends.
    var end: CGPoint?
    var control: String?
    var endControl: String?
    /// What the model says is there.
    var what: String?
    /// "click the red square at the bottom left" describes what is seen, where "press Save" gives a name.
    var isDescribed = false
    /// The same places in pixels of the picture they came from, for telling the model.
    var seen: (point: CGPoint?, end: CGPoint?)?
    var held: [String] = []
    var direction: String?
    var amount: Int?

    private enum Pattern {
        static let click = #/(?i)((?:(?:cmd|command|shift|option|alt|ctrl|control)[+\- ])*)(click|tap|press|double[- ]?click|triple[- ]?click|right[- ]?click|hover)\s+(?:at\s+|on\s+|over\s+)?(.+)/#
        static let leadingPoint = #/(\(?\s*[\d.]+\s*,\s*[\d.]+\s*\)?)[\s,:;–—-]+(.*\p{L}.*)/#
        static let trailingPoint = #/(.*?\p{L}.*?)[\s,:;–—-]+(?:at\s+)?(\(?\s*[\d.]+\s*,\s*[\d.]+\s*\)?)/#
        static let description = #/^(?i)(?:the|an?)\s+\S/#
        static let repetition = #/\d\s+times$/#
        static let scroll = #/(?i)scroll\s+(up|down|left|right)(?:\s+(?:by\s+)?(\d{1,5}(?:\.\d+)?)|(\s+(?:all the way|(?:all the way )?to the (?:top|bottom|end|very \w+)))|\s+a (?:bit|little))?(?:\s*(lines?|times|clicks?|ticks?|notches|px|pixels|pages?|screens?))?(?:\s+(?:at|in|over)\s+(.+))?/#
        static let chasePoint = #/(?i)chase\s+(.*?\d\s*,\s*\d+(?:\.\d+)?.*?)(?:[\s,]+(\d{1,4})(?:\s+times)?)?/#
        static let chaseControl = #/(?i)chase\s+(\D+?)(?:[\s,]+(\d{1,4})(?:\s+times)?)?/#
        static let dragPoints = #/(?i)((?:(?:cmd|command|shift|option|alt|ctrl|control)[+\- ])*)drag\s+(?:from\s+)?(\(?\s*[\d.]+\s*,\s*[\d.]+\s*\)?)\s*(?:to|->|→)\s*(\(?\s*[\d.]+\s*,\s*[\d.]+\s*\)?)/#
        static let dragControls = #/(?i)((?:(?:cmd|command|shift|option|alt|ctrl|control)[+\- ])*)drag\s+(?:from\s+)?(["“<].+?["”>]|.+?)\s+(?:onto|into|to)\s+(.+)/#
        static let coordinates = #/\(?\s*(\d{1,5})(?:\.\d+)?\s*,\s*(\d{1,5})(?:\.\d+)?\s*\)?/#
    }

    /// "click 412,310", "shift click 412,310", "doubleclick Report.pdf" and "scroll down 5 at 412,310" and "drag 412,310 to 600,480".
    init?(_ text: String) {
        if let match = text.wholeMatch(of: Pattern.click) {
            let verb = match.2.lowercased().filter(\.isLetter), place = String(match.3).trimmingCharacters(in: .whitespaces)
            action = Action(rawValue: verb) ?? .click
            held = match.1.lowercased().split { !$0.isLetter }.map(String.init)
            if let point = Self.point(place) {
                self.point = point
            } else if let match = place.wholeMatch(of: Pattern.leadingPoint), let point = Self.point(String(match.1)) {
                self.point = point
                what = NamedStepsTool.plain(String(match.2).trimmingCharacters(in: CharacterSet(charactersIn: " ()")))
            } else if let match = place.wholeMatch(of: Pattern.trailingPoint), let point = Self.point(String(match.2)) {
                self.point = point
                what = NamedStepsTool.plain(String(match.1).trimmingCharacters(in: CharacterSet(charactersIn: " ()")))
            } else if action != .click || !held.isEmpty {
                control = NamedStepsTool.plain(place)
            } else if verb == "click", place.contains(Pattern.description), !place.contains(Pattern.repetition) {
                (control, isDescribed) = (place, true)
            } else { return nil }
        } else if let match = text.wholeMatch(of: Pattern.scroll) {
            action = .scroll
            direction = match.1.lowercased()
            let perUnit = switch match.4?.lowercased().prefix(4) { case "page", "scre": 20.0; case "px", "pixe": 1 / 40.0; default: 1.0 }
            amount = match.3 == nil ? match.2.flatMap { Double($0) }.map { max(1, Int(($0 * perUnit).rounded(.up))) } : 100
            if let place = match.5 {
                if let point = Self.point(String(place)) { self.point = point } else { control = NamedStepsTool.plain(String(place)) }
            }
        } else if let match = text.wholeMatch(of: Pattern.chasePoint), let spot = Spot("doubleclick \(match.1)"), let point = spot.point {
            action = .chase
            (self.point, what) = (point, spot.what)
            amount = match.2.flatMap { Int($0) }
        } else if let match = text.wholeMatch(of: Pattern.chaseControl) {
            (action, control, amount) = (.chase, NamedStepsTool.plain(String(match.1)), match.2.flatMap { Int($0) })
        } else if let match = text.wholeMatch(of: Pattern.dragPoints) {
            guard let start = Self.point(String(match.2)), let end = Self.point(String(match.3)), start != end else { return nil }
            action = .drag
            (point, self.end) = (start, end)
            held = match.1.lowercased().split { !$0.isLetter }.map(String.init)
        } else if let match = text.wholeMatch(of: Pattern.dragControls) {
            action = .drag
            held = match.1.lowercased().split { !$0.isLetter }.map(String.init)
            let start = String(match.2).trimmingCharacters(in: .whitespaces), end = String(match.3).trimmingCharacters(in: .whitespaces)
            if let point = Self.point(start) { self.point = point } else { control = NamedStepsTool.plain(start) }
            if let point = Self.point(end) { self.end = point } else { endControl = NamedStepsTool.plain(end) }
        } else { return nil }
    }

    init(clicking name: String) {
        (action, control) = (.click, name)
    }

    private static func point(_ text: String) -> CGPoint? {
        guard let match = text.wholeMatch(of: Pattern.coordinates), let x = Double(match.1), let y = Double(match.2) else { return nil }
        return CGPoint(x: x, y: y)
    }

    var told: String {
        let place = point.map { "\(Int($0.x)),\(Int($0.y))" } ?? control
        if action == .chase { return "chase \(place ?? "") \(amount ?? 20) times" }
        if action == .drag { return held.map { $0 + " " }.joined() + "drag \(place ?? "") to \(end.map { "\(Int($0.x)),\(Int($0.y))" } ?? endControl ?? "")" }
        return action == .scroll ? "scroll \(direction ?? "down") \(amount ?? 3)" + (place.map { " at \($0)" } ?? "")
            : (held.map { $0 + " " }.joined() + action.rawValue + " " + (place ?? ""))
    }

    /// Models often give a scroll in pixels.
    var lines: Int {
        let amount = amount ?? 3
        return min(max(amount > 100 ? amount / 40 : amount, 1), 100)
    }

    var receipt: String {
        let place = isDescribed ? what ?? control ?? "" : (seen?.point ?? point).map { "at \(Int($0.x)), \(Int($0.y))" } ?? control ?? ""
        let verb = switch action { case .click: "Clicked"; case .doubleclick: "Double-clicked"; case .tripleclick: "Triple-clicked"; case .rightclick: "Right-clicked"; case .hover: "Pointed"; case .scroll: "Scrolled \(direction ?? "down")"; case .chase: "Chased the thing"; case .drag: "Dragged" }
        if action == .drag, let end = seen?.end ?? end { return "Dragged from \(place.dropFirst(3)) to \(Int(end.x)), \(Int(end.y))." }
        if action == .drag, let endControl { return "Dragged \(place) to \(endControl)." }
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
    /// Each step as the model wrote it.
    private var texts: [String]
    private let draft: ToolDraft?
    private var states: AsyncStream<ToolDraft.State>.Iterator?
    private var taken = 0

    private(set) var isDocumentWrite = false

    init(documentText: String, call: ToolCall) {
        self.init([.type(documentText)], call: call)
        isDocumentWrite = true
    }

    init(_ steps: [OnePlan.Step], call: ToolCall) {
        (self.steps, self.call, draft) = (steps, call, nil)
        texts = call.arguments["steps"]?.arrayValue?.compactMap(\.stringValue) ?? []
    }

    init(call: ToolCall, draft: ToolDraft) {
        (steps, texts, self.call, self.draft, isOpen, states) = ([], [], call, draft, true, draft.states.makeAsyncIterator())
    }

    /// The model has fallen into writing the same few steps over and over. "click 5,5 30 times" is meant, and is one step here.
    var isLooping: Bool { texts.count >= 12 && Set(texts.suffix(12)).count <= 3 }

    /// It isn't going to stop either: what it does here changes something each time, so nothing else shows that it is lost.
    var isRunaway: Bool { texts.count >= 40 && Set(texts.suffix(40)).count <= 3 }

    /// What the user asked for, in the words as they were finally heard. The steps can be from before that.
    var request = "" { didSet { steps = steps.map(asSaid) } }

    /// The model has things looked up that it describes. For any other, what it describes is a name.
    var looksUp = false { didSet { steps = steps.map(asSaid) } }

    private func asSaid(_ step: OnePlan.Step) -> OnePlan.Step {
        switch step {
        case .type(let text) where !isDocumentWrite: .type(Errand.asSaid(text, in: request))
        case .spot(let spot) where spot.isDescribed && !looksUp: Self.named(spot)
        default: step
        }
    }

    static func named(_ spot: Spot) -> OnePlan.Step { spot.isDescribed ? .press(spot.control ?? "") : .spot(spot) }

    mutating func removeFirst(_ count: Int = 1) { steps.removeFirst(count) }
    mutating func replaceFirst(with others: [OnePlan.Step]) { steps.replaceSubrange(..<1, with: others) }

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
            texts.append(text)
            guard let read = NamedStepsTool.parse(text) else { throw NamedStepsTool.Stopped(reason: NamedStepsTool.unreadable(text)) }
            steps += read.map(asSaid)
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
        return text.prefix(24).count < 24 || text.contains("{=") || text.contains("\\") || "\"“".contains(text.first ?? "\"") ? nil : String(text)
    }

    /// As much of a text as ends with a whole word.
    static func wholeWords(_ text: String) -> String {
        guard let boundary = text.lastIndex(where: \.isWhitespace),
              let last = text[..<boundary].lastIndex(where: { !$0.isWhitespace }) else { return "" }
        return String(text[...last])
    }
}
