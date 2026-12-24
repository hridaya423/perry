import ApplicationServices
import Foundation

/// A date, a time, or both, as people write them. What isn't said stays as it is.
struct DateWords: Equatable {
    var day: Int?, month: Int?, year: Int?, hour: Int?, minute: Int?
    var hasDate: Bool { day != nil }
    var hasTime: Bool { hour != nil }

    init?(_ text: String, locale: Locale = .current, today: Date = .now) {
        var left = text.lowercased().replacing(#/(\d)(?:st|nd|rd|th)\b/#) { "\($0.1)" }.replacing(#/(\d)t(\d)/#) { "\($0.1) \($0.2)" }
        if let clock = left.firstMatch(of: #/\b([01]?\d|2[0-3])(?::([0-5]\d)(?::[0-5]\d)?)\s*([ap])?\.?m?\b\.?|\b(1[0-2]|0?[1-9])(?:\.([0-5]\d))?\s*([ap])\.?m\b\.?/#), let hour = Int(clock.1 ?? clock.4 ?? "") {
            let half = clock.3 ?? clock.6
            (self.hour, minute) = (half == nil ? hour : hour % 12 + (half == "p" ? 12 : 0), Int(clock.2 ?? clock.5 ?? "0"))
            left.removeSubrange(clock.range)
        } else if let name = left.firstMatch(of: #/\b(noon|midday|midnight)\b/#) {
            (hour, minute) = (name.1 == "midnight" ? 0 : 12, 0)
            left.removeSubrange(name.range)
        }
        let calendar = Calendar(identifier: .gregorian)
        left = left.replacing(#/\b(?:at|on|the|of|mon|tues?|wed(?:nes)?|thu(?:rs?)?|fri|sat(?:ur)?|sun)(?:day)?\b|,/#, with: " ").split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if left.isEmpty {
            guard hour != nil else { return nil }
            return
        }
        if let days = ["today": 0, "tomorrow": 1, "yesterday": -1][left], let date = calendar.date(byAdding: .day, value: days, to: today) {
            let parts = calendar.dateComponents([.day, .month, .year], from: date)
            (day, month, year) = (parts.day, parts.month, parts.year)
        } else if let iso = left.wholeMatch(of: #/(\d{4})[-\/.](\d{1,2})[-\/.](\d{1,2})t?/#) {
            (year, month, day) = (Int(iso.1), Int(iso.2), Int(iso.3))
        } else if let numbers = left.wholeMatch(of: #/(\d{1,2})[-\/. ](\d{1,2})(?:[-\/. ](\d{4}|\d{2}))?/#), let one = Int(numbers.1), let two = Int(numbers.2) {
            let isMonthFirst = DateFormatter.dateFormat(fromTemplate: "dM", options: 0, locale: locale)?.first(where: { "dM".contains($0) }) == "M"
            (day, month) = one > 12 || (!isMonthFirst && two <= 12) ? (one, two) : (two, one)
            year = numbers.3.flatMap { Int($0) }.map { $0 < 100 ? 2000 + $0 : $0 }
        } else if let named = left.wholeMatch(of: #/(\d{1,2})[- ](\p{L}+)\.?(?:[- '’]+(\d{4}|\d{2}))?/#) {
            (day, month, year) = (Int(named.1), Self.month(String(named.2), locale), named.3.flatMap { Int($0) }.map { $0 < 100 ? 2000 + $0 : $0 })
        } else if let named = left.wholeMatch(of: #/(\p{L}+)\.?[- ](\d{1,2})(?:[- '’]+(\d{4}|\d{2}))?/#) {
            (day, month, year) = (Int(named.2), Self.month(String(named.1), locale), named.3.flatMap { Int($0) }.map { $0 < 100 ? 2000 + $0 : $0 })
        }
        guard let day, let month else { return nil }
        let now = calendar.dateComponents([.day, .month, .year], from: today)
        year = year ?? now.year.map { ((now.month ?? 1), (now.day ?? 1)) > (month, day) ? $0 + 1 : $0 }
        guard DateComponents(calendar: calendar, year: year, month: month, day: day).isValidDate else { return nil }
    }

    private static func month(_ name: String, _ locale: Locale) -> Int? {
        guard name.count >= 3 else { return nil }
        for locale in [Locale(identifier: "en_GB"), locale] {
            if let index = months(locale).firstIndex(where: { $0.lowercased().hasPrefix(name) }) ?? (name == "sept" ? 8 : nil) { return index + 1 }
        }
        return nil
    }

    static func months(_ locale: Locale) -> [String] {
        let formatter = DateFormatter()
        formatter.locale = locale
        return formatter.monthSymbols
    }

    func date(from old: Date, _ calendar: Calendar = .current) -> Date? {
        var parts = calendar.dateComponents([.year, .month, .day, .hour, .minute], from: old)
        if hasDate { (parts.day, parts.month, parts.year) = (day, month, year) }
        if hasTime { (parts.hour, parts.minute) = (hour, minute) }
        return calendar.date(from: parts)
    }
}

/// A box for a date, a time or both. Mac apps show the two as separate boxes side by side, and a web page has one for the day, one for the month and so on.
struct DateBox {
    static let role = "AXDateTimeArea"

    struct Piece {
        enum Unit: String { case day, month, year, hour, minute, half }

        let element: AXUIElement, frame: CGRect
        /// Nil for a whole box of a Mac app, which takes a date in one go.
        let unit: Unit?

        init?(_ element: AXUIElement, role: String, name: String?, frame: CGRect) {
            (self.element, self.frame) = (element, frame)
            if role == DateBox.role { unit = nil; return }
            guard role == kAXIncrementorRole, let word = name?.lowercased().split(whereSeparator: { !$0.isLetter && $0 != "/" }).first else { return nil }
            switch word {
            case "day": unit = .day
            case "month": unit = .month
            case "year": unit = .year
            case "hour", "hours": unit = .hour
            case "minute", "minutes": unit = .minute
            case "am/pm": unit = .half
            default: return nil
            }
        }

        /// What macOS says the box shows: hours and minutes, days, months and years.
        var shows: (date: Bool, time: Bool) {
            guard unit == nil else { return ([.day, .month, .year].contains(unit), [.hour, .minute, .half].contains(unit)) }
            let parts = (AXQuery.raw(element, "AXDateTimeComponents") as? NSNumber)?.intValue ?? 0
            return parts == 0 ? (true, true) : (parts & 0xe0 != 0, parts & 0x0e != 0)
        }
    }

    static func hasCursor(_ pid: pid_t?) -> Bool {
        guard let pid else { return false }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        return AXQuery.element(app, kAXFocusedUIElementAttribute).flatMap { AXQuery.string($0, kAXRoleAttribute) }.map { [role, kAXIncrementorRole].contains($0) } == true
    }

    var pieces: [Piece]
    var frame: CGRect { pieces.dropFirst().reduce(pieces[0].frame) { $0.union($1.frame) } }

    /// Puts what stands side by side together, from the left.
    static func grouped(_ pieces: [Piece]) -> [DateBox] {
        var boxes: [DateBox] = []
        for piece in pieces.sorted(by: { ($0.frame.midY / 8).rounded() == ($1.frame.midY / 8).rounded() ? $0.frame.minX < $1.frame.minX : $0.frame.midY < $1.frame.midY }) {
            if let last = boxes.last?.pieces.last, abs(last.frame.midY - piece.frame.midY) <= 6, (-2...30).contains(piece.frame.minX - last.frame.maxX), let box = boxes.last, box.takes(piece) {
                boxes[boxes.count - 1].pieces.append(piece)
            } else { boxes.append(DateBox(pieces: [piece])) }
        }
        return boxes
    }

    private func takes(_ piece: Piece) -> Bool {
        guard (piece.unit == nil) == (pieces[0].unit == nil) else { return false }
        if let unit = piece.unit { return !pieces.contains { $0.unit == unit } }
        return !pieces.contains { $0.shows.date && piece.shows.date || $0.shows.time && piece.shows.time }
    }

    var hasDate: Bool { pieces.contains { $0.shows.date } }
    var hasTime: Bool { pieces.contains { $0.shows.time } }
    var isWritten: Bool { pieces[0].unit != nil }

    private func number(_ unit: Piece.Unit) -> Int? {
        pieces.first { $0.unit == unit }.flatMap { (AXQuery.raw($0.element, kAXValueAttribute) as? NSNumber)?.intValue }
    }

    /// "1 January 2027, 10:45", or nil when nothing is in it yet.
    var told: String? {
        var parts = DateComponents()
        if isWritten {
            (parts.day, parts.month, parts.year, parts.hour, parts.minute) = (number(.day), number(.month), number(.year), number(.hour), number(.minute))
            guard !hasDate || [parts.day, parts.month, parts.year].allSatisfy({ $0 ?? 0 > 0 }) else { return nil }
            if let half = pieces.first(where: { $0.unit == .half }), let hour = parts.hour { parts.hour = hour % 12 + ((AXQuery.string(half.element, kAXValueDescriptionAttribute) ?? "").uppercased() == "PM" ? 12 : 0) }
        } else {
            for piece in pieces {
                guard let date = AXQuery.raw(piece.element, kAXValueAttribute) as? Date else { return nil }
                let all = Calendar.current.dateComponents([.day, .month, .year, .hour, .minute], from: date)
                if piece.shows.date { (parts.day, parts.month, parts.year) = (all.day, all.month, all.year) }
                if piece.shows.time { (parts.hour, parts.minute) = (all.hour, all.minute) }
            }
        }
        let months = DateWords.months(Locale(identifier: "en_GB"))
        let date = parts.day.flatMap { day in parts.month.flatMap { months.indices.contains($0 - 1) ? "\(day) \(months[$0 - 1]) \(parts.year ?? 0)" : nil } }
        let time = parts.hour.map { String(format: "%02d:%02d", $0, parts.minute ?? 0) }
        return [date, time].compactMap(\.self).joined(separator: ", ")
    }

    func says(_ words: DateWords) -> Bool {
        guard let now = told.flatMap({ DateWords($0, locale: Locale(identifier: "en_GB")) }) else { return false }
        return (!words.hasDate || !hasDate || (now.day, now.month, now.year) == (words.day, words.month, words.year)) && (!words.hasTime || !hasTime || (now.hour, now.minute) == (words.hour, words.minute))
    }

    /// Each box is asked what it holds right before it is changed, because setting the date moves the time beside it to that day.
    func set(_ words: DateWords) {
        for piece in pieces where piece.shows.date && words.hasDate || piece.shows.time && words.hasTime {
            guard let old = AXQuery.raw(piece.element, kAXValueAttribute) as? Date, let date = words.date(from: old) else { continue }
            AXUIElementSetAttributeValue(piece.element, kAXValueAttribute as CFString, date as CFDate)
        }
    }

    /// What to type into each part of a box in a page.
    func keys(for words: DateWords) -> [(element: AXUIElement, text: String, number: Int?)] {
        let isHalved = pieces.contains { $0.unit == .half }
        return pieces.compactMap { piece in
            let text: String? = switch piece.unit {
            case .day: words.day.map { String(format: "%02d", $0) }
            case .month: words.month.map { String(format: "%02d", $0) }
            case .year: words.year.map { String(format: "%04d", $0) }
            case .hour: words.hour.map { String(format: "%02d", isHalved ? ($0 + 11) % 12 + 1 : $0) }
            case .minute: words.minute.map { String(format: "%02d", $0) }
            case .half: words.hour.map { $0 < 12 ? "a" : "p" }
            case nil: nil
            }
            return text.map { (piece.element, $0, Int($0)) }
        }
    }
}
