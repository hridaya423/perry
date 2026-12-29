import Foundation

public enum SpeechText {
    private static let heading = #/^#{1,6}\s+/#
    private static let listMarker = #/^(?:[-*+•]|\d{1,2}[.)])\s+/#
    private static let quote = #/^>\s*/#
    private static let markdownLink = #/!?\[([^\]]+)\]\([^)]*\)/#
    private static let url = #/https?://(?:www\.)?([^/\s)]+)[^\s)]*/#
    private static let path = #/(?:~|/Users/[^/\s]+)?(?:/[\w.\- ]+)+/([\w.\-]+\.\w+)/#
    private static let emphasis = #/(\*\*|__|\*|`)(.+?)\1/#
    private static let whitespaceRun = #/\s{2,}/#
    private static let percent = #/(\d)\s?%/#
    private static let currency = #/\$(\d[\d,]*(?:\.\d+)?)([kKmMbB])?\b/#
    private static let range = #/(\d)\s?–\s?(\d)/#
    private static let eg = #/\be\.g\.\s?/#
    private static let ie = #/\bi\.e\.\s?/#
    private static let etc = #/\betc\./#
    private static let number = #/\b\d{1,3}(?:,\d{3})+\b|\b\d+(?:\.\d+)?\b/#

    public struct Stream: Sendable {
        private var inFence = false

        public init() {}

        public mutating func next(_ text: String, spellNumbers: Bool = false) -> String {
            var lines: [String] = []
            for raw in text.components(separatedBy: .newlines) {
                var line = raw.trimmingCharacters(in: .whitespaces)
                if line.hasPrefix("```") { inFence.toggle(); continue }
                if inFence || line.allSatisfy({ "-=*_|: ".contains($0) }) { continue }
                if line.hasPrefix("#") {
                    line = line.replacing(SpeechText.heading, with: "")
                }
                if let first = line.first, first.isNumber || "-*+•".contains(first) {
                    line = line.replacing(SpeechText.listMarker, with: "")
                }
                if line.hasPrefix(">") {
                    line = line.replacing(SpeechText.quote, with: "")
                }
                lines.append(line)
            }
            return SpeechText.speakable(lines, spellNumbers: spellNumbers)
        }
    }

    private static func speakable(_ lines: [String], spellNumbers: Bool) -> String {
        var spoken = lines.map(endSentence).joined(separator: " ")
        if spoken.contains("[") {
            spoken = spoken.replacing(SpeechText.markdownLink) { String($0.1) }
        }
        if spoken.contains("://") {
            spoken = spoken.replacing(SpeechText.url) { spokenHost(String($0.1)) }
        }
        if spoken.contains("/") {
            spoken = spoken.replacing(SpeechText.path) { String($0.1) }
        }
        if spoken.contains("*") || spoken.contains("_") || spoken.contains("`") {
            spoken = spoken.replacing(SpeechText.emphasis) { String($0.2) }
        }
        if spoken.contains("`") {
            spoken = spoken.replacing("`", with: "")
        }
        spoken = expandSymbols(spoken)
        if spellNumbers && spoken.contains(where: \.isNumber) { spoken = expandNumbers(spoken) }
        if spoken.contains("  ") || spoken.utf8.contains(where: { $0 < 32 || $0 >= 128 }) {
            spoken = spoken.replacing(SpeechText.whitespaceRun, with: " ")
        }
        return spoken.trimmingCharacters(in: .whitespaces)
    }

    private static func endSentence(_ line: String) -> String {
        guard let last = line.last, !".?!…:;,".contains(last) else { return line }
        return line + "."
    }

    private static func spokenHost(_ host: String) -> String {
        host.split(separator: ".").joined(separator: " dot ")
    }

    private static let keys: [(String, String)] = [
        ("⌘", "Command "), ("⌥", "Option "), ("⌃", "Control "), ("⇧", "Shift "),
        ("↩", "Return "), ("⎋", "Escape "), ("⌫", "Delete "), ("→", " to "), ("←", " from "),
        (" & ", " and "), ("≈", "about "), ("±", "plus or minus "), ("°", " degrees"),
    ]

    private static func expandSymbols(_ text: String) -> String {
        var text = text
        for (symbol, word) in keys where text.contains(symbol) { text = text.replacing(symbol, with: word) }
        if text.contains("%") {
            text = text.replacing(SpeechText.percent) { "\($0.1) percent" }
        }
        if text.contains("$") {
            text = text.replacing(SpeechText.currency) { match in
                let scale = match.2.map { ["k": " thousand", "m": " million", "b": " billion"][$0.lowercased()] ?? "" } ?? ""
                return "\(match.1)\(scale) dollars"
            }
        }
        if text.contains("–") {
            text = text.replacing(SpeechText.range) { "\($0.1) to \($0.2)" }
        }
        if text.contains("e.g") {
            text = text.replacing(SpeechText.eg, with: "for example ")
        }
        if text.contains("i.e") {
            text = text.replacing(SpeechText.ie, with: "that is ")
        }
        if text.contains("etc") {
            text = text.replacing(SpeechText.etc, with: "and so on.")
        }
        return text
    }

    private static let spellOut: NumberFormatter = {
        let formatter = NumberFormatter()
        formatter.numberStyle = .spellOut
        formatter.locale = Locale(identifier: "en_US")
        return formatter
    }()

    private static func expandNumbers(_ text: String) -> String {
        text.replacing(SpeechText.number) { match in
            let digits = String(match.0).replacing(",", with: "")
            if digits.count == 4, !digits.contains("."), let year = Int(digits), (1900...2099).contains(year) {
                return spokenYear(year)
            }
            guard let value = Double(digits) else { return String(match.0) }
            return spellOut.string(from: NSNumber(value: value)) ?? String(match.0)
        }
    }

    private static func spokenYear(_ year: Int) -> String {
        let high = year / 100, low = year % 100
        if year % 1000 < 10 && year >= 2000 { return spellOut.string(from: NSNumber(value: year)) ?? "\(year)" }
        let tail = low == 0 ? "hundred" : low < 10 ? "oh " + (spellOut.string(from: NSNumber(value: low)) ?? "") : spellOut.string(from: NSNumber(value: low)) ?? ""
        return (spellOut.string(from: NSNumber(value: high)) ?? "") + " " + tail
    }
}
