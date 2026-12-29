import AppKit
import ApplicationServices
import os
import PerryBrain

/// Every app lists all it can do in its menu bar, with names. Perry reads that list on this Mac while the user is still talking,
/// so "show the path bar" runs at once, with no model and without the menu ever opening.
enum MenuCommand {
    struct Entry: Equatable, Sendable {
        let path: String
        let isEnabled: Bool
        let isChecked: Bool

        var title: String { path.components(separatedBy: MenuCommand.separator).last ?? path }
        var menu: String { path.components(separatedBy: MenuCommand.separator).first ?? path }
        var isTopLevel: Bool { path.components(separatedBy: MenuCommand.separator).count == 2 }
    }

    enum Outcome: Equatable, Sendable {
        case chosen(String)
        case dimmed(String)
        /// What the menu does hold, as whole paths, so the next try can use one as it stands.
        case missing([String])
        /// The app answers nothing yet, as while it opens a document.
        case busy
        case refused
    }

    static let separator = " > "

    /// True for an app that writes files of its own. In a browser or a mail app Return can send something.
    static func editsDocuments(_ bundleID: String?) -> Bool {
        guard let bundleID, let info = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID).flatMap(Bundle.init(url:))?.infoDictionary else { return false }
        let types = info["CFBundleDocumentTypes"] as? [[String: Any]] ?? [], links = info["CFBundleURLTypes"] as? [[String: Any]] ?? []
        let schemes = links.flatMap { $0["CFBundleURLSchemes"] as? [String] ?? [] }.map { $0.lowercased() }
        return types.contains { $0["CFBundleTypeRole"] as? String == "Editor" } && Set(schemes).isDisjoint(with: ["http", "https", "mailto", "imessage", "sms", "slack"])
    }

    private struct Item {
        let element: AXUIElement
        let title: String
        let isEnabled: Bool
        let isChecked: Bool
        let children: [AXUIElement]
    }

    private static let maxEntries = 2000, maxListed = 150, maxChoices = 14
    /// These hold the user's own pages, files and contacts, not commands.
    private static let personal: Set<String> = [
        "history", "bookmarks", "favorites", "favourites", "open recent", "recent items", "recent folders", "recently closed", "services", "share", "profiles", "tab", "people",
    ]

    // MARK: Reading

    private struct Taken: Sendable {
        let pid: pid_t
        let at: ContinuousClock.Instant
        let entries: Task<Menus, Never>
        let ready: OSAllocatedUnfairLock<Menus?>

        func matches(_ pid: pid_t) -> Bool { self.pid == pid && at.duration(to: .now) < life }
    }

    /// An accessibility element is only a name for something in another app, and safe to use from any thread.
    private struct Menus: @unchecked Sendable {
        var entries: [Entry] = []
        var elements: [String: AXUIElement] = [:]
        var duplicates: Set<String> = []
    }

    private static let last = OSAllocatedUnfairLock<Taken?>(initialState: nil)
    private static let life: Duration = .seconds(10)
    /// An app that is busy, like a browser that has just opened, can take 17 seconds to say what is in its menus. The reading goes on by
    /// itself, and whoever asks next has it.
    private static let readLimit: Duration = .milliseconds(900)

    /// Starts reading and returns at once. A new word cancels what else was being prepared, but the menus stay the same.
    static func take(_ pid: pid_t?) { _ = reading(pid) }

    static func entries(_ pid: pid_t?) async -> [Entry] {
        guard let taken = reading(pid) else { return [] }
        let found: [Entry]
        if let ready = taken.ready.withLock({ $0 }) {
            found = ready.entries
        } else {
            // Planning, target selection and the agent all share the same in-flight menu read.
            let remaining = readLimit - taken.at.duration(to: .now)
            guard remaining > .zero, let entries = await within(remaining, { await taken.entries.value.entries }) else { return [] }
            found = entries
        }
        if found.isEmpty { last.withLock { if $0?.entries == taken.entries { $0 = nil } } }
        return found
    }

    private static func reading(_ pid: pid_t?) -> Taken? {
        guard let pid, !isBestLeft(pid) else { return nil }
        return last.withLock { taken in
            if let taken, taken.matches(pid) { return taken }
            let ready = OSAllocatedUnfairLock<Menus?>(initialState: nil)
            let entries = Task.detached(priority: .userInitiated) {
                let menus = await read(pid)
                ready.withLock { $0 = menus }
                return menus
            }
            taken = Taken(pid: pid, at: .now, entries: entries, ready: ready)
            return taken
        }
    }

    private static let slow = OSAllocatedUnfairLock(initialState: Set<String>())
    private static let slowRead: Duration = .milliseconds(1500), fileMenu = 2

    /// Being asked makes an app fill its menus in, so one that once took long over it is not asked ahead of need.
    private static func isBestLeft(_ pid: pid_t) -> Bool {
        guard let bundleID = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier else { return false }
        return slow.withLock { $0.contains(bundleID) }
    }

    /// "Show Path Bar" becomes "Hide Path Bar" once it is chosen.
    static func forget() { last.withLock { $0 = nil } }

    @concurrent private static func read(_ pid: pid_t) async -> Menus {
        guard Keys.isAnswering(pid), let bar = bar(pid) else { return Menus() }
        var menus = Menus()
        let began = ContinuousClock.now
        defer {
            if ContinuousClock.now - began > slowRead, let bundleID = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier { _ = slow.withLock { $0.insert(bundleID) } }
        }
        func add(_ path: String, _ item: Item) {
            menus.entries.append(Entry(path: path, isEnabled: item.isEnabled, isChecked: item.isChecked))
            if menus.elements.updateValue(item.element, forKey: path) != nil { menus.duplicates.insert(path) }
        }
        let isBrowser = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier.map(AppTools.isBrowser) == true
        for (place, menu) in items(of: bar).enumerated() where menu.title != "Apple" && !personal.contains(key(menu.title)) {
            // Being asked for it makes Safari look through every other browser for what it could import, and freeze for 10 seconds. A menu step still
            // opens the menu it names.
            if isBrowser, place == fileMenu { continue }
            for item in items(under: menu) where !personal.contains(key(item.title)) {
                guard menus.entries.count < maxEntries, !Task.isCancelled else { return menus }
                let path = menu.title + separator + item.title, inner = item.children.isEmpty ? [] : items(under: item)
                if inner.isEmpty {
                    add(path, item)
                } else {
                    for item in inner { add(path + separator + item.title, item) }
                }
            }
        }
        PerfMark.mark("menu.read")
        return menus
    }

    /// The commands by menu, for a model to choose from.
    private static let maxWaiting = 12

    /// A menu that is dimmed all through, like Slide before there are slides, is listed too, or a plan has to guess what it holds.
    static func listing(_ entries: [Entry], maxBytes: Int = 3500) -> String {
        var menus: [(name: String, titles: [String])] = [], bytes = 0, isCut = false
        func menu(_ entry: Entry) -> String { entry.path.components(separatedBy: separator).dropLast().joined(separator: separator) }
        let usable = Set(entries.filter(\.isEnabled).map(menu))
        for entry in entries {
            let parts = entry.path.components(separatedBy: separator), isWaiting = !usable.contains(menu(entry))
            guard entry.isEnabled || isWaiting else { continue }
            let name = menu(entry) + (isWaiting ? " (dimmed until another command turns it on)" : "")
            let index = menus.firstIndex { $0.name == name }
            if isWaiting, let index, menus[index].titles.count >= maxWaiting { continue }
            // Every text encoding or every colour profile there is.
            if parts.count > 2, let index, menus[index].titles.count >= maxChoices {
                if menus[index].titles.count == maxChoices { menus[index].titles.append("and more") }
                continue
            }
            bytes += (parts.last?.utf8.count ?? 0) + 3
            guard bytes <= maxBytes else { isCut = true; break }
            if let index { menus[index].titles.append(entry.title) } else { menus.append((name, [entry.title])) }
        }
        return menus.map { "\($0.name): \($0.titles.joined(separator: " | "))" }.joined(separator: "\n") + (isCut ? "\n(and more: a menu step with only a menu's name lists what is in it)" : "")
    }

    /// Commands whose names are the user's own words, such as a window's title, are not worth remembering.
    static func namesContent(_ path: String) -> Bool {
        let parts = path.components(separatedBy: separator).map(key)
        return parts.first == "window" || !personal.isDisjoint(with: parts)
    }

    /// The one command with this name, for a press that finds no button called that.
    static func called(_ name: String, in entries: [Entry]) -> String? {
        let named = entries.filter { key($0.title) == key(name) && !namesContent($0.path) }
        // TextEdit's own name for "New Document" is New.
        let found = named.isEmpty && key(name).hasPrefix("new ") ? entries.filter { key($0.menu) == "file" && key($0.title) == "new" } : named
        return found.count == 1 && found[0].isEnabled ? found[0].path : nil
    }

    static func told(_ path: String) -> String {
        let title = path.components(separatedBy: separator).last ?? path, words = title.split(separator: " ")
        let rest = words.dropFirst().joined(separator: " ").lowercased()
        switch words.first {
        case "Show" where !rest.isEmpty: return "Showing the \(rest)."
        case "Hide" where !rest.isEmpty: return "Hid the \(rest)."
        default: return "Chose \(title.replacing("…", with: ""))."
        }
    }

    /// Changes only what the window shows, so it can run before the rest of a request is in.
    static func isHarmless(_ entry: Entry) -> Bool { key(entry.menu) == "view" && !SpokenSteps.isConsequential(entry.title) }

    // MARK: What the user meant

    enum Meant: Equatable, Sendable {
        case command(Entry)
        case already(String)
    }

    /// Only when the user's words are the command's own name, give or take "the" and "mode". "Click CPU" means what is on
    /// screen, not a column setting deep in a menu.
    static func meant(_ goal: String, app: String, in entries: [Entry]) -> Meant? {
        guard !QuickPick.asksSomething(goal), !PreparedText.isSensitive(goal) else { return nil }
        let whole = here(words(SpokenNumbers.key(goal)), app: words(app)), said = bare(whole)
        guard (1...8).contains(said.count) else { return nil }
        func one(_ names: [[String]], in entries: [Entry]) -> Entry? {
            for name in names where !name.isEmpty {
                let found = entries.filter { words($0.title) == name }
                if !found.isEmpty { return found.count == 1 ? found[0] : nil }
            }
            return nil
        }
        func ready(_ entry: Entry) -> Meant? {
            entry.isEnabled && !PreparedText.isSensitive(entry.title) ? .command(entry) : nil
        }
        if let entry = one([whole] + names(said), in: entries) { return ready(entry) }
        if let first = said.first, let opposite = ["show": "hide", "hide": "show"][first], one([[opposite] + said.dropFirst()], in: entries) != nil {
            let name = said.dropFirst().joined(separator: " ")
            return .already("The \(name) is already \(first == "show" ? "showing" : "hidden").")
        }
        if let wanted = setting(said, app: words(app)), let entry = one([wanted, wanted + ["mode"], wanted + ["view"], ["as"] + wanted], in: entries.filter { key($0.menu) == "view" && $0.isTopLevel }) {
            return entry.isChecked ? .already("It’s already set to \(entry.title).") : ready(entry)
        }
        return nil
    }

    private static func asked(_ command: String, app: String, in entries: [Entry]) -> Entry? {
        var wanted = here(words(SpokenNumbers.key(command)), app: words(app))
        if wanted.count > 1, ["find", "get", "use", "do", "click", "choose"].contains(wanted[0]) { wanted.removeFirst() }
        if wanted.count > 1, ["command", "option", "menu", "setting", "item", "button"].contains(wanted[wanted.count - 1]) { wanted.removeLast() }
        var names = names(wanted)
        for name in names {
            if let first = name.first, let opposite = ["show": "hide", "hide": "show"][first] { names.append([opposite] + name.dropFirst()) }
        }
        names += [["show"] + wanted, ["hide"] + wanted]
        for name in names where !name.isEmpty {
            let found = entries.filter { words($0.title) == name }
            if !found.isEmpty { return found.count == 1 ? found[0] : nil }
        }
        return nil
    }

    /// "Where do I turn on the path bar?" and "what’s the shortcut for a new folder?" ask about a command instead of for it.
    static func whereabouts(_ goal: String, app: String, pid: pid_t?) async -> String? {
        guard QuickPick.languageSupported else { return nil }
        let said = QuickPick.spokenGoal(goal)
        guard let question = said.wholeMatch(of: #/(?:where (?:do|can|would|should) (?:i|you)|where's|where is|what(?:'s| is) the (?:keyboard )?shortcut (?:for|to))\s+(.+)/#) else { return nil }
        guard let menus = await within(readLimit, { await reading(pid)?.entries.value }), let entry = asked(String(question.1), app: app, in: menus.entries) else { return nil }
        let keys = menus.elements[entry.path].flatMap { element -> String? in
            guard let values = AXQuery.batch(element, [kAXMenuItemCmdCharAttribute, kAXMenuItemCmdModifiersAttribute]) else { return nil }
            return shortcut(values[0] as? String, modifiers: values[1] as? Int ?? 0)
        }
        let title = words(entry.title), wants = words(said)
        // Offering to hide it means it is showing.
        let already = title.first == "hide" && (wants.contains("show") || wants.contains("on")) ? "It’s already showing. " : ""
        return already + told(entry, keys: keys)
    }

    static func told(_ entry: Entry, keys: String?) -> String {
        "\(entry.path)\(keys.map { ", or press \($0)" } ?? "").\(entry.isEnabled ? "" : " It’s dimmed right now.")"
    }

    /// Menus leave ⌘ out of the modifiers and set a bit when a shortcut has no ⌘.
    static func shortcut(_ key: String?, modifiers: Int) -> String? {
        guard let key, key.count == 1, let first = key.first, first.isLetter || first.isNumber || first.isPunctuation || first.isSymbol else { return nil }
        return (modifiers & 4 != 0 ? "⌃" : "") + (modifiers & 2 != 0 ? "⌥" : "") + (modifiers & 1 != 0 ? "⇧" : "") + (modifiers & 8 == 0 ? "⌘" : "") + key.uppercased()
    }

    private static let fillers: Set<String> = ["the", "a", "an", "my", "this", "that", "its", "your", "me"]

    static func words(_ text: String) -> [String] {
        key(text).split { !$0.isLetter && !$0.isNumber }.map(String.init).filter { !fillers.contains($0) }
    }

    /// "… in Finder" says where, not what.
    private static func here(_ said: [String], app: [String]) -> [String] {
        if !app.isEmpty, said.count > app.count + 1, said.suffix(app.count) == app[...], ["in", "on", "of"].contains(said[said.count - app.count - 1]) { return said.dropLast(app.count + 1) }
        return said
    }

    private static func bare(_ said: [String]) -> [String] {
        said.count > 1 && ["choose", "use"].contains(said[0]) ? Array(said.dropFirst()) : said
    }

    private static func names(_ said: [String]) -> [[String]] {
        var names = [said]
        if said.count > 2, ["make", "create", "start", "open", "add", "get", "give"].contains(said[0]), said[1] == "new" { names.append(Array(said.dropFirst())) }
        if said.count > 2, said.starts(with: ["bring", "up"]) || said.starts(with: ["turn", "on"]) { names.append(["show"] + said.dropFirst(2)) }
        return names
    }

    /// "Change the calculator to scientific mode" asks for "scientific".
    private static func setting(_ said: [String], app: [String]) -> [String]? {
        guard let first = said.first, ["change", "switch", "set", "put", "turn", "go"].contains(first),
              let to = said.firstIndex(where: { ["to", "into"].contains($0) }), to < said.count - 1 else { return nil }
        let what = said[1..<to].filter { $0 != "back" }
        guard what.isEmpty || what == app || what == ["it"] else { return nil }
        var wanted = Array(said[(to + 1)...])
        if wanted.count > 1, ["mode", "view", "layout"].contains(wanted[wanted.count - 1]) { wanted.removeLast() }
        return wanted
    }

    // MARK: Choosing

    /// An app opening a document answers nothing for a while, and turns its commands on only once it is open.
    @concurrent static func choose(_ path: String, pid: pid_t, within limit: Duration = .milliseconds(1500), pasteVersion: Int? = nil) async -> Outcome {
        let clock = ContinuousClock()
        var started = clock.now
        while true {
            guard !Task.isCancelled else { return .refused }
            guard let bar = bar(pid) else {
                if !Keys.isAnswering(pid) {
                    await Keys.awaken(pid)
                    guard !Task.isCancelled, Keys.isAnswering(pid) else { return .busy }
                    started = clock.now
                }
                guard clock.now - started < limit, await pause(40) else { return .refused }
                continue
            }
            let outcome = choose(path, in: bar, pid: pid, pasteVersion: pasteVersion)
            guard case .dimmed = outcome, clock.now - started < min(limit, .milliseconds(500)), await pause(40) else { return outcome }
        }
    }

    static func parts(_ path: String) -> [String] { path.split(whereSeparator: { ">→›".contains($0) }).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty } }

    private static func pause(_ milliseconds: Int) async -> Bool { (try? await Task.sleep(for: .milliseconds(milliseconds))) != nil }

    private static func choose(_ path: String, in bar: AXUIElement, pid: pid_t, pasteVersion: Int?) -> Outcome {
        func press(_ item: Item) -> Outcome { MenuCommand.press(item, pid: pid, pasteVersion: pasteVersion) }
        // The list read while the user was talking already holds it. Its name is checked again in case the menu has changed.
        if let known = last.withLock({ $0 }), known.matches(pid),
           let menus = known.ready.withLock({ $0 }), !menus.duplicates.contains(path),
           let element = menus.elements[path], let item = item(element),
           path.hasSuffix(separator + item.title), item.isEnabled { return MenuCommand.press(item, pid: pid, snapshot: known, pasteVersion: pasteVersion) }
        let path = parts(path)
        let menus = items(of: bar)
        guard let first = path.first else { return .missing(menus.map(\.title)) }
        if path.count == 1, match(first, in: menus) == nil {
            return match(first, in: menus.filter { $0.title != "Apple" }.flatMap { items(under: $0) }).map(press) ?? .missing(menus.map(\.title))
        }
        var level = menus, above: [String] = []
        func paths(_ items: [Item]) -> [String] { items.prefix(maxListed).map { (above + [$0.title]).joined(separator: separator) } }
        for (depth, name) in path.enumerated() {
            guard !Task.isCancelled else { return .refused }
            guard let item = match(name, in: level) else {
                // Format > Underline, for what is in Format > Font.
                let inner = depth == path.count - 1 ? match(name, in: level.flatMap { $0.children.isEmpty ? [] : items(under: $0) }) : nil
                return depth > 0 ? inner.map(press) ?? .missing(paths(level)) : .missing(paths(level))
            }
            above.append(item.title)
            let next = item.children.isEmpty ? [] : items(under: item)
            if depth == path.count - 1 { return next.isEmpty ? press(item) : .missing(paths(next)) }
            level = next
        }
        return .refused
    }

    private static func bar(_ pid: pid_t) -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.5)
        return AXQuery.bool(app, kAXFrontmostAttribute) ? AXQuery.element(app, kAXMenuBarAttribute) : nil
    }

    private static func press(_ item: Item, pid: pid_t, snapshot: Taken? = nil, pasteVersion: Int? = nil) -> Outcome {
        guard item.isEnabled else { return .dimmed(item.title) }
        guard !Task.isCancelled else { return .refused }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.5)
        guard AXQuery.bool(app, kAXFrontmostAttribute) else { return .refused }
        if let snapshot {
            guard last.withLock({ $0?.entries == snapshot.entries && snapshot.matches(pid) }) else { return .refused }
        }
        guard !Task.isCancelled, pasteVersion.map({ $0 == Copied.count }) != false else { return .refused }
        // A command that opens a dialog can answer only after the dialog closes.
        let result = InputDispatch.perform(item.element, kAXPressAction as CFString)
        return result == .success || result == .cannotComplete ? .chosen(item.title) : .refused
    }

    private static func items(under item: Item) -> [Item] { item.children.flatMap { items(of: $0) } }

    private static func items(of menu: AXUIElement) -> [Item] {
        for _ in 0..<maxReads {
            var children: CFTypeRef?
            let result = AXUIElementCopyAttributeValue(menu, kAXChildrenAttribute as CFString, &children)
            if result == .success { return (children as? [AXUIElement] ?? []).compactMap(item) }
            guard result == .failure else { break }
            PerfMark.mark("menu.read_again")
        }
        return []
    }

    /// A menu with Open Recent in it fails the first time an app is asked for it, and answers the second time.
    private static let maxReads = 4

    private static func item(_ element: AXUIElement) -> Item? {
        guard let values = AXQuery.batch(element, [kAXTitleAttribute, kAXEnabledAttribute, "AXMenuItemMarkChar", kAXChildrenAttribute]),
              let title = values[0] as? String, !title.isEmpty else { return nil }
        return Item(element: element, title: title, isEnabled: values[1] as? Bool != false,
                    isChecked: (values[2] as? String)?.isEmpty == false, children: values[3] as? [AXUIElement] ?? [])
    }

    private static func match(_ name: String, in items: [Item]) -> Item? {
        var found = items.filter { key($0.title) == key(name) }
        if found.isEmpty, case let gist = PreparedText.gist(name), !gist.isEmpty { found = items.filter { PreparedText.gist($0.title) == gist } }
        // Numbers lists "New…" twice, once for each version of the command that a held key swaps in.
        return found.count == 1 ? found[0] : Set(found.map(\.title)).count == 1 ? found.first(where: \.isEnabled) ?? found.first : nil
    }

    static func key(_ title: String) -> String {
        PreparedText.key(title).replacing("…", with: "").replacing("...", with: "").trimmingCharacters(in: .whitespaces)
    }
}
