import Foundation

/// Decides how long a spoken transcript must hold still before Perry treats it as final, from how fast this
/// recognizer has actually been revising it rather than from one fixed timer.
struct TranscriptStability: Equatable {
    private(set) var text = ""
    private var changedAt: TimeInterval?
    private var gaps: [TimeInterval] = []
    private var revisedEarlierWordAt: TimeInterval?

    static let defaultCadence: TimeInterval = 0.1
    static let minimumAfterPartial: TimeInterval = 0.15
    static let maximumAfterPartial: TimeInterval = 0.4
    static let riskyCeiling: TimeInterval = 0.8
    private static let negations: Set<String> = ["no", "not", "never", "dont", "don't", "doesnt", "doesn't", "cant", "can't", "wont", "won't", "without"]
    private static let numberWords: Set<String> = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
        "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty", "thirty",
        "forty", "fifty", "sixty", "seventy", "eighty", "ninety", "hundred", "thousand", "million", "a.m", "p.m"
    ]

    mutating func record(_ newText: String, at time: TimeInterval) {
        guard newText != text else { return }
        if let changedAt { gaps = Array((gaps + [max(time - changedAt, 0)]).suffix(8)) }
        if Self.revisesEarlierWord(from: text, to: newText) { revisedEarlierWordAt = time }
        text = newText
        changedAt = time
    }

    mutating func reset() {
        self = TranscriptStability()
    }

    var cadence: TimeInterval {
        guard gaps.count >= 3 else { return Self.defaultCadence }
        return gaps.sorted()[gaps.count / 2]
    }

    /// True while the end of the transcript is the kind a late recognizer revision changes the meaning of.
    func endsRisky(now: TimeInterval) -> Bool {
        if let revisedEarlierWordAt, now - revisedEarlierWordAt < 0.6 { return true }
        return Self.hasRiskyEnding(text)
    }

    static func hasRiskyEnding(_ text: String) -> Bool {
        let tokens = text.lowercased().split(whereSeparator: \.isWhitespace)
        guard let last = tokens.last else { return false }
        let word = last.trimmingCharacters(in: .punctuationCharacters)
        if word.contains(where: \.isNumber) || Self.numberWords.contains(word) { return true }
        if Self.negations.contains(word) || tokens.dropLast().suffix(2).contains(where: { Self.negations.contains($0.trimmingCharacters(in: .punctuationCharacters)) }) {
            return true
        }
        return false
    }

    /// How long the transcript must stay unchanged before it counts as final. `afterRelease` is the wait that
    /// starts when the user lets go, before any partial has arrived for the last audio.
    func settleDelay(afterRelease: Bool, now: TimeInterval) -> TimeInterval {
        var delay = min(max(cadence * 2, Self.minimumAfterPartial), Self.maximumAfterPartial)
        if afterRelease { delay = min(max(delay * 2, 0.3), 0.6) }
        if endsRisky(now: now) { delay = min(delay * 1.75, Self.riskyCeiling) }
        return delay
    }

    private static func revisesEarlierWord(from old: String, to new: String) -> Bool {
        if let last = old.last, !last.isWhitespace {
            guard let separator = old.lastIndex(where: \.isWhitespace) else { return false }
            let start = old.index(after: separator)
            let count = old.utf8.distance(from: old.startIndex, to: start)
            // Keep possible grapheme extensions of the separator on the full comparison path.
            let unchanged = new.utf8.withContiguousStorageIfAvailable { bytes in
                guard bytes.count > count, bytes[count] < 128 else { return false }
                return old.utf8.withContiguousStorageIfAvailable {
                    $0.prefix(count).elementsEqual(bytes.prefix(count))
                } ?? false
            }
            if unchanged == true { return false }
        }
        let before = old.split(whereSeparator: \.isWhitespace)
        let after = new.split(whereSeparator: \.isWhitespace)
        guard before.count >= 2, !after.isEmpty else { return false }
        return zip(before.dropLast(), after).contains { $0 != $1 }
    }
}
