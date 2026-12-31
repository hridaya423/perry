import Foundation
import os

/// "Open Clock, go to the stopwatch and start it" is three presses. This finds them, and says which ones are safe to do
/// before the user has finished talking.
struct SpokenSteps: Equatable {
    let steps: [String]

    /// Presses and app launches. Anything else needs the full model.
    private static let presses: Set<String> = [
        "open", "launch", "start", "click", "tap", "press", "hit", "choose", "select", "pick", "switch", "go", "jump", "take", "bring",
        "stop", "play", "pause", "resume", "reset", "show",
    ]
    private static let otherVerbs: Set<String> = [
        "type", "write", "enter", "search", "find", "turn", "set", "make", "create", "add", "tell", "work", "calculate", "scroll",
        "close", "check", "look", "read", "send", "reply", "delete", "remove", "save", "copy", "paste", "drag", "move", "rename",
        "download", "figure", "give", "put", "change", "ask", "draft", "summarize", "summarise", "explain", "fill", "draw", "see",
    ]
    private static let joiners: Set<String> = ["and", "then", "next"]
    private static let chatter: Set<String> = [
        "i", "mean", "hey", "hi", "hello", "perry", "so", "ok", "okay", "right", "alright", "well", "yo", "yeah", "yes", "please", "listen",
        "now", "basically", "like", "just", "you", "know", "cool", "great", "nice", "thanks", "thank", "man", "bro", "dude", "me", "think", "let",
    ]
    private static let articles: Set<String> = ["the", "a", "an", "my", "on", "to", "up", "me"]
    /// The user may be taking back what they just said.
    private static let vetoes: Set<String> = [
        "actually", "wait", "no", "not", "don't", "dont", "never", "instead", "cancel", "undo", "sorry", "scratch", "if", "unless", "when",
        "until", "after", "before", "or", "without", "except", "maybe", "how", "what", "why", "where", "should", "could", "would",
    ]
    /// Pressing one of these can start, send, change or lose something, so it waits until the user lets go.
    private static let consequential: Set<String> = [
        "save", "start", "run", "stop", "play", "pause", "resume", "record", "accept", "agree", "allow", "deny", "decline", "apply", "ok",
        "okay", "yes", "done", "finish", "continue", "join", "call", "answer", "end", "leave", "reply", "forward", "print", "export",
        "import", "upload", "download", "update", "upgrade", "restart", "shut", "sleep", "lock", "sign", "log", "enable", "disable", "turn",
        "block", "follow", "like", "close", "new", "add", "create", "merge", "deploy", "approve", "reject", "connect", "disconnect", "eject",
        "book", "subscribe", "donate", "upvote", "vote", "mute", "hang", "launch", "build", "burn", "restore", "revert", "undo", "redo",
    ]

    init(_ said: String) {
        steps = OnePartial.answer(.steps(said)) {
            Self.clauses(Self.stepText(Self.withoutFillers(said))) { $0.hasPrefix("open ") ? QuickPick.opens($0) : $0.hasPrefix("go to ") && (QuickPick.site(in: $0) != nil || AppTools.isBrowserName($0.dropFirst(6))) }
        }
    }

    /// A typed path must name every destination. Speech can omit a verb or use a sound-alike.
    static func navigation(_ goal: String) -> [String]? {
        guard goal.utf8.count <= VerifiedPlanCompiler.maxGoalBytes, !goal.contains(where: \.isNewline),
              !goal.contains("?"), !takesBack(goal), !isConsequential(goal) else { return nil }
        let parts = QuickPick.spokenGoal(goal).split(separator: #/ *,? +(?:and +then|then|and) +| *, +/#, omittingEmptySubsequences: false)
        guard (2...VerifiedPlan.maxSteps).contains(parts.count) else { return nil }
        var names: [String] = []
        for part in parts {
            guard let match = part.wholeMatch(of: #/(?:go to|switch to|click|press|tap|select|choose) ([\p{L}\p{N}][\p{L}\p{N} _-]*)/#),
                  !QuickPick.opens(String(part)), QuickPick.eligible(String(part)) else { return nil }
            names.append(String(match.1))
        }
        return names
    }

    var isLiteral: Bool { steps.allSatisfy(Self.isPress) }

    /// People wrap a request in words that ask for nothing, and say one step many ways. "I mean, can you go to my browser, uh, pull up X"
    /// is "go to my browser, open X". Words to type or search for stay as they were said.
    private static func withoutFillers(_ said: String) -> String {
        if let known = known.withLock({ $0.last { $0.said == said } }) { return known.asked }
        let asked = words(said.replacingOccurrences(of: "\u{2019}", with: "'")).contains { reworded.contains($0) || $0.allSatisfy("uhmaer".contains) } ? reword(said) : said
        known.withLock { $0 = $0.suffix(15) + [(said, asked)] }
        return asked
    }

    /// Every partial is read several times over, and the next one repeats most of it.
    private static let known = OSAllocatedUnfairLock<[(said: String, asked: String)]>(initialState: [])

    /// Every rewording has one of these in it, and looking for them costs far less than trying each.
    private static let reworded: Set<String> = [
        "while", "until", "till", "til", "after", "when", "once", "there", "can", "could", "would", "will", "i", "i'd", "you", "let's", "let", "ahead", "on",
        "basically", "first", "now", "okay", "ok", "alright", "right", "well", "yeah", "please", "just", "like", "also", "or", "if", "real", "me", "head", "hop",
        "jump", "navigate", "back", "over", "in", "into", "onto", "inside", "get", "visit", "up", "keep", "scrolling", "look",
    ]

    private static func reword(_ said: String) -> String {
        let said = said.replacing(#/(?i)\b(?:u+h+m*|u+m+|a+h+|e+rm+|hm+)\b[,.]*\s*/#, with: "").replacingOccurrences(of: "\u{2019}", with: "'")
        let words = said.firstMatch(of: #/(?i)\b(?:type|write|enter|reply|send|message|draft|say|tell|text|tweet|email|note|remind|search|translate|call it|name it)\b/#)?.range.lowerBound ?? said.endIndex
        let asked = String(said[..<words])
            .replacing(#/(?i)\b(?:keep(?: on)?|start) scrolling\b/#, with: "scroll")
            .replacing(#/(?i)\bscroll( up)?(?: down)?(?: (?!until|till|til|and|then)\w+){0,4},? (?:and )?(?:until|till|til)\b(?: (?:you|we|u|i|it)(?:'ve| have)?\b)?(?: (?:(find|found|see|seen|spot|come across)|get to|got to|reach|hit)\b)?/#) {
                "scroll\($0.1 ?? " down"), then \($0.2 == nil ? "scroll to" : "find")"
            }
            .replacing(#/(?i)[,.]?\s*\b(?:and )?while (?:you(?:'?re| are)|ur|your|it(?:'s| is)) \w+ing(?: (?:down|up|through|it|that|this))*\b[,.]*/#, with: ", then")
            .replacing(#/(?i)[,.]?\s*\b(?:and )?(?:after that|(?:once|when|after) (?:you|that|it)(?:'re|'s|'ve| are| is| have| has)? (?:there|in|done|open|opens|opened|loads|loaded|up)|from there)\b[,.]*/#, with: ", then")
            .replacing(#/(?i)\b(?:can|could|would|will) you (?:(?:please|also|just) )*/#, with: "")
            .replacing(#/(?i)(^\s*|[,.;:?!]\s*|\b(?:and|then|so) )(?:(?:i mean|you know|i(?:'d| would) like (?:you )?to|i (?:want|need) (?:you )?to|i wanna|let's|let us|go ahead and|go on(?=,)|basically|first of all|first|now|okay|ok|alright|right|well|yeah|please|just|like|also)\b[,.]*\s*)+(?=\w)/#) { $0.1 }
            .replacing(#/(?i)\b(?:look|have a look|take a look)(?: (?:through|around|over|at))?(?: (?:it|them|that|there))?,? and (?=(?:then )?(?:go|open|click|switch|scroll)\b)/#, with: "")
            .replacing(#/(?i),? (?:or something(?: like that)?|or whatever|if you can|if possible|real quick|for me)(?=\s*(?:[,.;?!]|$|\band\b|\bthen\b))/#, with: "")
            .replacing(#/(?i)\b(?:head|hop|jump|navigate|go|get)(?: (?:back|on|over|in))* to (?=\w)/#, with: "go to ")
            .replacing(#/(?i)\b(?:go|hop|jump|get|head)(?: back)? (?:on|onto|into|inside) (?!(?:and|then|with|a|to)\b)(?=\w)/#, with: "go to ")
            .replacing(#/(?i)\bvisit (?=\w)/#, with: "go to ")
            .replacing(#/(?i)\b(?:pull|bring|load|open) up (?=\w)/#, with: "open ")
        return asked + said[words...]
    }

    static func isPress(_ step: String) -> Bool {
        QuickPick.scroll(step) != nil || words(step).first.map(presses.contains) == true
            && (QuickPick.eligible(step) || QuickPick.namesAControl(step) || (step.hasPrefix("show ") && QuickPick.viewWords(step) != nil))
    }

    /// Words that mean whatever the pointer is on, which a list of names can't answer.
    var pointsAtSomething: Bool {
        steps.contains { !Set(Self.words(Self.request($0))).isDisjoint(with: ["this", "that", "here", "there", "it", "these", "those", "them"]) }
    }

    /// What the finished request still needs. If the user changed their mind mid-sentence, that is all of it:
    /// everything done early only moved between screens, so doing it again costs nothing.
    func remaining(after done: [String]) -> [String] {
        guard done.count <= steps.count, zip(done, steps).allSatisfy(Self.same) else { return steps }
        return Array(steps.dropFirst(done.count))
    }

    /// The opening steps that are certain: the user has already moved on to the next one. "Click save and close" could be one
    /// button, so a new verb alone isn't enough, unless the step before it opens an app by its full name.
    static func ready(_ heard: String, opensApp: (String) -> Bool = { _ in false }) -> [String] {
        guard !heard.contains(where: \.isNewline) else { return [] }
        if isTakenBack(heard) { return beforeSecondThoughts(heard, opensApp: opensApp) }
        var clauses = clauses(stepText(withoutFillers(heard)), opensApp: opensApp)
        if let last = clauses.last, words(last).count < 2, clauses.count < 2 || !opensApp(clauses[clauses.count - 2]) { clauses.removeLast() }
        return Array(clauses.dropLast().prefix { isPress($0) && !isUnfinished($0) })
    }

    /// "Go to Gmail, go to spam. Actually, change my account" may take back going to spam, and still means Gmail.
    private static func beforeSecondThoughts(_ heard: String, opensApp: (String) -> Bool) -> [String] {
        guard let thought = heard.firstRange(of: #/(?i)\b(?:and |but |so |then )*actually\b/#) else { return [] }
        let before = String(heard[..<thought.lowerBound])
        guard !before.isEmpty, !isTakenBack(before), regrets.subtracting(["actually"]).isDisjoint(with: words(heard)) else { return [] }
        return Array(clauses(stepText(withoutFillers(before)), opensApp: opensApp).dropLast().prefix { isPress($0) && !isUnfinished($0) && (movesBetweenScreens($0) || opensApp($0)) })
    }

    /// The step being said right now, with every step before it certain. Only moving around, which is harmless even if more
    /// words follow. `isWhole` when the name is a real app's, or needs none.
    static func beingSaid(_ heard: String, opensApp: (String) -> Bool) -> (step: String, before: Int, isWhole: Bool)? {
        guard !heard.contains(where: \.isNewline), !isTakenBack(heard) else { return nil }
        let clauses = clauses(stepText(withoutFillers(heard)), opensApp: opensApp)
        guard let last = clauses.last, ready(heard, opensApp: opensApp).count == clauses.count - 1 else { return nil }
        if last.hasPrefix("open "), opensApp(last), QuickPick.launch(last)?.call.name == AppTools.launchName { return (last, clauses.count - 1, true) }
        if QuickPick.scroll(last) != nil || opensApp(last) { return (last, clauses.count - 1, true) }
        guard movesBetweenScreens(last), !last.hasPrefix("open "), isPress(last), !isUnfinished(last), !isConsequential(last) else { return nil }
        return (last, clauses.count - 1, false)
    }

    /// The "how" in "open Settings and tell me how much storage is left" asks something, and takes nothing back.
    static func isTakenBack(_ heard: String) -> Bool { takesBack(heard) && !SpokenSteps(heard).endsInAQuestion }

    /// Something to do and nothing to answer, so the screen shows the result and saying it aloud adds nothing.
    static func onlyActs(_ said: String) -> Bool {
        let steps = SpokenSteps(said).steps.map(words)
        guard !QuickPick.asksSomething(said), steps.contains(where: { $0.first.map { presses.contains($0) || otherVerbs.contains($0) } == true }) else { return false }
        return steps.allSatisfy { $0.first.map(answers.contains) != true && questionWords.isDisjoint(with: $0) }
    }

    private static let answers: Set<String> = [
        "tell", "work", "calculate", "find", "check", "look", "read", "figure", "ask", "summarize", "summarise", "explain", "describe", "see", "say", "is", "are", "does", "did", "do", "can",
    ]
    private static let questionWords: Set<String> = ["what", "what's", "which", "who", "who's", "whose", "how", "when", "where", "why"]

    static func joined(_ steps: [String]) -> String { steps.joined(separator: ", then ") }

    /// "I mean, actually" is only a start.
    static func saysNothingYet(_ goal: String) -> Bool {
        words(withoutFillers(goal)).count { !chatter.contains($0) && !joiners.contains($0) && !regrets.contains($0) } < 2
    }

    /// "Look up laconic and tell me what it means" ends in a question. Perry does the steps, and a model answers from what they show.
    var endsInAQuestion: Bool {
        guard steps.count > 1, let last = steps.last, Self.isQuestion(last), !Self.takesBack(Self.joined(steps.dropLast())) else { return false }
        return Self.regrets.isDisjoint(with: Self.words(last))
    }

    /// All that is left is to answer something, so nothing Perry does next will change the window.
    func onlyAsks(after done: [String]) -> Bool {
        let left = remaining(after: done)
        guard left.count == 1, let first = Self.words(left[0]).first else { return false }
        return Self.isQuestion(left[0]) || ["what", "what's", "which", "who", "who's", "whose", "how", "when", "where", "why", "is", "are", "does", "did", "has"].contains(first)
    }

    /// "Tell me which cities I have on the world clock" names the World Clock tab, so Perry goes there before asking.
    static func pageNamed(in question: String, among tabs: [String]) -> String? {
        let said = words(question)
        let named = tabs.filter { tab in
            let tab = words(tab)
            return tab.joined().count > 3 && said.count >= tab.count && (0...(said.count - tab.count)).contains { said[$0..<($0 + tab.count)] == tab[...] }
        }
        let longest = named.map { words($0).count }.max(), best = named.filter { words($0).count == longest }
        return best.count == 1 ? best[0] : nil
    }

    static func isQuestion(_ step: String) -> Bool {
        words(step).first.map(["tell", "read", "explain", "describe", "summarize", "summarise", "say"].contains) == true
    }

    static func takesBack(_ heard: String) -> Bool {
        let said = words(QuickPick.spokenGoal(withoutFillers(heard)))
        let sought = said.firstIndex(where: seeking.contains) ?? said.endIndex
        return QuickPick.asksSomething(heard) || heard.contains(#/(?i)\bhold on\b/#) || !vetoes.isDisjoint(with: said[..<sought]) || !regrets.isDisjoint(with: said[sought...])
    }

    /// "Find the post where I said why" has only described what to find.
    private static let seeking: Set<String> = ["find", "look", "search", "check", "see", "tell", "figure", "read", "summarize", "summarise"]
    private static let regrets: Set<String> = ["actually", "wait", "no", "don't", "dont", "never", "instead", "cancel", "undo", "sorry", "scratch", "if", "unless", "until"]

    /// Whether a name the user said, or the control it found, could do more than change what is on screen.
    static func isConsequential(_ text: String) -> Bool {
        PreparedText.isSensitive(text) || !consequential.isDisjoint(with: words(text))
    }

    static func movesBetweenScreens(_ step: String) -> Bool {
        step.firstMatch(of: #/^(?:(?:go|switch|jump)(?: back)? to|(?:take|bring) me(?: back)? to|open|show me) /#) != nil
    }

    /// "Start it" presses Start.
    static func request(_ step: String) -> String {
        guard let match = step.wholeMatch(of: #/(start|stop|play|pause|resume|reset) (?:it|that|this)(?: now)?/#) else { return step }
        return "click \(match.1)"
    }

    /// "Start the stopwatch" is two presses when the stopwatch is a page of its own. Pressing whatever Start is on screen
    /// could start a timer instead.
    static func onItsPage(_ step: String) -> (page: String, press: String)? {
        guard let match = step.wholeMatch(of: #/(start|stop|play|pause|resume|reset) (?:the|my) (.+)/#) else { return nil }
        return ("go to \(match.2)", "click \(match.1)")
    }

    /// "The stopwatch is already running", when its page offers Stop and no Start.
    static func isAlready(_ step: String, page: String, showing labels: [String]) -> String? {
        guard let match = step.wholeMatch(of: #/click (start|stop|play|pause|resume)/#) else { return nil }
        let labels = Set(labels.map(PreparedText.key)), verb = String(match.1), runs = !["stop", "pause"].contains(verb)
        let opposite: Set<String> = runs ? ["stop", "pause"] : ["start", "resume", "play"]
        guard !labels.contains(verb), labels.intersection(opposite).count == 1 else { return nil }
        return "The \(page) is already \(runs ? verb == "play" ? "playing" : "running" : "stopped")."
    }

    static func same(_ one: String, _ other: String) -> Bool {
        if one == other { return true }
        // Joining words loses decimal points, and phonetic matching collapses repeated digits and unit letters.
        func quantities(_ step: String) -> [String] {
            let quantity = #/
                (?:[\p{Sc}+\#−-]\s*){0,2}
                \.?\p{N}+(?:\s*[.,:/−-]\s*\p{N}+)*
                (?:\s*[%‰°\p{Sc}+])?
                (?:\p{L}+|\s+(?:mm|cm|km|m|mg|kg|g|ml|l|ms|s|min|h|hz|khz|mhz|ghz|kb|mb|gb|tb|px|pt|ft|oz|lb|mph|c|f)\b)?
            /#
            return step.lowercased().matches(of: quantity).map {
                String($0.output.filter { !$0.isWhitespace }).replacing("−", with: "-")
            }
        }
        if one.contains(where: \.isNumber) || other.contains(where: \.isNumber) {
            guard quantities(one) == quantities(other) else { return false }
        }
        func bare(_ step: String) -> [String] { words(step).filter { !articles.contains($0) } }
        let one = bare(one), other = bare(other)
        if one.joined() == other.joined() { return true }
        guard let sounds = QuickPick.sounds(one.joined(separator: " ")) else { return false }
        return sounds == QuickPick.sounds(other.joined(separator: " "))
    }

    private static func isUnfinished(_ step: String) -> Bool {
        QuickPick.scroll(step) == nil && words(step).last.map(articles.contains) ?? true
    }

    private static func words(_ text: some StringProtocol) -> [String] {
        text.lowercased().split { !$0.isLetter && !$0.isNumber && $0 != "'" }.map(String.init)
    }

    // Both the full request and each queued clause pass through punctuation cleanup.
    private static func stepText(_ raw: String) -> String {
        guard raw.contains(".") || raw.contains("!") else { return QuickPick.spokenGoal(raw) }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let decimal = trimmed.hasPrefix(".") && trimmed.dropFirst().first?.isNumber == true
        let text = QuickPick.spokenGoal(decimal ? "0" + trimmed : trimmed)
        if trimmed.hasSuffix("!"), text.last?.isNumber == true,
           text.contains(#/\b(?:plus|minus|times|multiplied|divided|multiply|divide|add|subtract|take)\b/#) {
            return text + "!"
        }
        return text
    }

    private static func clauses(_ goal: String, opensApp: (String) -> Bool = { _ in false }) -> [String] {
        let tokens = goal.split(whereSeparator: \.isWhitespace).map(String.init)
        let bare = tokens.map { words($0).joined() }
        var clauses: [String] = [], current: [String] = [], index = 0
        var hasName = false
        func close() {
            var clause = stepText(current.joined(separator: " ").trimmingCharacters(in: .init(charactersIn: " ,;:")))
            // "Click Disk, then Energy" leaves out the second verb.
            if let last = clauses.last, isPress(last), let first = words(clause).first, words(clause).count <= 3, !presses.contains(first), !otherVerbs.contains(first) {
                clause = "click " + clause
            }
            // "Go to, go to X" is one step, begun twice.
            if clauses.last == "go to" { clauses.removeLast() }
            if !words(clause).allSatisfy(chatter.contains) { clauses.append(clause) }
            current = []
            hasName = false
        }
        while index < tokens.count {
            if !current.isEmpty {
                var next = index
                while next < tokens.count, joiners.contains(bare[next]) { next += 1 }
                let paused = current.last.map { ",.;:".contains($0.last ?? " ") } ?? false
                let saidThen = bare[index..<next].contains("then")
                let isVerb = next < tokens.count && (presses.contains(bare[next]) || otherVerbs.contains(bare[next]))
                // The fast decoder writes no commas, so a phrase that can only begin a step ends the one before.
                let isStrong = next + 1 < tokens.count && hasName && (["go to", "switch to"].contains("\(bare[next]) \(bare[next + 1])")
                    || (["click", "tap"].contains(bare[next]) && !["right", "left", "double", "control", "middle"].contains(bare[index - 1])))
                let followsApp = isVerb && next == index && !paused && opensApp(QuickPick.spokenGoal(current.joined(separator: " ")))
                if next < tokens.count, (saidThen || (isVerb && (paused || next > index)) || isStrong || followsApp) {
                    close()
                    index = next
                }
            }
            hasName = hasName || (!articles.contains(bare[index]) && !presses.contains(bare[index]))
            current.append(tokens[index])
            index += 1
        }
        // "Go to spam and" is still going to spam.
        while current.count > 1, let last = current.last, joiners.contains(words(last).joined()) { current.removeLast() }
        close()
        return clauses
    }
}

/// Decides, partial by partial, what to do while the user is still talking. Each step runs at most once and in order.
struct EarlySteps {
    struct Done: Equatable, Sendable {
        let step: String
        let receipt: String
    }

    enum Outcome: Equatable, Sendable {
        case done(String)
        /// Nothing was pressed: no app or control has that name, or pressing it early isn't allowed.
        case notFound
        /// Something was pressed, and nothing proves it worked.
        case unsure
    }

    /// Two recognizers listen at once. Either may be the first to have a step right.
    enum Source: CaseIterable { case decoder, recognizer }

    private(set) var done: [Done] = []
    private(set) var latest = "" { didSet { if latest != oldValue { changes += 1 } } }
    private(set) var changes = 0
    private let opensApp: (String) -> Bool
    private var heard: [Source: String] = [:]
    private var notFound: Set<String> = []
    /// Looked for before the user had finished naming it.
    private var notFoundYet: Set<String> = []
    private(set) var isClosed = false

    init(opensApp: @escaping (String) -> Bool = { _ in false }) { self.opensApp = opensApp }

    mutating func hear(_ text: String, from source: Source) {
        heard[source] = text
        latest = text
    }

    var next: String? { OnePartial.reading { next(opensApp: opensApp) } }

    private func next(opensApp: (String) -> Bool) -> String? {
        guard !isClosed, heard.values.allSatisfy({ !SpokenSteps.isTakenBack($0) || SpokenSteps.ready($0, opensApp: opensApp).count > done.count }) else { return nil }
        for source in Source.allCases {
            let ready = SpokenSteps.ready(heard[source] ?? "", opensApp: opensApp)
            if ready.count > done.count, zip(done, ready).allSatisfy({ SpokenSteps.same($0.step, $1) }), !notFound.contains(ready[done.count]) {
                return ready[done.count]
            }
        }
        return nil
    }

    var hasCandidate: Bool { OnePartial.reading { findsCandidate } }

    private var findsCandidate: Bool {
        // Corrections can resolve app names while checking for a trailing question.
        if heard.values.contains(where: SpokenSteps.takesBack) { return next != nil || beingSaid != nil }
        var lookedUpApp = false
        let step = next { goal in
            lookedUpApp = true
            return opensApp(goal)
        }
        // An app lookup can change between reads. Keep the second check in that case.
        return step != nil || (lookedUpApp ? beingSaid : pending) != nil
    }

    /// Nobody has to finish the sentence to see the app open.
    var beingSaid: (step: String, isWhole: Bool)? { OnePartial.reading { next == nil ? pending : nil } }

    private var pending: (step: String, isWhole: Bool)? {
        guard !isClosed, heard.values.allSatisfy({ !SpokenSteps.isTakenBack($0) }) else { return nil }
        for source in Source.allCases {
            if let said = SpokenSteps.beingSaid(heard[source] ?? "", opensApp: opensApp), said.before == done.count,
               !notFound.contains(said.step), !notFoundYet.contains(said.step) { return (said.step, said.isWhole) }
        }
        return nil
    }

    mutating func finish(_ step: String, _ outcome: Outcome) {
        switch outcome {
        case .done(let receipt): done.append(Done(step: step, receipt: receipt))
        case .notFound: if next == step { notFound.insert(step) } else { notFoundYet.insert(step) }
        case .unsure: isClosed = true
        }
    }
}
