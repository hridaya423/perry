import Foundation
import PerryBrain

/// What the user asked for and what Perry has done about it so far, kept for as long as the run lasts.
struct Errand: Sendable {
    var request = ""
    var seesPictures = false
    var places = Places.pixels
    var aim: Aim?
    var done: [String] = []
    var documentWrite: (call: ToolCall, text: String)?
    var typed: [String] = []
    var fileLookup: FileFinder.Lookup?
    var copyVersion: Int?

    func checkPaste(_ current: Int) throws {
        if let copyVersion, copyVersion != current { throw Copied.Lost.replaced }
    }

    /// What was asked about already. Only the model can tell a reworded part from a missed one, so each is asked about once.
    var asked: Set<String> = []
    var answersHeld = 0
    private(set) var actedAt: ContinuousClock.Instant?
    /// False between an act and its receipt, which can come much later.
    private var isReported = true
    /// Where the last click landed when nothing came of it, until something else is done.
    private var deadSpot: DeadSpot?
    private struct DeadSpot: Equatable { let spot: CGPoint, clicks: Int, at: ContinuousClock.Instant }
    private static let maxAnswersHeld = 3

    /// Why a sentence from the model can't end the task yet, in words the model can act on.
    mutating func objection(to say: String, afterActing: Bool, isUnsaved: Bool = false, readBack: String? = nil) -> String? {
        guard !request.isEmpty else { return nil }
        // Saying it again without steps always gets through, so this one is asked every time, within reason.
        if afterActing, answersHeld < Self.maxAnswersHeld, Self.wantsAnswer(request), !Self.isSum(request, say) {
            answersHeld += 1
            return "The task is still open: the user asked a question, and you wrote say before seeing the window below. Read it, then answer them in one sentence, without a tool."
        }
        let reason: String? = if isUnsaved {
            "the cursor is still in the box of a pop-up, and most apps save what is in it only once it closes. If it has to be saved, key Return does that."
        } else if Self.isPromise(say), !afterActing || !reportsWrite(say, readBack: readBack) {
            "say told the user what you will do, and the task ends when it is said."
        } else if Self.claimsUntyped(say, done: done + typed.map { "Typed “\($0)”." }) {
            "say told the user something was typed, and nothing has been."
        } else if let mismatch {
            mismatch
        } else if let twice = typedTwice {
            "“\(twice.prefix(60))” was typed twice. If the first copy is still there and the user didn't ask for two, take it out."
        } else if let shortfall {
            shortfall
        } else if let part = Self.missing(from: request, done: done + (typed.isEmpty ? [] : Self.length(asked: request).map { ["\($0)"] } ?? []), say: ([say] + typed).joined(separator: " ")) {
            "the user also asked: “\(part)”."
        } else {
            nil
        }
        guard let reason, asked.insert(reason).inserted else { return nil }
        return "The task is still open: \(reason) Do what is left now. If nothing is, tell the user how the whole request turned out in one or two sentences, without a tool and without a word about this check."
    }

    /// The model put the cursor somewhere itself, with its last step.
    var hasJustClicked: Bool { done.last?.contains("licked at ") == true }

    /// The last step may have put a cursor somewhere, even in an app that never says where its cursor is.
    var hasPlacedCursor: Bool { done.last.map { $0.contains("licked ") || $0.hasPrefix("Chose ") || $0.hasPrefix("Pressed ") } == true }

    /// Set while the last picture the model was given is of the whole screen.
    var wholeScreen: WholeScreen?

    /// Where a menu that Perry opened with a right click is. It floats above the window and is no part of it.
    var menuAt: CGPoint?

    /// The window whose drawn page took the last words, with no box around them.
    var canvas: Int64?

    mutating func acted(at now: ContinuousClock.Instant = .now) { (actedAt, isReported, deadSpot, menuAt, closeLooks, pastedRows, writesIn) = (now, false, nil, nil, [:], nil, nil) }

    /// The window the next words are meant for: the one the user spoke in, the model was last shown, or Perry last typed in.
    /// Nil after anything else Perry does, because that may well bring up another one.
    var writesIn: ScreenTargetHint?

    /// Another window came to the front while Perry was doing nothing.
    func hasStrayed(to front: ScreenTargetHint, isOpen: (Int64) -> Bool) -> Bool {
        guard let writesIn, let meant = writesIn.windowID, let now = front.windowID else { return false }
        if writesIn.processID != front.processID { return true }
        guard meant != now else { return false }
        // An app may put a new window in the place of the old one. The system numbers them in the order they come.
        return now < meant || isOpen(meant)
    }

    /// Rows of the table that has just gone into a sheet. All of it is still selected, so the next words would take its place.
    var pastedRows: Int?

    /// How often each part of the window was looked at closely since the last act.
    private var closeLooks: [String: Int] = [:]

    mutating func lookedClosely(at rect: CGRect) -> Int {
        let part = [rect.minX, rect.minY, rect.width, rect.height].map { "\(Int(($0 / 40).rounded()))" }.joined(separator: " ")
        closeLooks[part, default: 0] += 1
        return closeLooks[part, default: 0]
    }

    /// The newest window there was before Perry made a document. The system numbers them in the order they come.
    var newestWindow: Int64?
    private(set) var hasMadeDocument = false
    private var own: Set<Int64> = []
    /// Nothing has been written since a new document was asked for.
    private(set) var awaitsNew = false

    mutating func wrote(_ text: String, onCanvas window: Int64?) {
        typed.append(text)
        (canvas, awaitsNew) = (window, false)
    }

    /// What a box that was empty made of the words Perry typed there, as when sin(x) becomes a formula.
    private var made: [String] = []

    mutating func filled(_ text: String) { made.append(text) }

    /// Whether this window is a document that Perry made for this task, so nothing in it is the user's.
    func isOwn(_ window: Int64?) -> Bool {
        guard let window, !own.contains(window) else { return window != nil }
        guard hasMadeDocument, let newestWindow else { return false }
        return window > newestWindow
    }

    /// It stays one, whatever else is opened after.
    mutating func keep(own window: Int64) { own.insert(window) }

    private static var making: Regex<Substring> { #/(?i)^(?:Chose [^>]+ > New(?! .*(?:window|tab|viewer))\b.*|Pressed cmd\+n\..*|(?:Clicked|Pressed) (?:New Document|Create(?: Document)?)\..*)/#.dotMatchesNewlines() }

    mutating func did(_ receipt: String, at now: ContinuousClock.Instant = .now) {
        done.append(receipt)
        if receipt.wholeMatch(of: Self.making) != nil { (hasMadeDocument, awaitsNew) = (true, true) } else if receipt.hasPrefix("Opened ") || receipt.contains("ouble-clicked") { (hasMadeDocument, awaitsNew) = (false, false) }
        let deadSpot = deadSpot, menuAt = menuAt, pastedRows = pastedRows, writesIn = writesIn
        acted(at: isReported ? now : actedAt ?? now)
        isReported = true
        if receipt.contains("Its menu opened") { self.menuAt = menuAt }
        if receipt.contains(SheetTable.selected) { self.pastedRows = pastedRows }
        if receipt.hasPrefix("Typed ") || receipt.hasPrefix("Opened ") { self.writesIn = writesIn }
        // The receipt for a click comes after what the click did is known.
        if receipt.contains("licked ") { self.deadSpot = deadSpot }
    }

    /// How the window looked after each act, for telling when a task goes back and forth.
    private var looks: [Int: Int] = [:]
    private var lastLook: Int?
    /// The same looks, and the same without their numbers. "Game 5" is no further than "Game 2" was.
    private var seen: Set<String> = [], outlines: Set<String> = []
    private var isNew = false, isFamiliar = false
    /// How much of `done` had been done when the last result was judged.
    private var judged = 0

    /// Set once the window has come back a second time to a state it had left. Copying from one window into another also comes
    /// back to the same one, with something new typed in between.
    mutating func isGoingRound(_ look: String) -> Bool {
        isNew = seen.insert(look).inserted
        lookedIn(look)
        let written = Set(typed).subtracting(vain).count
        isFamiliar = !outlines.insert(look.filter { !$0.isNumber } + "\n\(written)").inserted || !vainNow.isEmpty
        if !vainNow.isEmpty { isNew = false }
        var hasher = Hasher()
        hasher.combine(look)
        hasher.combine(written)
        let look = hasher.finalize()
        guard look != lastLook else { return false }
        lastLook = look
        looks[look, default: 0] += 1
        return looks[look, default: 0] > 2
    }

    /// Words the model made up to search for, by the window each led to without the words themselves. The same window for one word after
    /// another says that nothing matched.
    private var searched: [String: [String]] = [:], searches = 0
    private var vain: Set<String> = []
    /// Set when the last look was at one more search that found nothing.
    private(set) var vainNow: [String] = []
    /// After so many words of its own a model only thinks up more of them. Asked about a list, it may still have some to go.
    var hasSearchedEnough: Bool { vainNow.count > 5 && !request.contains(#/(?i)\b(?:each|every|all|any of|which)\b/#) }

    private mutating func lookedIn(_ look: String) {
        vainNow = []
        let new = done.dropFirst(searches)
        searches = done.count
        guard let words = new.compactMap({ $0.firstMatch(of: #/(?:Typed|Searched for) “([^”]*)”/#) }).last.map({ String($0.1) }) else { return }
        guard !words.isEmpty, words.count < 60, look.localizedCaseInsensitiveContains(words), !request.localizedCaseInsensitiveContains(words) else { return }
        let bare = words.split(whereSeparator: \.isWhitespace).reduce(look) { $0.replacingOccurrences(of: $1, with: "", options: .caseInsensitive) }.replacing(#/\s|\+|%20/#, with: "")
        guard searched[bare]?.contains(words) != true else { return }
        searched[bare, default: []].append(words)
        guard let all = searched[bare], all.count > 2 else { return }
        (vainNow, vain) = (all, vain.union(all))
    }

    /// What macOS asks the user, which is worth telling the model once. The window may stay there for days.
    private var questions: Set<String> = []
    mutating func isNewQuestion(_ question: String) -> Bool { questions.insert(question).inserted }

    private let began = ContinuousClock.now
    private var toldAt = 0

    /// Seconds since the task began, once at 90 and then once a minute. A model has no clock of its own.
    mutating func overlong() -> Int? {
        let seconds = Int(began.duration(to: .now) / .seconds(1))
        guard seconds >= (toldAt == 0 ? 90 : toldAt + 60) else { return nil }
        toldAt = seconds
        return seconds
    }

    enum Progress: Equatable { case fine, stuck, repeating }
    private var results: [String: Int] = [:]
    /// How often the model was warned since the window last showed something new, and what it did just before each warning after the first.
    private var warnings = 0, lastSteps: [String] = [], barred: [String] = []

    /// True from the second warning on. From then on the same steps stay unsent until the window shows something new.
    mutating func warned() -> Bool {
        warnings += 1
        guard warnings > 1 else { return false }
        barred += lastSteps
        return true
    }

    func bars(_ steps: [OnePlan.Step]) -> Bool {
        !barred.isEmpty && !steps.isEmpty && steps.allSatisfy { step in Self.receipt(of: step).map { receipt in barred.contains { Self.isSame($0, receipt) } } == true }
    }

    private static func receipt(of step: OnePlan.Step) -> String? {
        switch step {
        case .press(let name): "Clicked \(name)."
        case .key(let keys): "Pressed \(keys)."
        case .menu(let path): "Chose \(path)."
        case .spot(let spot): [.click, .doubleclick, .tripleclick].contains(spot.action) ? (spot.seen?.point ?? spot.point).map { "Clicked at \(Int($0.x)), \(Int($0.y))." } : nil
        case .open, .type, .wait, .hold, .sum, .find, .file, .keepText, .pasteText: nil
        }
    }

    /// Steps such as "press Done" whose name wasn't used yet, with those that share a word with the request first.
    func untried(among steps: [String]) -> [String] {
        let done = done.joined(separator: " "), asked = Self.content(request)
        var known = Set<String>()
        let left = steps.filter { step in step.split(separator: " ", maxSplits: 1).dropFirst().first.map { !done.contains($0) } == true && known.insert(step).inserted }
        func isAsked(_ name: String) -> Bool { Self.content(name).contains { word in asked.contains { Self.alike($0, word) } } }
        return Array((left.filter(isAsked) + left.filter { !isAsked($0) }).prefix(10))
    }

    /// The same search, sentence, or steps with the same outcome, for a third time, or steps that only lead back to a window already seen.
    mutating func progress(_ told: String, isError: Bool, isUnchanged: Bool) -> Progress {
        let searches = told.matches(of: #/Searched for “[^”]*”/#).map { String($0.output) }
        // A short value may belong in many places. A whole sentence going in again and again isn't landing.
        let sentences = request.contains(#/(?i)\b(?:times|copies|each|every)\b/#) ? [] : told.matches(of: #/Typed “[^”]{25,}”/#).map { String($0.output) }
        let keys = searches + sentences + typedWhere + (isError ? [told] : [])
        for key in Set(keys) { results[key, default: 0] += 1 }
        let isRepeated = isRepeating
        lastSteps = Array(done[min(judged, done.count)...])
        let isBack = keys.contains { results[$0, default: 0] > 2 }
        // Something in the window can move all the time without the task getting any further.
        if isNew, !isFamiliar, !isBack { (warnings, barred) = (0, []) }
        (judged, isNew, isFamiliar) = (done.count, false, false)
        guard isUnchanged || isRepeated || isBack else { return .fine }
        return isUnchanged ? .fine : isRepeated ? .repeating : .stuck
    }

    /// Words that just went in, together with what was clicked for them. An amount may well go into the same box for one thing after another.
    private var typedWhere: [String] {
        guard request.firstMatch(of: #/(?i)\b(?:times|copies|each|every)\b/#) == nil else { return [] }
        return done.indices.dropFirst(min(judged, done.count)).compactMap { index in
            guard let words = done[index].firstMatch(of: #/Typed “([^”]+)”/#)?.1, words.count(where: \.isLetter) > 2,
                  let place = done[..<index].last(where: { $0.contains("licked ") }) else { return nil }
            return "\(Self.spot(place).map { "\(Int($0.x) / 16), \(Int($0.y) / 16)" } ?? place) \(words)"
        }
    }

    /// Everything just done was done twice before, and the window looks as it has looked before. A button that counts up by one is getting
    /// somewhere, and so is paging through something.
    private var isRepeating: Bool {
        // "Type 'the pH of each sample'" asks for nothing to be done again.
        let asked = typed.reduce(request) { $0.replacingOccurrences(of: $1, with: "", options: .caseInsensitive) }
        guard isFamiliar, judged < done.count else { return false }
        let now = done[judged...]
        // "Water every plant" may take the same step several times over, though not one that does nothing.
        let isForMany = asked.firstMatch(of: #/(?i)\b(?:times|copies|each|every|until|keep)\b/#) != nil && !now.allSatisfy { $0.contains(SpotRunner.unchanged) }
        let required = isForMany ? 6 : 2
        guard judged >= required else { return false }
        var current = now.map { Receipt(step: $0) }
        guard !isNew || current.indices.contains(where: { current[$0].point != nil }) else { return false }

        var history = done[..<judged].map { Receipt(step: $0) }
        return current.indices.allSatisfy { index in
            var matches = 0
            for prior in history.indices where history[prior].matches(&current[index]) {
                matches += 1
                if matches == required { return true }
            }
            return false
        }
    }

    private struct Receipt {
        let step: String
        lazy var point = Errand.spot(step)
        lazy var bare = step.prefixMatch(of: #/.*?(?=\ \((?:No\ name|It\ is\ now)|\ Perry\ can't|$)/#.dotMatchesNewlines())?.output ?? Substring(step)

        mutating func matches(_ other: inout Receipt) -> Bool {
            if let one = point, let two = other.point { return hypot(one.x - two.x, one.y - two.y) <= 8 }
            return bare == other.bare
        }
    }

    private static func isSame(_ one: String, _ other: String) -> Bool {
        var first = Receipt(step: one), second = Receipt(step: other)
        return first.matches(&second)
    }

    private static func spot(_ step: String) -> CGPoint? {
        step.firstMatch(of: #/(?:licked at|Dragged from) (\d+), (\d+)/#).flatMap { match in Double(match.1).flatMap { x in Double(match.2).map { CGPoint(x: x, y: $0) } } }
    }

    /// The same for a window that is only a picture.
    private var pictures: [(pixels: WindowEyes.Pixels, times: Int)] = []

    /// Set once a window has looked the same after three acts or more.
    mutating func isGoingRound(_ pixels: WindowEyes.Pixels, width: Double, height: Double) -> Bool {
        if let index = pictures.firstIndex(where: { !WindowEyes.Watch.isChange(from: $0.pixels, to: pixels, width: width, height: height) }) {
            pictures[index].times += 1
            (isNew, isFamiliar) = (false, true)
            return pictures[index].times > 2
        }
        (isNew, isFamiliar) = (true, false)
        pictures.append((pixels, 1))
        if pictures.count > 12 { pictures.removeFirst() }
        return false
    }

    /// For a window that has names too. Nothing in them says what is drawn in it.
    mutating func isNewPicture(_ pixels: WindowEyes.Pixels, width: Double, height: Double) -> Bool {
        let before = (isNew, isFamiliar)
        _ = isGoingRound(pixels, width: width, height: height)
        guard !isNew else { return true }
        (isNew, isFamiliar) = before
        return false
    }

    private var landing: CGPoint?

    /// Whether the last thing that was clicked by what it looks like was at this place too.
    mutating func landsAgain(at place: CGPoint) -> Bool {
        defer { landing = place }
        return landing.map { hypot($0.x - place.x, $0.y - place.y) <= 10 } ?? false
    }

    mutating func missed(_ spot: CGPoint, clicks: Int, at now: ContinuousClock.Instant = .now) { deadSpot = DeadSpot(spot: spot, clicks: clicks, at: now) }

    /// A slow app may still wake up, so the same click is welcome again a few seconds later.
    func isDead(_ spot: CGPoint, clicks: Int, at now: ContinuousClock.Instant = .now) -> Bool {
        guard let deadSpot, deadSpot.clicks == clicks, now - deadSpot.at < .seconds(4) else { return false }
        return hypot(deadSpot.spot.x - spot.x, deadSpot.spot.y - spot.y) <= 8
    }

    /// A long text the user gave a length for, and what is still to be written of it.
    var shortfall: String? {
        guard let asked = Self.length(asked: request), case let count = typed.reduce(0, { $0 + CursorText.words($1) }), count > 0, count < asked * 17 / 20 else { return nil }
        return "the user asked for \(asked) words, and only \(count) are written. Go on from where they end, with one more write step of about \(asked - count) words."
    }

    /// A code or a name can go into a shop, a form and a note. A sentence or a list that went in twice usually has one copy too many.
    private static let sentence = 25

    /// A second go in the right place leaves the first one behind in the wrong place, unless something took it out.
    private var typedTwice: String? {
        guard !done.contains(where: { $0.firstMatch(of: #/(?i)\b(?:cmd\+z|undo|delete|cut|clear)\b/#) != nil }) else { return nil }
        return typed.enumerated().first { ($0.element.count >= Self.sentence || $0.element.contains(where: \.isNewline)) && typed[..<$0.offset].contains($0.element) }?.element
    }

    private static let colours: Set<String> = ["red", "orange", "yellow", "green", "cyan", "blue", "magenta", "purple", "pink", "brown", "white", "grey", "black"]

    /// What was picked is another colour than the one asked for, or what was switched is now the other way round.
    private var mismatch: String? {
        let asked = typed.reduce(request.lowercased()) { $0.replacingOccurrences(of: $1.lowercased(), with: "") }.replacing("gray", with: "grey")
        func words(_ text: String) -> [String] { text.lowercased().replacing("gray", with: "grey").split { !$0.isLetter }.map(String.init) }
        let pressed = done.flatMap { $0.matches(of: #/(?:Clicked|Chose) ([^.]{1,60})\.(?: \(It is now (on|off)\.\))?/#).map { (name: String($0.1), state: $0.2.map(String.init)) } }
        let wanted = Self.colours.intersection(words(asked)), picked = pressed.map { words($0.name) }.filter { $0.count <= 3 }.flatMap { $0.filter(Self.colours.contains) }
        if !wanted.isEmpty, let last = picked.last, wanted.isDisjoint(with: picked) { return "the user asked for \(wanted.sorted().joined(separator: " and ")), and what was picked is \(last)." }
        guard let last = pressed.last(where: { $0.state != nil }), let part = Self.parts(of: asked).first(where: { !Self.content($0).isDisjoint(with: Self.content(last.name)) }) else { return nil }
        let wantsOff = part.firstMatch(of: #/\b(?:(?:turn|switch)\b.*\boff|disable|untick|uncheck|deselect)\b/#) != nil
        let wantsOn = !wantsOff && part.firstMatch(of: #/\b(?:(?:turn|switch)\b.*\bon|enable|tick|check)\b/#) != nil
        guard wantsOn && last.state == "off" || wantsOff && last.state == "on" else { return nil }
        return "the user asked for “\(last.name)” to be \(wantsOn ? "on" : "off"), and it was so before you pressed it. It is \(last.state ?? "") now. Press it once more."
    }

    // MARK: Parts

    private static let groupedDigits = #/(\d),(?=\d{3}\b)/#
    private static let separator = #/[,;:.?!](?=\s|$)|\n|\b(?:and|then|also|but)\b/#.ignoresCase()
    private static let remark = #/(?i)^(?:so |well |look |please )?(?:(?:don't|do not|without|no need to) (?!forget)|my \w+(?: \w+)? (?:is|are|was|keeps?|hurts?|can't|won't|isn't|aren't)|(?:i'm|i am|it's|it is|there's|because|cos|since|as) )/#
    private static let answerRequest = #/(?i)\b(?:tell me|let me know|read me|read out|work out|calculate|figure out|add up)\b/#
    private static let question = #/(?i)^(?:what|what's|which|who|who's|whose|how (?:much|many|long|big|old|far)|when|why|is|are|does|did|has|have i|have you)\b/#

    /// "Open a page, write Shopping, and make it bold" has three parts.
    static func parts(of request: String) -> [String] {
        parsedParts(of: request).map(\.text)
    }

    private static func parsedParts(of request: String) -> [(text: String, words: Set<String>)] {
        request.replacing(groupedDigits) { String($0.1) }
            .split(separator: separator)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .compactMap { part in
                let words = content(part)
                return words.isEmpty || isRemark(part) ? nil : (part, words)
            }
    }

    /// "My eyes are struggling" says why, and "don't run it" says what to leave alone. Neither is a job.
    private static func isRemark(_ part: String) -> Bool {
        part.replacing("’", with: "'").firstMatch(of: remark) != nil
    }

    /// The first part nothing done so far, nor the sentence about it, mentions. A key like cmd+b
    /// doesn't say what it is for, so each one pressed may stand for a part nobody mentioned.
    static func missing(from request: String, done: [String], say: String?) -> String? {
        let parts = parsedParts(of: request), told = content((done + [say].compactMap(\.self)).joined(separator: " "))
        let needsAnswer = wantsAnswer(request)
        if !needsAnswer, let part = parts.first(where: { !figures($0.words).isSubset(of: told) }) { return part.text }
        guard parts.count > 1 else { return nil }
        // The answer itself shows that Perry got to where it was, whatever that place is called on screen.
        let isAnswered = say != nil && needsAnswer
        let left = parts.filter { part in
            if let site = QuickPick.site(in: part.text), done.contains(where: { $0.contains(site.address) }) { return false }
            if isAnswered && part.text.firstMatch(of: onTheWay) != nil { return false }
            return part.words.isDisjoint(with: told) && !part.words.contains { word in told.contains { alike($0, word) } }
        }
        return left.count > done.count(where: isUnnamed) ? left.first?.text : nil
    }

    private static let onTheWay = #/(?i)^(?:please )?(?:go (?:back )?to|open|visit|head (?:over )?to|navigate to|pull up|bring up|find|look (?:up|at|for)|search(?: up| for)?|check)\b/#

    private static func isUnnamed(_ step: String) -> Bool {
        step.hasPrefix("Pressed ") && step.firstMatch(of: #/(?i)^Pressed (?:return|enter|tab|esc|escape|cmd\+[as])\b/#) == nil
    }

    /// Numbers the user gave have to turn up somewhere. Small ones are left out, because "two more slides" can be done as "three in total".
    private static func figures(_ words: Set<String>) -> Set<String> { words.filter { (Int($0) ?? 0) >= 10 } }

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

    private func reportsWrite(_ say: String, readBack: String?) -> Bool {
        guard let text = readBack, typed.count == 1, done.count == 1,
              typed[0].utf8.elementsEqual(text.utf8), done[0].utf8.elementsEqual(say.utf8),
              say.utf8.elementsEqual("Typed “\(text)”.".utf8),
              request.utf8.elementsEqual("Write “\(text)”".utf8) || request.utf8.elementsEqual("Type “\(text)”".utf8),
              !text.contains(where: { $0.isNewline || "“”\"".contains($0) }) else { return false }
        return !PreparedText.isSensitive(text) && !PreparedText.isSecret(text)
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
        return request.firstMatch(of: answerRequest) != nil || parts(of: request).contains {
            $0.firstMatch(of: question) != nil
        }
    }

    /// "Get the number off NIST". A model that knows the number says it at once, and says that it is from there.
    static func saysWhereToLook(_ request: String) -> Bool {
        request.firstMatch(of: #/(?i)\b(?:web ?sites?|sites?|web ?page|app|wikipedia|online|dot (?:com|org|net|gov|edu|io|co|uk))\b|\w\.(?:com|org|net|gov|edu|io|co|uk)\b|\blook (?:it|this|that|them) up\b|\b(?:look|find|check|get|grab|read|see|search|pull)\b.{0,90}?\b(?:on|off|from|via|using)\s+\w/#) != nil
    }

    /// "What's 18 percent of 240?" is answered by a number Perry finds on screen before it says it.
    private static func isSum(_ request: String, _ say: String) -> Bool {
        SpokenNumbers.key(request).contains(where: \.isNumber) && say.contains(where: \.isNumber)
    }

    /// The steps are often thought up while the user is still talking, from words that have no capitals yet: "wild goose" for a folder
    /// they call Wild Goose.
    static func asSaid(_ text: String, in request: String) -> String {
        guard text == text.lowercased(), text.contains(where: \.isLetter), request.firstMatch(of: #/(?i)\b(?:lower ?case|small letters|no capitals|without capitals)\b/#) == nil,
              let range = request.range(of: text, options: [.caseInsensitive, .diacriticInsensitive]), range.lowerBound > request.startIndex, !request[..<range.lowerBound].last!.isLetter,
              request[range.upperBound...].first?.isLetter != true else { return text }
        return String(request[range])
    }

    // MARK: Text that is already there

    /// Whether the user asked for words that are already there to go.
    static func asksToChangeText(_ request: String) -> Bool {
        request.firstMatch(of: #/(?i)\b(?:replac\w*|chang\w*|re-?writ\w*|re-?word\w*|re-?phras\w*|over-?writ\w*|clear\w*|delet\w*|eras\w*|remov\w*|wip\w*|edit\w*|fix\w*|correct\w*|translat\w*|instead|swap\w*|cut|empty|get rid|start (?:over|again)|shorten\w*|updat\w*|renam\w*|scrap|undo|turn .+ into)\b/#) != nil
    }

    /// Editors add bullets, capitals and curly quotes to what is typed.
    private static func bare(_ text: String) -> String { text.filter { $0.isLetter || $0.isNumber }.lowercased() }

    /// What Perry says instead of typing over the user's own words. Nil when it may go ahead.
    func objection(toLosing text: String?) -> String? {
        guard let text = text?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty, !Self.asksToChangeText(request) else { return nil }
        let existing = Self.bare(text)
        guard !([typed.joined()] + made).contains(where: { Self.bare($0).contains(existing) }) else { return nil }
        return "that would erase words the user already has there (“\(text.prefix(60))\(text.count > 60 ? "…" : "")”), and they didn't ask for that. Make a new document or note, or put the cursor after them with key cmd+down. If the user does want them changed, repeat the step with replaces set to true."
    }

    /// Where a key that deletes takes out letters only.
    static let texts: Set<String> = ["AXTextField", "AXComboBox", "AXTextArea"]

    /// A file, a message or a drawing goes without Perry ever knowing what it was. In a field the key only takes out letters.
    func objection(toRemovingIn role: String?) -> String? {
        guard !request.isEmpty, !Self.asksToChangeText(request), !Self.texts.contains(role ?? "") else { return nil }
        return "that would delete whatever is selected, and the user didn't ask for anything to be removed. To take back your own last step, use key cmd+z. If what they asked is done, tell them. If it does need this, repeat the step with replaces set to true."
    }
}
