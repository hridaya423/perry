import Foundation

enum PreparedText {
    /// Nobody says the ellipsis in "Screen Saver…".
    static func spokenLabel(_ label: String) -> String {
        let text = label.unicodeScalars.contains("\u{2019}") ? label.replacingOccurrences(of: "\u{2019}", with: "'") : label
        guard text.unicodeScalars.contains("…") || text.contains("...") else { return key(text) }
        return key(text.replacing(#/(?:\u{2026}|\.\.\.)\s*$/#, with: ""))
    }

    static func key(_ text: String) -> String {
        var previousWasSpace = true
        if text.utf8.allSatisfy({ byte in
            guard (32...126).contains(byte), byte != 32 || !previousWasSpace else { return false }
            previousWasSpace = byte == 32
            return true
        }), !previousWasSpace {
            return text.lowercased()
        }
        return shown(text).folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil)
            .split(whereSeparator: \.isWhitespace)
            .joined(separator: " ")
    }

    /// The name as it is meant: "Add Alarm" for "Add an alarm", "Make Upper Case" for "Make Uppercase", "Show Colors" for "Show Colours".
    /// Only for a name that nothing here has as it stands.
    static func gist(_ text: String) -> String {
        var words = key(text).replacing("&", with: " and ").split { !$0.isLetter && !$0.isNumber && !"+-%#*/=".contains($0) }.map(String.init)
        if words.count > 1 { words.removeAll { ["a", "an", "the", "and"].contains($0) } }
        return [("colour", "color"), ("centre", "center"), ("grey", "gray"), ("favourite", "favorite")].reduce(words.joined()) { $0.replacing($1.0, with: $1.1) }
    }

    /// Marks for the direction of writing and places for icons are in many names, and nobody sees them.
    static func shown(_ text: String) -> String {
        guard text.unicodeScalars.contains(where: isUnseen) else { return text }
        return String(String.UnicodeScalarView(text.unicodeScalars.filter { !isUnseen($0) })).trimmingCharacters(in: .whitespaces)
    }

    private static func isUnseen(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.value { case 0x200E, 0x200F, 0xFFFC, 0x202A...0x202E, 0x2066...0x2069: true; default: false }
    }

    private static let sensitiveStems = [
        "delet", "remov", "eras", "discard", "trash", "send", "submit", "pay", "purchas", "buy", "order", "checkout",
        "confirm", "publish", "transfer", "withdraw", "uninstall", "install", "reset", "format", "clear",
        "unsubscri", "revok", "shar", "invit", "authoriz", "grant", "password", "passcode", "credential", "secret",
        "token", "signout", "logout", "quit", "wipe", "destroy", "overwrit", "replace", "archive", "deactivat",
    ]
    /// "Post" sends something. "Posters" and "Postcard" are only names.
    private static let sensitiveWords: Set<Substring> = ["post", "posts", "posted", "posting"]
    private static let sensitivePhrases = ["sign out", "log out", "sign off", "turn off", "empty trash", "factory"]

    /// Conservative on purpose: a refused label costs coverage, a wrong match costs a real mistake.
    static func isSensitive(_ text: String) -> Bool {
        let words = key(text).split(whereSeparator: { !$0.isLetter && !$0.isNumber })
        let spaced = words.joined(separator: " ")
        if sensitivePhrases.contains(where: spaced.contains) { return true }
        return words.contains { word in sensitiveWords.contains(word) || sensitiveStems.contains { word.hasPrefix($0) } }
    }

    /// Only the user types in one of these. A password shown as plain text sits in an ordinary box.
    static func isPassword(_ name: String) -> Bool { name.firstMatch(of: #/(?i)pass(?:w|code|phrase)/#) != nil }

    /// The name of a box whose contents never leave this Mac.
    static func isSecret(_ name: String) -> Bool {
        name.firstMatch(of: #/(?i)pass(?:w|code|phrase|key)|credential|secret|\btokens?\b|\bpin\b|\bcv[cv]\b|card number|security code/#) != nil
    }
}
