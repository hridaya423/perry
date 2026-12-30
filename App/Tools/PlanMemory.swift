import CryptoKit
import Foundation
import os

/// Requests that worked before, so the next time needs no model.
///
/// What the user said is kept only as a keyed fingerprint, and what they had typed is not kept at all: its place is left blank and
/// filled from the new request. "Switch to the grid and search for Menlo" therefore also answers "… search for Futura".
/// Button names are kept, because Perry has to find them again, and each one is still checked on screen before it is pressed.
final class PlanMemory: Sendable {
    typealias Key = Data

    struct Recipe: Codable, Equatable, Sendable {
        var steps: [Step]
        var say: String?
        var blank: Blank?
        var uses = 1
        var usedAt = Date.now
        /// The model was asked again and gave the same steps.
        var isConfirmed = false

        /// Every use buys two more weeks, and none buys more than three months. Something asked once is gone in two weeks.
        var expires: Date { usedAt.addingTimeInterval(min(Double(uses) * 14, 90) * 86_400) }
    }

    struct Step: Codable, Equatable, Sendable {
        enum Kind: String, Codable { case open, press, type, menu }
        let kind: Kind
        /// Empty for typed text, which goes in the blank.
        let name: String
    }

    /// Where the typed words sit in the request: this many words come before them, and this many after.
    struct Blank: Codable, Hashable, Sendable { let before: Int, after: Int }

    struct Found: Sendable {
        let key: Key
        let plan: OnePlan
    }

    /// A site Perry did something in. A model that has never heard of the user's own sites guesses at a famous one instead.
    private struct Site: Codable {
        var uses = 0
        var usedAt = Date.now
    }

    private struct Saved: Codable {
        var salt: Data
        var recipes: [Key: Recipe]
        var sites: [String: Site]?
    }

    private struct State {
        var salt = SymmetricKey(size: .bits256)
        var recipes: [Key: Recipe] = [:]
        var sites: [String: Site] = [:]
        var blanks: [Blank: Int] = [:]
        /// What the window showed when the last request ended. Asking again with nothing moved means it wasn't what the user wanted.
        var last: (key: Key, screen: Int)?
        var saving: Task<Void, Never>?
        var isUnsaved = false
    }

    static let fileName = "plan-memory.plist"
    static let limit = 400
    /// Requests made only once have this much of it to themselves. They can't push out the ones made every day, and those leave them room.
    static let trialLimit = 64
    private static let mark = "\u{FFFC}"

    let file: URL?
    private let state: OSAllocatedUnfairLock<State>
    /// Held while the file changes. Finding a request never waits for it.
    private let disk = OSAllocatedUnfairLock()

    init(directory: URL?, now: Date = .now) {
        file = directory?.appendingPathComponent(Self.fileName)
        var state = State()
        if let file, let data = try? Data(contentsOf: file), let saved = try? PropertyListDecoder().decode(Saved.self, from: data) {
            state.salt = SymmetricKey(data: saved.salt)
            state.recipes = saved.recipes
            state.sites = saved.sites ?? [:]
            Self.prune(&state, at: now)
            for recipe in state.recipes.values { recipe.blank.map { state.blanks[$0, default: 0] += 1 } }
        }
        self.state = OSAllocatedUnfairLock(uncheckedState: state)
    }

    var count: Int { state.withLock { $0.recipes.count } }
    var isEmpty: Bool { state.withLock { $0.recipes.isEmpty && $0.sites.isEmpty } }

    // MARK: Sites

    private static let siteLimit = 30

    func used(site host: String) {
        state.withLock { state in
            state.sites[host, default: Site()].uses += 1
            state.sites[host]?.usedAt = .now
            guard state.sites.count > Self.siteLimit, let oldest = state.sites.min(by: { $0.value.usedAt < $1.value.usedAt }) else { return }
            state.sites[oldest.key] = nil
        }
        save()
    }

    /// The ones used most. Three months without a visit, and one is forgotten.
    var sites: [String] {
        state.withLock { state in
            state.sites = state.sites.filter { $0.value.usedAt.timeIntervalSinceNow > -90 * 86_400 }
            return state.sites.sorted { ($0.value.uses, $0.value.usedAt) > ($1.value.uses, $1.value.usedAt) }.prefix(8).map(\.key)
        }
    }

    // MARK: Finding

    func find(_ goal: String, app: String, screen: Int) -> Found? {
        let words = Self.words(goal)
        guard !words.isEmpty else { return nil }
        let hit: (key: Key, recipe: Recipe)? = state.withLockUnchecked { state in
            guard !state.recipes.isEmpty else { return nil }
            let exact = Self.key(app, words, state.salt)
            if let recipe = state.recipes[exact], recipe.blank == nil { return Self.isDoubtful(exact, recipe, screen, state) ? nil : (exact, recipe) }
            var match: (Key, Recipe)?
            for blank in state.blanks.keys where words.count > blank.before + blank.after {
                let typed = words[blank.before..<(words.count - blank.after)]
                guard Self.isOneThing(typed) else { continue }
                let key = Self.key(app, Self.blanked(words, blank), state.salt)
                guard let recipe = state.recipes[key], recipe.blank == blank else { continue }
                guard match == nil, !Self.isDoubtful(key, recipe, screen, state) else { return nil }
                match = (key, recipe)
            }
            return match
        }
        guard let hit else { return nil }
        let typed: String
        if let blank = hit.recipe.blank {
            guard let value = Self.asSaid(blank, words: words, in: goal) else { return nil }
            typed = value
        } else {
            typed = ""
        }
        let steps = hit.recipe.steps.map { step -> OnePlan.Step in
            switch step.kind {
            case .open: .open(step.name)
            case .press: .press(step.name)
            case .type: .type(typed)
            case .menu: .menu(step.name)
            }
        }
        return Found(key: hit.key, plan: OnePlan(steps: steps, say: hit.recipe.say?.replacing(Self.mark, with: typed)))
    }

    private static func isDoubtful(_ key: Key, _ recipe: Recipe, _ screen: Int, _ state: State) -> Bool {
        guard !recipe.isConfirmed, let last = state.last else { return false }
        return last.key == key && last.screen == screen
    }

    // MARK: Learning

    /// Call only once every step has been checked on screen.
    func learn(_ goal: String, app: String, steps: [OnePlan.Step], say: String?, screen: Int) {
        let words = Self.words(goal)
        guard let recipe = Self.recipe(words, steps: steps, say: say) else { return }
        state.withLockUnchecked { state in
            let key = Self.key(app, recipe.blank.map { Self.blanked(words, $0) } ?? words, state.salt)
            var recipe = recipe
            if let old = state.recipes[key] {
                recipe.isConfirmed = old.steps == recipe.steps
                recipe.uses = old.uses + 1
            }
            Self.remove(key, from: &state)
            state.recipes[key] = recipe
            recipe.blank.map { state.blanks[$0, default: 0] += 1 }
            state.last = (key, screen)
            Self.prune(&state, at: .now)
        }
        save()
    }

    func worked(_ key: Key, screen: Int) {
        state.withLockUnchecked { state in
            state.recipes[key]?.uses += 1
            state.recipes[key]?.usedAt = .now
            state.last = (key, screen)
        }
        save()
    }

    func forget(_ key: Key) {
        state.withLockUnchecked { Self.remove(key, from: &$0) }
        save()
    }

    /// Starts again with a new key, so nothing written before can be matched to a request.
    func forgetEverything() throws {
        try disk.withLock {
            state.withLockUnchecked { state in
                state.saving?.cancel()
                state = State()
            }
            guard let file, FileManager.default.fileExists(atPath: file.path) else { return }
            try FileManager.default.removeItem(at: file)
        }
    }

    /// What would expire first goes first.
    private static func prune(_ state: inout State, at now: Date) {
        for (key, recipe) in state.recipes where recipe.expires <= now { remove(key, from: &state) }
        func shorten(to limit: Int, _ isIncluded: (Recipe) -> Bool) {
            let recipes = state.recipes.filter { isIncluded($0.value) }
            guard recipes.count > limit else { return }
            for (key, _) in recipes.sorted(by: { $0.value.expires < $1.value.expires }).prefix(recipes.count - limit) { remove(key, from: &state) }
        }
        shorten(to: trialLimit) { $0.uses < 2 }
        shorten(to: limit - trialLimit) { $0.uses > 1 }
    }

    private static func remove(_ key: Key, from state: inout State) {
        guard let blank = state.recipes.removeValue(forKey: key)?.blank, let count = state.blanks[blank] else { return }
        state.blanks[blank] = count > 1 ? count - 1 : nil
    }

    static func recipe(_ words: [String], steps: [OnePlan.Step], say: String?) -> Recipe? {
        guard !words.isEmpty, !steps.isEmpty, steps.count <= OnePlan.maxSteps else { return nil }
        let typed = steps.compactMap { if case .type(let text) = $0 { text } else { nil } }
        guard typed.count < 2 else { return nil }
        let kept = steps.compactMap { step -> Step? in
            switch step {
            case .open(let name): Step(kind: .open, name: name)
            case .press(let name): Step(kind: .press, name: name)
            case .type: Step(kind: .type, name: "")
            case .menu(let path): Step(kind: .menu, name: path)
            case .key, .spot, .wait, .hold, .sum, .find, .file, .keepText, .pasteText: nil
            }
        }
        guard kept.count == steps.count, !kept.contains(where: { PreparedText.isSensitive($0.name) }) else { return nil }
        guard let text = typed.first else {
            return Recipe(steps: kept, say: say.flatMap { $0.contains(where: \.isNumber) ? nil : $0 })
        }
        let part = Self.words(text)
        let starts = words.indices.filter { words[$0...].starts(with: part) }
        guard !part.isEmpty, starts.count == 1, starts[0] > 0, isOneThing(part[...]) else { return nil }
        let blanked = say?.replacing(text, with: mark).replacing(text.capitalized, with: mark)
        let leaks = blanked.map { said in said.contains(where: \.isNumber) || !Set(Self.words(said)).isDisjoint(with: part.filter { $0.count > 2 }) } ?? false
        return Recipe(steps: kept, say: leaks ? nil : blanked, blank: Blank(before: starts[0], after: words.count - starts[0] - part.count))
    }

    /// Words that can go in a search box as they are. "Cats and then open Mail" is more than one thing.
    private static func isOneThing(_ words: ArraySlice<String>) -> Bool {
        (1...8).contains(words.count) && OnePlan.unclear.isDisjoint(with: words)
    }

    // MARK: Words

    private static func words(_ goal: String) -> [String] {
        SpokenNumbers.key(goal).split(separator: " ").map(String.init)
    }

    private static func blanked(_ words: [String], _ blank: Blank) -> [String] {
        Array(words.prefix(blank.before)) + [mark] + Array(words.suffix(blank.after))
    }

    private static func key(_ app: String, _ words: [String], _ salt: SymmetricKey) -> Key {
        Data(HMAC<SHA256>.authenticationCode(for: Data((app + "\n" + words.joined(separator: " ")).utf8), using: salt).prefix(16))
    }

    /// Blank offsets count normalized words. Only use them as source offsets when both fixed sides line up.
    private static func asSaid(_ blank: Blank, words: [String], in goal: String) -> String? {
        guard goal.utf8.count <= OnePlan.maxGoalBytes, goal.rangeOfCharacter(from: .controlCharacters) == nil,
              !goal.contains(where: \.isNewline) else { return nil }
        let tokens = goal.split(whereSeparator: \.isWhitespace)
        guard tokens.count > blank.before + blank.after,
              tokens.prefix(blank.before).map({ $0.lowercased() }).elementsEqual(words.prefix(blank.before)),
              tokens.suffix(blank.after).map({ $0.lowercased() }).elementsEqual(words.suffix(blank.after)) else { return nil }

        let start = tokens[blank.before].startIndex
        let end = tokens[tokens.count - blank.after - 1].endIndex
        let value = String(goal[start..<end])
        let part = words[blank.before..<(words.count - blank.after)]
        // A search can land in a browser address bar. Restoring URI syntax can turn it into navigation.
        if value.lowercased() != part.joined(separator: " "),
           value.contains(#/^[a-zA-Z][a-zA-Z0-9+.\-]*:|^[/\\]|@|[.。．｡]\p{L}/#) { return nil }
        // A numeric key must not gain letters and qualify for a nonnumeric field in OnePlan.mayType.
        guard !value.contains(where: \.isLetter) || part.contains(where: { $0.contains(where: \.isLetter) }) else { return nil }
        // A courtesy ending can disappear from the key. Keep it inside the sentence while checking the span.
        guard Self.words("x " + value + " x") == ["x"] + Array(part) + ["x"],
              Self.words(value).elementsEqual(part),
              !SpokenSteps.takesBack(value),
              !value.contains(#/^[=,;:!?'’]|[.,;:!?'’]$|["“”‘;|]|[,.!?:]\s/#),
              !value.contains(#/(?i)\b(?:next|open|click|press|delete|send|quit|close|launch|run|save|submit|switch|tap)\b/#) else { return nil }
        return value
    }

    // MARK: Saving

    /// One write covers everything learned in the half minute after the first change. Quitting writes what is left.
    private func save() {
        guard file != nil else { return }
        state.withLockUnchecked { state in
            state.isUnsaved = true
            guard state.saving == nil else { return }
            state.saving = Task.detached(priority: .utility) { [weak self] in
                guard (try? await Task.sleep(for: .seconds(30))) != nil else { return }
                self?.flush()
            }
        }
    }

    func flush() {
        guard let file, state.withLockUnchecked({ state in
            state.saving = nil
            defer { state.isUnsaved = false }
            return state.isUnsaved
        }) else { return }
        write(to: file)
    }

    func write(to file: URL) {
        disk.withLock {
            let saved = state.withLockUnchecked { Saved(salt: $0.salt.withUnsafeBytes { Data($0) }, recipes: $0.recipes, sites: $0.sites) }
            guard !Task.isCancelled, let data = try? Self.encoder.encode(saved) else { return }
            try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            guard (try? data.write(to: file, options: .atomic)) != nil else { return }
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        }
    }

    private static var encoder: PropertyListEncoder {
        let encoder = PropertyListEncoder()
        encoder.outputFormat = .binary
        return encoder
    }
}
