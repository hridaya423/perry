import Foundation

/// Decides which task a spoken correction is for: a named task or app, then the app or window pointed at, then the only
/// running task. A tie is asked about, never guessed.
public enum SteerRouter {
    public enum State: Sendable, Equatable {
        case running, paused, stopped, finished, queued, fixedPlan
    }

    public struct Candidate: Sendable, Equatable {
        public var id: String
        public var goal: String
        public var apps: Set<String>
        public var bundleIDs: Set<String>
        public var windowIDs: Set<Int>
        public var state: State

        public init(id: String, goal: String, apps: Set<String> = [], bundleIDs: Set<String> = [],
                    windowIDs: Set<Int> = [], state: State = .running) {
            self.id = id
            self.goal = goal
            self.apps = apps
            self.bundleIDs = bundleIDs
            self.windowIDs = windowIDs
            self.state = state
        }
    }

    public struct Pointing: Sendable, Equatable {
        public var windowIDs: Set<Int>
        public var bundleIDs: Set<String>

        public init(windowIDs: Set<Int> = [], bundleIDs: Set<String> = []) {
            self.windowIDs = windowIDs
            self.bundleIDs = bundleIDs
        }
    }

    public enum Route: Sendable, Equatable {
        case notCorrection
        case deliver(String)
        case ask([String])
        case unavailable(String, State)
    }

    /// `explicit` means the user chose to steer, so the words need not sound like a correction.
    public static func route(_ text: String, candidates: [Candidate], pointing: Pointing = .init(), explicit: Bool = false) -> Route {
        guard explicit || isCorrection(text) else { return .notCorrection }
        let pointed = pointedAt(candidates, pointing)
        var matched = named(candidates, in: text)
        if matched.isEmpty {
            matched = pointed
        } else if preferRunning(matched).count > 1 {
            let both = preferRunning(matched).filter { candidate in pointed.contains { $0.id == candidate.id } }
            if both.count == 1 { matched = both }
        }
        if matched.isEmpty {
            matched = candidates.filter { $0.state == .running }
            if matched.isEmpty {
                guard explicit, candidates.count == 1 else { return .notCorrection }
                matched = candidates
            }
        }
        let preferred = preferRunning(matched)
        guard let first = preferred.first else { return .notCorrection }
        if first.state != .running { return .unavailable(first.id, first.state) }
        return preferred.count == 1 ? .deliver(first.id) : .ask(preferred.map(\.id))
    }

    /// The reply to "which task?". Anything beyond naming or pointing at one is a new request, not an answer.
    public static func answer(_ text: String, candidates: [Candidate], pointing: Pointing = .init()) -> String? {
        let words = tokens(text)
        guard !words.isEmpty else { return nil }
        let names = candidates.reduce(into: Set<String>()) { $0.formUnion(keywords($1)) }
        var ordinal: Int?
        for word in words {
            if let index = ordinals[word] { ordinal = index; continue }
            if !answerFiller.contains(word), !names.contains(singular(word)) { return nil }
        }
        if let ordinal { return candidates.indices.contains(ordinal) ? candidates[ordinal].id : nil }
        var matched = named(candidates, in: text)
        if matched.isEmpty { matched = pointedAt(candidates, pointing) }
        return matched.count == 1 ? matched[0].id : nil
    }

    public static func isCorrection(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.hasSuffix("?") else { return false }
        let words = tokens(trimmed)
        guard words.count > 1 else { return false }
        let joined = " " + words.joined(separator: " ") + " "
        if [" no thanks ", " no thank you ", " never mind "].contains(where: joined.hasPrefix) { return false }
        if [" instead ", " i meant ", " not that ", " not this ", " not there ", " the other "].contains(where: joined.contains) {
            return true
        }
        if ["no", "nope", "nah", "not", "wrong", "correction"].contains(words[0])
            || joined.hasPrefix(" that s wrong ") || joined.hasPrefix(" that s not ") {
            return true
        }
        return ["wait", "actually", "sorry", "rather"].contains(words[0])
            && words.contains { ["this", "that", "these", "those", "here", "there"].contains($0) }
    }

    private static let ordinals = ["first": 0, "1st": 0, "second": 1, "2nd": 1, "third": 2, "3rd": 2, "fourth": 3, "4th": 3]

    private static let answerFiller: Set<String> = [
        "the", "one", "task", "on", "in", "it", "s", "i", "meant", "mean", "that", "this", "there", "here",
        "for", "please", "yes", "yeah", "with", "a", "an",
    ]

    private static let genericWords: Set<String> = [
        "this", "that", "these", "those", "there", "here", "with", "from", "into", "onto", "over", "then", "than",
        "them", "they", "their", "have", "will", "just", "also", "only", "instead", "actually", "wrong", "meant",
        "make", "open", "send", "find", "create", "update", "change", "move", "copy", "rename", "delete", "write",
        "read", "check", "click", "select", "type", "search", "show", "tell", "put", "take", "give", "list",
        "add", "set", "use", "sum", "all", "each", "every", "some", "other", "another", "same", "last", "next",
        "first", "second", "third", "new", "old", "one", "ones", "thing", "things", "task",
        "column", "columns", "row", "rows", "cell", "cells", "button", "field", "page", "window", "file", "files",
        "folder", "folders", "line", "text", "name", "item", "items", "tab", "section", "number", "word", "title",
    ]

    private static func tokens(_ text: String) -> [String] {
        text.lowercased().components(separatedBy: CharacterSet.alphanumerics.inverted).filter { !$0.isEmpty }
    }

    private static func singular(_ word: String) -> String {
        word.count > 3 && word.hasSuffix("s") && !word.hasSuffix("ss") ? String(word.dropLast()) : word
    }

    private static func appPhrases(_ candidate: Candidate) -> [[String]] {
        candidate.apps.flatMap { app -> [[String]] in
            let words = tokens(app)
            guard let last = words.last else { return [] }
            return words.count > 1 ? [words, [last]] : [words]
        }
    }

    private static func keywords(_ candidate: Candidate) -> Set<String> {
        var result = Set(tokens(candidate.goal).filter { $0.count >= 4 && !genericWords.contains($0) }.map(singular))
        for phrase in appPhrases(candidate) { result.formUnion(phrase.map(singular)) }
        return result
    }

    private static func named(_ candidates: [Candidate], in text: String) -> [Candidate] {
        let spoken = tokens(text)
        let joined = " " + spoken.joined(separator: " ") + " "
        let singulars = Set(spoken.map(singular))
        let byApp = candidates.filter { candidate in
            appPhrases(candidate).contains { joined.contains(" " + $0.joined(separator: " ") + " ") }
        }
        if !byApp.isEmpty { return byApp }
        return candidates.filter { candidate in
            tokens(candidate.goal).contains { $0.count >= 4 && !genericWords.contains($0) && singulars.contains(singular($0)) }
        }
    }

    private static func pointedAt(_ candidates: [Candidate], _ pointing: Pointing) -> [Candidate] {
        let byWindow = candidates.filter { !$0.windowIDs.isDisjoint(with: pointing.windowIDs) }
        guard byWindow.isEmpty else { return byWindow }
        return candidates.filter {
            $0.state != .finished && $0.state != .stopped && !$0.bundleIDs.isDisjoint(with: pointing.bundleIDs)
        }
    }

    private static func preferRunning(_ candidates: [Candidate]) -> [Candidate] {
        let running = candidates.filter { $0.state == .running }
        return running.isEmpty ? candidates : running
    }
}
