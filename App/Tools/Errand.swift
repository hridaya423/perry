import Foundation

/// What the user asked for and what Perry has done about it so far, kept for as long as the run lasts.
struct Errand: Equatable, Sendable {
    var request = ""
    var seesPictures = false
    var done: [String] = []
    var typed: [String] = []
    /// How often each missing part was asked about. Only the model can tell a reworded part from a missed one, and it says so by
    /// answering without a tool, which always ends the task. A claim that comes with more steps has only skipped the question.
    var asked: [String: Int] = [:]
    var answersHeld = 0
    private(set) var actedAt: ContinuousClock.Instant?
    /// Where the last click landed when nothing came of it, until something else is done.
    private var deadSpot: DeadSpot?
    private struct DeadSpot: Equatable { let spot: CGPoint, clicks: Int, at: ContinuousClock.Instant }
    private static let maxAsked = 3

    /// Why a sentence from the model can't end the task yet, in words the model can act on.
    mutating func objection(to say: String, afterActing: Bool) -> String? {
        guard !request.isEmpty else { return nil }
        // Saying it again without steps always gets through, so this one is asked every time, within reason.
        if afterActing, answersHeld < Self.maxAsked, Self.wantsAnswer(request), !Self.isSum(request, say) {
            answersHeld += 1
            return "The task is still open: the user asked a question, and you wrote say before seeing the window below. Read it, then answer them in one sentence, without a tool."
        }
        let reason: String? = if Self.isPromise(say) {
            "say told the user what you will do, and the task ends when it is said."
        } else if Self.claimsUntyped(say, done: done + typed.map { "Typed “\($0)”." }) {
            "say told the user something was typed, and nothing has been."
        } else if let twice = typedTwice {
            "“\(twice.prefix(60))” was typed twice. If the first copy is still there and the user didn't ask for two, take it out."
        } else if let shortfall {
            shortfall
        } else if let part = Self.missing(from: request, done: done + (typed.isEmpty ? [] : Self.length(asked: request).map { ["\($0)"] } ?? []), say: ([say] + typed).joined(separator: " ")) {
            "the user also asked: “\(part)”."
        } else {
            nil
        }
        guard let reason, asked[reason, default: 0] < Self.maxAsked else { return nil }
        asked[reason, default: 0] += 1
        return "The task is still open: \(reason) Do what is left now. If nothing is, answer the user in one sentence, without a tool."
    }

    mutating func acted(at now: ContinuousClock.Instant = .now) { (actedAt, deadSpot) = (now, nil) }

    mutating func did(_ receipt: String, at now: ContinuousClock.Instant = .now) {
        done.append(receipt)
        let deadSpot = deadSpot
        acted(at: now)
        // The receipt for a click comes after what the click did is known.
        if receipt.contains("licked at ") { self.deadSpot = deadSpot }
    }

    mutating func missed(_ spot: CGPoint, clicks: Int, at now: ContinuousClock.Instant = .now) { deadSpot = DeadSpot(spot: spot, clicks: clicks, at: now) }

    /// A slow app may still wake up, so the same click is welcome again a few seconds later.
    func isDead(_ spot: CGPoint, clicks: Int, at now: ContinuousClock.Instant = .now) -> Bool {
        guard let deadSpot, deadSpot.clicks == clicks, now - deadSpot.at < .seconds(4) else { return false }
        return hypot(deadSpot.spot.x - spot.x, deadSpot.spot.y - spot.y) <= 8
    }

    /// A long text the user gave a length for, and what is still to be written of it.
    var shortfall: String? {
        guard let asked = Self.length(asked: request), case let count = typed.reduce(0, { $0 + WriteTool.words($1) }), count > 0, count < asked * 17 / 20 else { return nil }
        return "the user asked for \(asked) words, and only \(count) are written. Go on from where they end, with one more write step of about \(asked - count) words."
    }

    /// A second go in the right place leaves the first one behind in the wrong place, unless something took it out.
    private var typedTwice: String? {
        guard !done.contains(where: { $0.firstMatch(of: #/(?i)\b(?:cmd\+z|undo|delete|cut|clear)\b/#) != nil }) else { return nil }
        return typed.enumerated().first { $0.element.count > 1 && typed[..<$0.offset].contains($0.element) }?.element
    }

    // MARK: Parts

    /// "Open a page, write Shopping, and make it bold" has three parts.
    static func parts(of request: String) -> [String] {
        request.replacing(#/(\d),(?=\d{3}\b)/#) { String($0.1) }
            .split(separator: #/[,;:.?!](?=\s|$)|\n|\b(?:and|then|also|but)\b/#.ignoresCase())
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !content($0).isEmpty && !isRemark($0) }
    }

    /// "My eyes are struggling" says why, and "don't run it" says what to leave alone. Neither is a job.
    private static func isRemark(_ part: String) -> Bool {
        part.replacing("’", with: "'").firstMatch(of: #/(?i)^(?:so |well |look |please )?(?:(?:don't|do not|without|no need to) (?!forget)|my \w+(?: \w+)? (?:is|are|was|keeps?|hurts?|can't|won't|isn't|aren't)|(?:i'm|i am|it's|it is|there's|because|cos|since|as) )/#) != nil
    }

    /// The first part nothing done so far, nor the sentence about it, mentions. A key like cmd+b
    /// doesn't say what it is for, so each one pressed may stand for a part nobody mentioned.
    static func missing(from request: String, done: [String], say: String?) -> String? {
        let parts = parts(of: request), told = content((done + [say].compactMap(\.self)).joined(separator: " "))
        if !wantsAnswer(request), let part = parts.first(where: { !figures($0).isSubset(of: told) }) { return part }
        guard parts.count > 1 else { return nil }
        let left = parts.filter { part in !content(part).contains { word in told.contains { alike($0, word) } } }
        return left.count > done.count(where: isUnnamed) ? left.first : nil
    }

    private static func isUnnamed(_ step: String) -> Bool {
        step.hasPrefix("Pressed ") && step.firstMatch(of: #/(?i)^Pressed (?:return|enter|tab|esc|escape|cmd\+[as])\b/#) == nil
    }

    /// Numbers the user gave have to turn up somewhere. Small ones are left out, because "two more slides" can be done as "three in total".
    private static func figures(_ part: String) -> Set<String> { content(part).filter { (Int($0) ?? 0) >= 10 } }

    private static func alike(_ one: String, _ other: String) -> Bool {
        if one == other { return true }
        guard one.allSatisfy(\.isLetter), other.allSatisfy(\.isLetter) else { return false }
        // "Started" is "start", but "slides" isn't "slideshow".
        let shared = one.commonPrefix(with: other).count
        return shared >= 3 && [one, other].allSatisfy { endings.contains(String($0.dropFirst(shared))) }
    }

    private static let endings: Set<String> = ["", "s", "es", "e", "d", "ed", "ing", "er", "ers", "r", "or", "ly", "y", "ies", "ied", "ion", "ions", "ation", "ted", "ting", "ped", "ping", "ned", "ning"]

    private static let filler: Set<String> = [
        "the", "a", "an", "my", "me", "i", "i'd", "it", "it's", "its", "is", "are", "be", "to", "for", "of", "in", "on", "at", "up", "with", "from", "into",
        "that", "this", "these", "those", "them", "there", "here", "so", "just", "please", "can", "could", "would", "will", "you", "your", "we",
        "make", "put", "set", "do", "get", "give", "have", "got", "go", "want", "need", "like", "now", "really", "some", "any", "as", "if", "or",
        "um", "uh", "ok", "okay", "hey", "perry", "well", "kind", "sort", "thanks", "thank", "don't", "dont", "not", "no", "yes", "tell", "whether", "all",
        "one", "under", "below", "above", "other", "another", "each", "next", "after",
    ]

    private static func content(_ text: String) -> Set<String> {
        func words(_ text: String) -> Set<String> { Set(text.lowercased().split { !$0.isLetter && !$0.isNumber && $0 != "'" }.map(String.init)).subtracting(filler) }
        // "One under the other" is not a number.
        return words(text).isEmpty ? [] : words(SpokenNumbers.key(text))
    }

    // MARK: Kinds of request

    /// "A two thousand word story". Short lengths are left to the model.
    static func length(asked request: String) -> Int? {
        SpokenNumbers.key(request).replacing(#/(\d),(?=\d{3}\b)/#, with: { String($0.1) }).firstMatch(of: #/\b(\d{3,5})[ -]?words?\b/#).flatMap { Int($0.1) }
    }

    static func isPromise(_ say: String) -> Bool {
        say.replacing("’", with: "'").firstMatch(of: #/(?i)\b(?:I'll|I will|let me|I'm going to|I am going to|I'm about to)\b/#) != nil
    }

    /// The sentence is written along with the steps, so it can report typing that no step did.
    static func claimsUntyped(_ say: String?, done: [String]) -> Bool {
        say?.firstMatch(of: #/(?i)\b(?:typed|wrote|jotted|entered)\b/#) != nil && !done.contains { $0.contains("Typed") }
    }

    static func wantsAnswer(_ request: String) -> Bool {
        let request = request.replacing("’", with: "'")
        return request.firstMatch(of: #/(?i)\b(?:tell me|let me know|read me|read out|work out|calculate|figure out|add up)\b/#) != nil || parts(of: request).contains {
            $0.firstMatch(of: #/(?i)^(?:what|what's|which|who|who's|whose|how (?:much|many|long|big|old|far)|when|why|is|are|does|did|has|have i|have you)\b/#) != nil
        }
    }

    /// "What's 18 percent of 240?" is answered by a number Perry finds on screen before it says it.
    private static func isSum(_ request: String, _ say: String) -> Bool {
        SpokenNumbers.key(request).contains(where: \.isNumber) && say.contains(where: \.isNumber)
    }

    // MARK: Text that is already there

    /// Whether the user asked for words that are already there to go.
    static func asksToChangeText(_ request: String) -> Bool {
        request.firstMatch(of: #/(?i)\b(?:replac\w*|chang\w*|re-?writ\w*|re-?word\w*|re-?phras\w*|over-?writ\w*|clear\w*|delet\w*|eras\w*|remov\w*|wip\w*|edit\w*|fix\w*|correct\w*|translat\w*|instead|swap\w*|cut|empty|get rid|start (?:over|again)|shorten\w*|updat\w*|renam\w*|scrap|undo|turn .+ into)\b/#) != nil
    }

    private static func bare(_ text: String) -> String { text.filter { !$0.isWhitespace } }

    /// What Perry says instead of typing over the user's own words. Nil when it may go ahead.
    func objection(toLosing text: String?) -> String? {
        guard let text = text?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty, !Self.asksToChangeText(request),
              !Self.bare(typed.joined()).contains(Self.bare(text)) else { return nil }
        return "that would erase words the user already has there (“\(text.prefix(60))\(text.count > 60 ? "…" : "")”), and they didn't ask for that. Make a new document or note, or put the cursor after them with key cmd+down. If the user does want them changed, repeat the step with replaces set to true."
    }

    /// A file, a message or a drawing goes without Perry ever knowing what it was. In a field the key only takes out letters.
    func objection(toRemovingIn role: String?) -> String? {
        guard !request.isEmpty, !Self.asksToChangeText(request), !["AXTextField", "AXComboBox", "AXTextArea"].contains(role) else { return nil }
        return "that would delete whatever is selected, and the user didn't ask for anything to be removed. Leave empty boxes, sample words and other extras as they are. To take back your own last step, use key cmd+z. If what they asked is done, tell them now."
    }
}
