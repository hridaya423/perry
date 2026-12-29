import AppKit
import Foundation
import PerryBrain
import PerryCore

struct BrowserCommand: Sendable {
    let method: String
    let params: [String: JSONValue]
}

actor BrowserLane {
    static let shared = BrowserLane(devTools: .shared)

    struct Tab: Sendable, Equatable {
        let id: String
        let title: String
        let url: String
    }

    enum Verification: Sendable {
        case fresh
        case stamped
    }

    struct Gate: Sendable {
        let session: String
        let epoch: Int
        let document: Int?
        let metadata: Int?
    }

    private struct Attachment {
        let target: String
        var session: String
        var epoch: Int
        var verified: PageSnapshot?
    }

    private static let internalSchemes = ["chrome://", "chrome-untrusted://", "devtools://", "chrome-extension://", "edge://", "brave://", "about:"]
    private static let maxDrift = 3

    let devTools: ChromeDevTools
    private var attachments: [UUID: Attachment] = [:]

    private let front: @Sendable () -> String?

    init(devTools: ChromeDevTools, front: @escaping @Sendable () -> String? = { NSWorkspace.shared.frontmostApplication?.bundleIdentifier }) {
        self.devTools = devTools
        self.front = front
    }

    /// Looking for Chrome's own door while another browser is in front takes ten seconds and finds nothing.
    nonisolated func checkBrowser() throws {
        if let name = ChromeEndpoint.otherBrowser(front()) { throw BrowserError.notThisBrowser(name) }
    }

    func tabs() async throws -> [Tab] {
        try checkBrowser()
        return try await devTools.send("Target.getTargets")["targetInfos"]?.arrayValue?.compactMap { info -> Tab? in
            guard info["type"]?.stringValue == "page", let id = info["targetId"]?.stringValue else { return nil }
            return Tab(id: id, title: info["title"]?.stringValue ?? "", url: info["url"]?.stringValue ?? "")
        } ?? []
    }

    func currentTab(run: UUID) async throws -> Tab {
        let (attachment, tab) = try await verified(run: run, .fresh)
        if let tab { return tab }
        return try await info(of: attachment.target)
    }

    /// One command. `.fresh` asks the browser for the tab's title and URL first, which is the protected-page check
    /// at a mutation boundary. `.stamped` skips that read only while the browser has reported no title, URL or
    /// document change for the tab since the last fresh read. Both forms are refused atomically, before anything is
    /// sent, if the page drifts between the check and the send.
    func command(
        _ method: String,
        _ params: [String: JSONValue] = [:],
        run: UUID,
        timeout: Duration = .seconds(15),
        verification: Verification = .fresh,
        within gate: Gate? = nil
    ) async throws -> JSONValue {
        var mode = gate == nil ? verification : .stamped
        for _ in 0..<Self.maxDrift {
            if let gate, await navigated(since: gate) { throw BrowserError.interrupted(sent: 0, of: 1) }
            let (attachment, _) = try await verified(run: run, mode)
            if let gate, gate.session != attachment.session || gate.epoch != attachment.epoch {
                throw BrowserError.interrupted(sent: 0, of: 1)
            }
            do {
                return try await devTools.send(
                    method, params, session: attachment.session, timeout: timeout,
                    expecting: expectation(for: attachment, gate: gate)
                )
            } catch let drift as PageDrift {
                if gate != nil, drift != .metadata || gate?.metadata != nil { throw BrowserError.interrupted(sent: 0, of: 1) }
                if drift == .gone { markLost(run: run) }
                mode = .fresh
            } catch BrowserError.chrome(let message) where Self.isLostSession(message) {
                if gate != nil { throw BrowserError.interrupted(sent: 0, of: 1) }
                markLost(run: run)
                mode = .fresh
            }
        }
        throw BrowserError.interrupted(sent: 0, of: 1)
    }

    /// An ordered burst with a bounded number of requests in flight. The tab is checked once up front; after that the
    /// burst stops on the first document change or session loss and reports how many commands were sent.
    func pipeline(
        _ commands: [BrowserCommand],
        run: UUID,
        within existing: Gate? = nil,
        window: Int = 16,
        timeout: Duration = .seconds(15)
    ) async throws {
        let gate: Gate
        if let existing { gate = existing } else { gate = try await begin(run: run) }
        var index = 0
        var drifts = 0
        while index < commands.count {
            let (attachment, _) = try await verified(run: run, .stamped)
            guard gate.session == attachment.session, gate.epoch == attachment.epoch else {
                throw BrowserError.interrupted(sent: index, of: commands.count)
            }
            guard attachment.verified != nil else {
                for command in commands[index...] {
                    _ = try await self.command(command.method, command.params, run: run, timeout: timeout)
                }
                return
            }
            let outcome = await devTools.pipeline(
                Array(commands[index...]), session: attachment.session,
                expecting: expectation(for: attachment, gate: gate), window: window, timeout: timeout
            )
            index += outcome.submitted
            guard let failure = outcome.failure else { return }
            guard let drift = failure as? PageDrift else { throw failure }
            drifts += 1
            if drift != .metadata || gate.metadata != nil || drifts > Self.maxDrift {
                throw BrowserError.interrupted(sent: index, of: commands.count)
            }
        }
    }

    func begin(run: UUID, pinMetadata: Bool = false) async throws -> Gate {
        let (attachment, _) = try await verified(run: run, .fresh)
        return Gate(session: attachment.session, epoch: attachment.epoch, document: attachment.verified?.document,
                    metadata: pinMetadata ? attachment.verified?.metadata : nil)
    }

    func session(run: UUID) async throws -> String {
        try await verified(run: run, .stamped).0.session
    }

    func dialog(run: UUID) async throws -> JSONValue? {
        await devTools.dialog(session: try await verified(run: run, .stamped).0.session)
    }

    func pageState(run: UUID) async throws -> (target: String, dialog: JSONValue?) {
        let attachment = try await verified(run: run, .fresh).0
        return (attachment.target, await devTools.dialog(session: attachment.session))
    }

    func attachedTarget(run: UUID) async -> String? {
        guard let existing = attachments[run], await devTools.isLive(session: existing.session, epoch: existing.epoch) else { return nil }
        return existing.target
    }

    /// Resets state Perry itself changed, such as drag interception. It reads and acts on no page content, so it
    /// is allowed even if the page has since become protected.
    func cleanup(_ method: String, _ params: [String: JSONValue], run: UUID) async {
        guard let attachment = attachments[run] else { return }
        _ = try? await devTools.send(method, params, session: attachment.session, timeout: .seconds(5))
    }

    @discardableResult
    func attach(run: UUID, to target: String) async throws -> Tab {
        try await attach(run: run, to: info(of: target))
    }

    @discardableResult
    func attach(run: UUID, to tab: Tab, checking: Bool = true) async throws -> Tab {
        if checking { try await Self.ensureAllowed(tab) }
        let session = try await devTools.send("Target.attachToTarget", ["targetId": .string(tab.id), "flatten": .bool(true)])["sessionId"]?.stringValue
        guard let session else { throw BrowserError.chrome("Chrome didn’t attach to that tab.") }
        let epoch = await devTools.track(session: session, target: tab.id)
        _ = try await devTools.send("Page.enable", session: session)
        if let previous = attachments[run], previous.session != session {
            _ = try? await devTools.send("Target.detachFromTarget", ["sessionId": .string(previous.session)])
        }
        attachments[run] = Attachment(target: tab.id, session: session, epoch: epoch, verified: nil)
        return tab
    }

    func release(run: UUID) async {
        guard let previous = attachments.removeValue(forKey: run) else { return }
        _ = try? await devTools.send("Target.detachFromTarget", ["sessionId": .string(previous.session)])
    }

    func resolve(_ reference: String) async throws -> Tab {
        let all = try await tabs()
        if let exact = all.first(where: { $0.id == reference }) {
            try await Self.ensureAllowed(exact)
            return exact
        }
        let matches = all.filter { $0.id.hasPrefix(reference) || $0.url.contains(reference) || $0.title.localizedCaseInsensitiveContains(reference) }
        guard let tab = matches.first else { throw BrowserError.chrome("No tab matches “\(reference)”.") }
        try await Self.ensureAllowed(tab)
        return tab
    }

    private func expectation(for attachment: Attachment, gate: Gate?) -> PageExpectation {
        PageExpectation(
            session: attachment.session, epoch: attachment.epoch,
            metadata: gate?.metadata ?? attachment.verified?.metadata, document: gate?.document ?? attachment.verified?.document
        )
    }

    private func navigated(since gate: Gate) async -> Bool {
        guard let document = gate.document, let snapshot = await devTools.snapshot(session: gate.session), snapshot.epoch == gate.epoch else { return false }
        return snapshot.document != document
    }

    private func markLost(run: UUID) {
        guard var lost = attachments[run] else { return }
        lost.epoch = -1
        lost.verified = nil
        attachments[run] = lost
    }

    private func verified(run: UUID, _ verification: Verification) async throws -> (Attachment, Tab?) {
        var current = try await live(run: run)
        if verification == .stamped, let seen = current.verified, await snapshot(of: current) == seen {
            return (current, nil)
        }
        let before = await snapshot(of: current)
        let tab = try await info(of: current.target)
        try await Self.ensureAllowed(tab)
        current.verified = before
        attachments[run] = current
        return (current, tab)
    }

    private func snapshot(of attachment: Attachment) async -> PageSnapshot? {
        guard let snapshot = await devTools.snapshot(session: attachment.session), snapshot.epoch == attachment.epoch else { return nil }
        return snapshot
    }

    private func live(run: UUID) async throws -> Attachment {
        if let existing = attachments[run] {
            if await devTools.isLive(session: existing.session, epoch: existing.epoch) { return existing }
            let tab = try await info(of: existing.target)
            try await Self.ensureAllowed(tab)
            try await attach(run: run, to: tab, checking: false)
            guard let reattached = attachments[run] else { throw BrowserError.tabClosed }
            return reattached
        }
        try checkBrowser()
        let pages = try await tabs().filter { !Self.isInternal($0.url) }
        let front = await MainActor.run { ChromeEndpoint.onScreenWindows().first { ChromeEndpoint.isBrowser(bundleID: $0.bundleID) }?.title }
        let chosen = front.flatMap { title in pages.first { !$0.title.isEmpty && title.hasPrefix($0.title) } } ?? pages.first
        guard let chosen else { throw BrowserError.noTab }
        try await attach(run: run, to: chosen)
        guard let attached = attachments[run] else { throw BrowserError.noTab }
        return attached
    }

    private func info(of target: String) async throws -> Tab {
        do {
            let info = try await devTools.send("Target.getTargetInfo", ["targetId": .string(target)])["targetInfo"]
            return Tab(id: target, title: info?["title"]?.stringValue ?? "", url: info?["url"]?.stringValue ?? "")
        } catch BrowserError.chrome(let message) where message.localizedCaseInsensitiveContains("no target") {
            throw BrowserError.tabClosed
        }
    }

    private static func isLostSession(_ message: String) -> Bool {
        message.localizedCaseInsensitiveContains("session with given id")
    }

    static func isInternal(_ url: String) -> Bool {
        internalSchemes.contains { url.hasPrefix($0) }
    }

    static func isProtected(_ tab: Tab) -> Bool {
        TrustGuard().isWindowBlocked(WindowContext(appBundleID: "", title: tab.title))
    }

    static func ensureAllowed(_ tab: Tab) async throws {
        guard await Leave.mayUse("", title: tab.title, name: URL(string: tab.url)?.host() ?? "your browser") else { throw BrowserError.protectedPage }
    }
}

enum BrowserKeys {
    struct Stroke: Equatable {
        let key: String
        let code: String
        let virtualKey: Int
        let text: String
        let modifiers: Int
    }

    private static let named: [String: (Int, String, String)] = [
        "enter": (13, "Enter", "\r"), "return": (13, "Enter", "\r"), "tab": (9, "Tab", "\t"),
        "backspace": (8, "Backspace", ""), "delete": (46, "Delete", ""), "escape": (27, "Escape", ""), "esc": (27, "Escape", ""),
        "space": (32, "Space", " "), "arrowleft": (37, "ArrowLeft", ""), "left": (37, "ArrowLeft", ""),
        "arrowup": (38, "ArrowUp", ""), "up": (38, "ArrowUp", ""), "arrowright": (39, "ArrowRight", ""), "right": (39, "ArrowRight", ""),
        "arrowdown": (40, "ArrowDown", ""), "down": (40, "ArrowDown", ""), "home": (36, "Home", ""), "end": (35, "End", ""),
        "pageup": (33, "PageUp", ""), "pagedown": (34, "PageDown", ""),
    ]
    private static let punctuation: [Character: (String, Int)] = [
        "`": ("Backquote", 192), "-": ("Minus", 189), "=": ("Equal", 187), "[": ("BracketLeft", 219), "]": ("BracketRight", 221),
        "\\": ("Backslash", 220), ";": ("Semicolon", 186), "'": ("Quote", 222), ",": ("Comma", 188), ".": ("Period", 190), "/": ("Slash", 191),
    ]
    private static let shifted: [Character: Character] = [
        "~": "`", "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8", "(": "9", ")": "0",
        "_": "-", "+": "=", "{": "[", "}": "]", "|": "\\", ":": ";", "\"": "'", "<": ",", ">": ".", "?": "/",
    ]
    private static let modifierBits: [String: Int] = ["alt": 1, "option": 1, "ctrl": 2, "control": 2, "cmd": 4, "command": 4, "meta": 4, "shift": 8]

    static func modifiers(_ names: [String]) -> Int {
        names.reduce(0) { $0 | (modifierBits[$1.lowercased()] ?? 0) }
    }

    static func stroke(_ key: String, modifiers: Int = 0) -> Stroke {
        if let entry = named[key.lowercased()] {
            return Stroke(key: entry.1 == "Space" ? " " : entry.1, code: entry.1, virtualKey: entry.0, text: entry.2, modifiers: modifiers)
        }
        guard key.count == 1, let character = key.first else {
            return Stroke(key: key, code: key, virtualKey: 0, text: "", modifiers: modifiers)
        }
        let base = shifted[character] ?? character
        let needsShift = shifted[character] != nil || character.isUppercase
        let shortcut = modifiers & 7 != 0
        let effective = needsShift && !shortcut ? modifiers | 8 : modifiers
        if base.isASCII, base.isLetter {
            let upper = String(base).uppercased()
            return Stroke(key: key, code: "Key\(upper)", virtualKey: Int(upper.unicodeScalars.first!.value), text: key, modifiers: effective)
        }
        if base.isASCII, base.isNumber {
            return Stroke(key: key, code: "Digit\(base)", virtualKey: Int(base.unicodeScalars.first!.value), text: key, modifiers: effective)
        }
        if let entry = punctuation[base] {
            return Stroke(key: key, code: entry.0, virtualKey: entry.1, text: key, modifiers: effective)
        }
        return Stroke(key: key, code: "", virtualKey: 0, text: key, modifiers: modifiers)
    }

    static func events(for stroke: Stroke) -> [[String: JSONValue]] {
        var base: [String: JSONValue] = [
            "key": .string(stroke.key), "code": .string(stroke.code), "modifiers": .number(Double(stroke.modifiers)),
            "windowsVirtualKeyCode": .number(Double(stroke.virtualKey)), "nativeVirtualKeyCode": .number(Double(stroke.virtualKey)),
        ]
        let shortcut = stroke.modifiers & 7 != 0
        let printable = stroke.key.count == 1 && !stroke.text.isEmpty && !shortcut
        if shortcut, stroke.code.hasPrefix("Key") {
            let command: String? = ["KeyA": "SelectAll", "KeyC": "Copy", "KeyV": "Paste", "KeyX": "Cut", "KeyZ": "Undo"][stroke.code]
            if let command, stroke.modifiers & 4 != 0 { base["commands"] = .array([.string(command)]) }
        }
        var down = base
        down["type"] = .string(base["commands"] == nil ? "keyDown" : "rawKeyDown")
        if !printable, !stroke.text.isEmpty, !shortcut { down["text"] = .string(stroke.text) }
        var events = [down]
        if printable {
            var char = base
            char["type"] = .string("char")
            char["text"] = .string(stroke.text)
            events.append(char)
        }
        var up = base
        up["type"] = .string("keyUp")
        up.removeValue(forKey: "commands")
        events.append(up)
        return events
    }
}
