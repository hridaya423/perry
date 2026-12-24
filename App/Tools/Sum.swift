import Foundation

/// Sums and dates worked out here, because a model that does them in its head can be out by weeks and never notice.
enum Sum {
    enum Answer: Equatable {
        case number(Double)
        case date(Date, hasDay: Bool, hasTime: Bool)
    }

    /// The text with each `{=…}` in it worked out. One that can't be is left as it was written.
    static func filled(_ text: String) -> String {
        guard text.contains("{=") else { return text }
        return text.replacing(#/\{=([^{}]{1,200})\}/#) { match in answer(String(match.1)).map { written($0) } ?? String(match.0) }
    }

    /// "Sunday 30 July 2017" for "14 March 1990 + 10000 days".
    static func told(_ text: String) -> String? { answer(text).map { written($0, withWeekday: true) } }

    static func answer(_ text: String, now: Date = .now) -> Answer? {
        let text = text.lowercased().replacing("−", with: "-").replacing("–", with: "-").trimmingCharacters(in: .whitespaces.union(["=", "?"]))
        if let (date, words) = date(text, now) { return .date(date, hasDay: words.hasDate, hasTime: words.hasTime) }
        if let match = text.wholeMatch(of: #/(?:(?:number of |how many )?(days|weeks|months|years|hours|minutes)\s+)?(?:between|from)\s+(.+?)\s+(?:and|to|until)\s+(.+)/#) { return apart(match.2, match.3, match.1, now) }
        if let match = text.wholeMatch(of: #/(?:how many )?(days|weeks|months|years|hours|minutes)\s+(?:until|till|to)\s+(.+)/#) { return apart("today", match.2, match.1, now) }
        if let match = text.wholeMatch(of: #/(.+?)\s+-\s+(.+?)(?:\s+in\s+(days|weeks|months|years|hours|minutes))?/#), let between = apart(match.2, match.1, match.3, now) { return between }
        var parser = Parser(text)
        return parser.whole().map(Answer.number)
    }

    private static func apart(_ from: Substring, _ to: Substring, _ unit: Substring?, _ now: Date) -> Answer? {
        guard let (start, one) = date(String(from), now), let (end, two) = date(String(to), now) else { return nil }
        let isClock = one.hasTime && two.hasTime, seconds = end.timeIntervalSince(start)
        let unit = unit.map(String.init) ?? (isClock ? "hours" : "days")
        let count: Int? = switch unit {
        case "months": calendar.dateComponents([.month], from: start, to: end).month
        case "years": calendar.dateComponents([.year], from: start, to: end).year
        default: nil
        }
        if let count { return .number(Double(count)) }
        if unit == "hours" || unit == "minutes" { return .number(seconds / (unit == "hours" ? 3600 : 60)) }
        guard let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: start), to: calendar.startOfDay(for: end)).day else { return nil }
        return .number(Double(days) / (unit == "weeks" ? 7 : 1))
    }

    private static let calendar = Calendar(identifier: .gregorian)
    private static let spans = #/(\d{1,7})\s*(minutes?|mins?|hours?|hrs?|working days?|days?|weeks?|months?|years?)/#

    /// A date with nothing, or lengths of time, added to it or taken off.
    private static func date(_ text: String, _ now: Date) -> (Date, DateWords)? {
        func moved(_ base: String, by lengths: Substring, _ sign: Int) -> (Date, DateWords)? {
            let left = lengths.replacing(spans, with: "").replacing("and", with: "").filter { !$0.isWhitespace && $0 != "," }
            guard left.isEmpty, case (var date, let words)? = date(base, now) else { return nil }
            for span in lengths.matches(of: spans) {
                guard let count = Int(span.1) else { return nil }
                if span.2.hasPrefix("working") {
                    guard count <= 100_000 else { return nil }
                    var left = count
                    while left > 0, let next = calendar.date(byAdding: .day, value: sign, to: date) {
                        date = next
                        if !calendar.isDateInWeekend(date) { left -= 1 }
                    }
                    continue
                }
                let isTime = span.2.hasPrefix("h") || span.2.hasPrefix("mi")
                let unit: Calendar.Component = span.2.hasPrefix("mi") ? .minute : span.2.hasPrefix("h") ? .hour : span.2.hasPrefix("d") ? .day : span.2.hasPrefix("mo") ? .month : .year
                guard let next = calendar.date(byAdding: span.2.hasPrefix("w") ? .day : unit, value: sign * count * (span.2.hasPrefix("w") ? 7 : 1), to: date) else { return nil }
                date = next
                if isTime, !words.hasTime { return nil }
            }
            return (date, words)
        }
        if let match = text.wholeMatch(of: #/(.+)\s*([+-])\s*(\d[^+-]*[a-z])/#), let found = moved(String(match.1).trimmingCharacters(in: .whitespaces), by: match.3, match.2 == "-" ? -1 : 1) { return found }
        if let match = text.wholeMatch(of: #/(\d.*?)\s+(from|after|before)\s+(.+)/#), let found = moved(String(match.3), by: match.1, match.2 == "before" ? -1 : 1) { return found }
        if let match = text.wholeMatch(of: #/(\d.*?)\s+ago/#) { return moved("today", by: match.1, -1) }
        if text == "now" {
            guard var words = DateWords("today", today: now) else { return nil }
            let parts = calendar.dateComponents([.hour, .minute], from: now)
            (words.hour, words.minute) = (parts.hour, parts.minute)
            return (now, words)
        }
        // A bare number, or 3 - 2, is a sum and no date.
        guard text.contains(where: \.isLetter) || text.contains(":") || text.firstMatch(of: #/\d[-\/]\d{1,2}[-\/]\d/#) != nil, let words = DateWords(text, today: now) else { return nil }
        return words.date(from: calendar.startOfDay(for: now), calendar).map { ($0, words) }
    }

    private static func written(_ answer: Answer, withWeekday: Bool = false) -> String {
        switch answer {
        case .number(let number): return (number + 0).formatted(.number.precision(.significantDigits(1...12)).grouping(.never).locale(Locale(identifier: "en_US_POSIX")))
        case .date(let date, let hasDay, let hasTime):
            let day = withWeekday ? date.formatted(.dateTime.weekday(.wide).day().month(.wide).year()) : date.formatted(.dateTime.day().month(.wide).year())
            let time = date.formatted(date: .omitted, time: .shortened)
            return hasDay ? hasTime ? "\(day), \(time)" : day : time
        }
    }

    /// + - * / ^ %, brackets, sqrt, and "15% of 240".
    private struct Parser {
        private var left: Substring
        private var depth = 0

        init(_ text: String) {
            left = Substring(text.filter { !"£$€¥".contains($0) }.replacing(#/(\d),(?=\d{3}(?!\d))/#) { "\($0.1)" })
        }

        mutating func whole() -> Double? {
            guard let value = sum() else { return nil }
            skip()
            return left.isEmpty && value.isFinite ? value : nil
        }

        private mutating func skip() { left = left.drop(while: \.isWhitespace) }

        private mutating func take(_ marks: [String]) -> String? {
            skip()
            guard let mark = marks.first(where: left.hasPrefix) else { return nil }
            left = left.dropFirst(mark.count)
            return mark
        }

        private mutating func sum() -> Double? {
            guard var value = product() else { return nil }
            while let mark = take(["+", "-", "plus ", "minus "]) {
                guard let next = product() else { return nil }
                value = mark == "+" || mark == "plus " ? value + next : value - next
            }
            return value
        }

        private mutating func product() -> Double? {
            guard var value = power() else { return nil }
            while let mark = take(["*", "×", "x ", "times ", "of ", "/", "÷", "divided by "]) {
                guard let next = power() else { return nil }
                value = ["/", "÷", "divided by "].contains(mark) ? value / next : value * next
            }
            return value
        }

        private mutating func power() -> Double? {
            guard let value = one() else { return nil }
            guard take(["^", "**"]) != nil else { return value }
            return power().map { pow(value, $0) }
        }

        private mutating func one() -> Double? {
            guard depth < 40 else { return nil }
            depth += 1
            defer { depth -= 1 }
            if take(["-"]) != nil { return power().map { -$0 } }
            var value: Double
            if take(["sqrt"]) != nil {
                guard let inside = one(), inside >= 0 else { return nil }
                value = inside.squareRoot()
            } else if take(["("]) != nil {
                guard let inside = sum(), take([")"]) != nil else { return nil }
                value = inside
            } else {
                skip()
                let digits = left.prefix { $0.isNumber || $0 == "." }
                guard let number = Double(digits) else { return nil }
                left = left.dropFirst(digits.count)
                value = number
            }
            while take(["%"]) != nil { value /= 100 }
            return value
        }
    }
}
