import Foundation

enum PreparedText {
    static func key(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil)
            .split(whereSeparator: \.isWhitespace)
            .joined(separator: " ")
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

    /// The name of a box that Perry neither reads nor fills in. Typing into "Order number" or "Send to" orders and sends nothing.
    static func isSecret(_ name: String) -> Bool {
        name.firstMatch(of: #/(?i)pass(?:w|code|phrase|key)|credential|secret|\btokens?\b|\bpin\b|\bcv[cv]\b|card number|security code/#) != nil
    }
}
