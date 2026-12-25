import Foundation

/// Plans that need no model: sums on a calculator, a search in the window's one search box, a web address.
extension OnePlan {
    static func mayBeKnown(_ goal: String) -> Bool { SpokenSum(goal) != nil || search(in: goal) != nil || address(in: goal) != nil }

    static func known(_ goal: String, in controls: [VerifiedControl]) -> OnePlan? {
        if isCalculator(controls) { return SpokenSum(goal)?.plan }
        let boxes = controls.filter(VerifiedPlan.runsWhenFilled)
        guard boxes.count == 1, let text = VerifiedPlan.isAddressBar(boxes[0]) ? address(in: goal) ?? search(in: goal, addressBar: true) : search(in: goal) else { return nil }
        return OnePlan(steps: [.press(boxes[0].label), .type(text)], say: nil)
    }

    private static func said(_ goal: String) -> String {
        goal.trimmingCharacters(in: .whitespacesAndNewlines.union(.init(charactersIn: ".!?")))
    }

    /// The words after "search for", if they are plainly one thing to look for.
    static func search(in goal: String, addressBar: Bool = false) -> String? {
        // A browser may navigate even for a single word. Keep its original direct commands.
        let request = addressBar ? said(goal) : said(goal).replacing(#/(?i)^(?:(?:hey )?perry,? )?(?:(?:can|could|would|will) you )?/#, with: "")
        guard let match = request.wholeMatch(of: #/(?i)(?:please )?(?:search(?: for)?|look up) (?:the word )?(.{2,60}?)(?: please| for me)?/#) else { return nil }
        let text = String(match.1), words = text.lowercased().split { !$0.isLetter && !$0.isNumber && $0 != "'" }.map(String.init)
        return words.isEmpty || !unclear.isDisjoint(with: words) || text.contains(where: { ",;:\"“”".contains($0) }) ? nil : text
    }

    static let unclear: Set<String> = [
        "for", "in", "on", "at", "from", "and", "then", "or", "with", "using", "under", "it", "this", "that", "these", "those", "them", "him", "her",
        "my", "me", "every", "all", "any", "some", "something", "someone", "how", "what", "where", "who", "when", "why",
    ]

    static func address(in goal: String) -> String? {
        said(goal).wholeMatch(of: #/(?i)(?:please )?(?:go to|open|visit|take me to|navigate to) ((?:[a-z0-9\-]+\.)+[a-z]{2,}(?:/[\w\-./]*)?)(?: please)?/#).map { String($0.1).lowercased() }
    }
}

/// "Add 12 and 30, then divide it by 6", as the keys to press.
struct SpokenSum: Equatable {
    enum Operation: String { case add = "Add", subtract = "Subtract", multiply = "Multiply", divide = "Divide" }
    struct Term: Equatable { let operation: Operation, number: String }
    /// Without a first number it goes on from what the calculator shows.
    struct Part: Equatable { let first: String?, terms: [Term] }

    let parts: [Part]
    private let words: String

    private static func validated(_ goal: String) -> String? {
        if goal.allSatisfy({ $0.isLetter || $0 == " " }) { return goal }
        // SpokenSteps trims punctuation and SpokenNumbers drops symbols, including minus signs.
        let input = goal.trimmingCharacters(in: .whitespacesAndNewlines).replacing(#/\?$/#, with: "")
        let tokens = input.split(whereSeparator: \.isWhitespace)
        guard tokens.allSatisfy({ token in
            token.wholeMatch(of: #/(?i)(?:[a-z'’]+|(?:twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)-(?:one|two|three|four|five|six|seven|eight|nine))[,.]?/#) != nil ||
            token.wholeMatch(of: #/(?:(?:[0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\.[0-9]+)?|\.[0-9]+)[,.]?/#) != nil
        }) else { return nil }
        return input.replacing(#/(^|\s)\.(?=[0-9])/#) { String($0.1) + "0." }
    }

    init?(_ goal: String) {
        guard let goal = Self.validated(goal) else { return nil }
        var parts: [Part] = []
        for step in SpokenSteps(goal).steps {
            guard let part = Self.part(SpokenNumbers.key(step)), parts.isEmpty || part.first == nil else { return nil }
            parts.append(part)
        }
        guard !parts.isEmpty else { return nil }
        self.parts = parts
        words = SpokenNumbers.key(goal).replacing(Self.opening, with: "")
    }

    var plan: OnePlan? {
        var keys: [String] = []
        for part in parts {
            if let first = part.first { keys += ["All Clear"] + Self.digits(first) }
            for term in part.terms { keys += [term.operation.rawValue] + Self.digits(term.number) }
            keys.append("Equals")
        }
        guard keys.count <= OnePlan.maxSteps else { return nil }
        guard parts[0].first == nil || value?.isFinite == true else { return nil }
        return OnePlan(steps: keys.map(OnePlan.Step.press), say: opener, result: .init(expected: value))
    }

    /// Said without a calculator. Nil unless the words are a whole sum and nothing else.
    static func answer(to goal: String) -> String? {
        let asked = goal.replacing(#/(?i)^\s*(?:(?:hey )?perry,? )?(?:what is|what's|what’s|how much is) /#, with: "")
        guard let sum = Self(asked), sum.parts[0].first != nil, let value = sum.value, value.isFinite, let said = OnePlan.Result.spoken(value) else { return nil }
        return "\(sum.opener) \(said)."
    }

    private var opener: String { parts.count == 1 && parts[0].first != nil && words.first?.isNumber == true ? words + " is" : "That makes" }

    /// Nil when it depends on what the calculator shows.
    var value: Double? {
        var total: Double?
        for part in parts {
            guard let start = part.first.flatMap(Double.init) ?? total else { return nil }
            var sum = 0.0, product = start
            for term in part.terms {
                guard let number = Double(term.number) else { return nil }
                switch term.operation {
                case .multiply: product *= number
                case .divide: product /= number
                case .add: (sum, product) = (sum + product, number)
                case .subtract: (sum, product) = (sum + product, -number)
                }
            }
            total = sum + product
        }
        return total
    }

    private static func digits(_ number: String) -> [String] { number.map { $0 == "." ? "Point" : String($0) } }

    private static let opening = #/^(?:clear (?:it|that|the calculator) (?:and|then) )?(?:work out|calculate|compute|do) /#
    private static let operations: [(String, Operation)] = [
        ("plus", .add), ("minus", .subtract), ("take away", .subtract), ("times", .multiply), ("multiplied by", .multiply), ("divided by", .divide),
    ]

    private static func part(_ said: String) -> Part? {
        let said = said.replacing(opening, with: "").replacing(#/ together$/#, with: "")
        func number(_ text: Substring) -> String? {
            text.wholeMatch(of: #/\d{1,12}(?:\.\d{1,8})?/#) != nil ? String(text) : nil
        }
        func terms(_ text: Substring) -> [Term]? {
            var rest = text, terms: [Term] = []
            while !rest.isEmpty {
                guard let (name, operation) = operations.first(where: { rest.hasPrefix($0.0 + " ") }) else { return nil }
                rest = rest.dropFirst(name.count + 1)
                let word = rest.prefix { $0 != " " }
                guard let value = number(word) else { return nil }
                terms.append(Term(operation: operation, number: value))
                rest = rest.dropFirst(word.count).drop { $0 == " " }
            }
            return terms.isEmpty ? nil : terms
        }
        if let more = terms(said[...]) { return Part(first: nil, terms: more) }
        if let first = number(said.prefix { $0 != " " }), let rest = terms(said.dropFirst(first.count + 1)) { return Part(first: first, terms: rest) }
        let shown = ["it", "that", "this", "the result", "the answer"]
        if let match = said.wholeMatch(of: #/(multiply|divide) (.+) by (\S+)/#), let by = number(match.3) {
            let term = Term(operation: match.1 == "multiply" ? .multiply : .divide, number: by)
            if shown.contains(String(match.2)) { return Part(first: nil, terms: [term]) }
            return number(match.2).map { Part(first: $0, terms: [term]) }
        }
        if let match = said.wholeMatch(of: #/(add|subtract|take away|take) (\S+) (to|from) (.+)/#), let value = number(match.2), (match.1 == "add") == (match.3 == "to") {
            let term = Term(operation: match.1 == "add" ? .add : .subtract, number: value)
            if shown.contains(String(match.4)) { return Part(first: nil, terms: [term]) }
            return number(match.4).map { Part(first: $0, terms: [term]) }
        }
        if let match = said.wholeMatch(of: #/(add|subtract) (\S+)/#), let value = number(match.2) {
            return Part(first: nil, terms: [Term(operation: match.1 == "add" ? .add : .subtract, number: value)])
        }
        if let match = said.wholeMatch(of: #/add (.+)/#) {
            let numbers = match.1.split(separator: " ").filter { $0 != "and" }.map(number)
            guard numbers.count >= 2, numbers.allSatisfy({ $0 != nil }), match.1.contains(" and ") else { return nil }
            return Part(first: numbers[0], terms: numbers.dropFirst().map { Term(operation: .add, number: $0!) })
        }
        return nil
    }
}

extension OnePlan {
    /// The sentence ends with the number on the calculator's display.
    struct Result: Equatable, Sendable {
        /// What it should be. Any other number means the presses went wrong.
        let expected: Double?

        func read(from shown: [String]) -> String? {
            guard let value = shown.reversed().lazy.compactMap(Self.number).first else { return nil }
            if let expected, abs(value - expected) > max(1, abs(expected)) * 1e-6 { return nil }
            return Self.spoken(value)
        }

        static func spoken(_ value: Double) -> String? {
            guard abs(value) < 1e15 else { return nil }
            let locale = Locale(identifier: "en_US")
            if value == value.rounded() { return value.formatted(.number.precision(.fractionLength(0)).locale(locale)) }
            let digits = max(6, String(Int(abs(value))).count + 2)
            let text = value.formatted(.number.precision(.significantDigits(1...digits)).locale(locale))
            return Double(text.replacing(",", with: "")) == value ? text : "about " + text
        }

        private static func number(_ text: String) -> Double? {
            var said = SpokenNumbers.key(text.filter { !$0.isWhitespace || $0 == " " }.replacing("\u{200E}", with: ""))
            let isNegative = said.hasPrefix("negative ") || said.hasPrefix("minus ") || "-−".contains(text.trimmingCharacters(in: .whitespaces).first ?? " ")
            said = said.replacing(#/^(?:negative|minus) /#, with: "")
            return said.wholeMatch(of: #/\d+(?:\.\d+)?/#) == nil ? nil : Double(said).map { isNegative ? -$0 : $0 }
        }
    }
}
