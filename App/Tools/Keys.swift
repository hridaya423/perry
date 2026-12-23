import AppKit
import Carbon.HIToolbox
import os

/// Keys sent straight to one app, and never into a password box.
enum Keys {
    struct Press: Equatable, Sendable {
        let name: String
        let flags: UInt64

        /// Whatever is selected goes when one of these is pressed in a document.
        var erases: Bool {
            let isCommand = CGEventFlags(rawValue: flags).contains(.maskCommand)
            return ["delete", "backspace", "forwarddelete"].contains(name) || (isCommand ? ["x", "v"].contains(name) : name.count == 1 || ["return", "enter", "tab", "space"].contains(name))
        }

        /// In a list or a drawing, whatever is selected goes: files, messages, slides.
        var removes: Bool { ["delete", "backspace", "forwarddelete"].contains(name) }

        /// Opens and selects nothing that the next key would have to wait for.
        var isPlain: Bool { CGEventFlags(rawValue: flags).isSubset(of: .maskNumericPad) }

        /// Moves the cursor or selects, and never opens anything, so the next key can queue up behind it.
        var staysPut: Bool {
            ["up", "down", "left", "right", "home", "end", "pageup", "pagedown"].contains(name) || (CGEventFlags(rawValue: flags) == .maskCommand && ["a", "c"].contains(name))
        }

        /// What the shortcut does to selected words, in every app that has such words.
        var style: String? { CGEventFlags(rawValue: flags) == .maskCommand ? ["b": "bold", "i": "italic", "u": "underline"][name] : nil }
    }

    private static let named: [String: Int] = [
        "return": kVK_Return, "enter": kVK_Return, "tab": kVK_Tab, "escape": kVK_Escape, "esc": kVK_Escape, "space": kVK_Space,
        "delete": kVK_Delete, "backspace": kVK_Delete, "forwarddelete": kVK_ForwardDelete, "up": kVK_UpArrow, "down": kVK_DownArrow,
        "left": kVK_LeftArrow, "right": kVK_RightArrow, "home": kVK_Home, "end": kVK_End, "pageup": kVK_PageUp, "pagedown": kVK_PageDown,
        "f1": kVK_F1, "f2": kVK_F2, "f3": kVK_F3, "f4": kVK_F4, "f5": kVK_F5, "f6": kVK_F6, "f7": kVK_F7, "f8": kVK_F8, "f9": kVK_F9, "f10": kVK_F10,
        "f11": kVK_F11, "f12": kVK_F12,
    ].merging(numberPad) { key, _ in key }
    private static let numberPad = Dictionary(uniqueKeysWithValues: [
        kVK_ANSI_Keypad0, kVK_ANSI_Keypad1, kVK_ANSI_Keypad2, kVK_ANSI_Keypad3, kVK_ANSI_Keypad4, kVK_ANSI_Keypad5, kVK_ANSI_Keypad6, kVK_ANSI_Keypad7,
        kVK_ANSI_Keypad8, kVK_ANSI_Keypad9,
    ].enumerated().map { ("numpad\($0)", $1) })
    private static let signs = [
        "period": ".", "dot": ".", "comma": ",", "slash": "/", "backslash": "\\", "semicolon": ";", "quote": "'", "apostrophe": "'", "minus": "-", "hyphen": "-",
        "plus": "=", "equals": "=", "equal": "=", "backtick": "`", "grave": "`",
    ]
    private static let modifiers: [String: CGEventFlags] = [
        "cmd": .maskCommand, "command": .maskCommand, "⌘": .maskCommand, "shift": .maskShift, "⇧": .maskShift,
        "option": .maskAlternate, "alt": .maskAlternate, "opt": .maskAlternate, "⌥": .maskAlternate, "ctrl": .maskControl, "control": .maskControl, "⌃": .maskControl,
    ]

    /// "Return", "cmd+shift+s", "F3", and "7" for apps that take plain keys as commands.
    static func parse(_ text: String) -> Press? {
        let text = text.lowercased().trimmingCharacters(in: .whitespaces)
        var parts = text.split(whereSeparator: { "+- ".contains($0) }).map(String.init)
        // "cmd++" zooms in, and so does the key it shares.
        if let sign = text.last, "+-".contains(sign) { parts.append(sign == "+" ? "=" : "-") }
        guard var key = parts.popLast() else { return nil }
        if key == "arrow", let direction = parts.popLast() { key = direction }
        if ["page", "forward", "numpad"].contains(parts.last) { key = (parts.popLast() ?? "") + key }
        if ["num", "keypad"].contains(parts.last), key.count == 1 { (key, _) = ("numpad" + key, parts.popLast()) }
        key = signs[key] ?? key
        var flags: CGEventFlags = []
        for part in parts {
            guard let flag = modifiers[part] else { return nil }
            flags.insert(flag)
        }
        guard named[key] != nil || key.count == 1 else { return nil }
        if numberPad[key] != nil { flags.insert(.maskNumericPad) }
        return Press(name: key, flags: flags.rawValue)
    }

    /// Nil when one of them can't be held.
    static func flags(_ held: [String]) -> CGEventFlags? {
        var flags: CGEventFlags = []
        for name in held {
            guard let flag = modifiers[name.lowercased()] else { return nil }
            flags.insert(flag)
        }
        return flags
    }

    static func names(_ flags: CGEventFlags) -> String {
        ["cmd", "shift", "option", "ctrl"].filter { modifiers[$0].map(flags.contains) == true }.joined(separator: "+")
    }

    /// "cmd+= 10 times", which models write rather than the same line ten times.
    static func presses(_ text: String) -> [String]? {
        if parse(text) != nil { return [text] }
        guard let match = text.wholeMatch(of: #/(?i)(.+?)\s+(?:[x×]\s*([0-9]{1,3})|([0-9]{1,3})\s*(?:times|x|×))/#), parse(String(match.1)) != nil,
              let count = Int(match.2 ?? match.3 ?? ""), (1...500).contains(count) else { return nil }
        return Array(repeating: String(match.1), count: count)
    }

    static func send(_ press: Press, to pid: pid_t, isAnywhere: Bool = false) -> Bool {
        guard mayType(to: pid, press), let (code, extra) = key(for: press.name),
              let source = CGEventSource(stateID: .privateState),
              let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
              let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false) else { return false }
        for event in [down, up] { event.flags = CGEventFlags(rawValue: press.flags).union(extra) }
        if isAnywhere { for event in [down, up] { event.post(tap: .cgSessionEventTap) } } else { post([down, up], to: pid) }
        return true
    }

    /// Held as a person holds it: down, then over and over while it is down.
    static func hold(_ press: Press, for seconds: Double, in pid: pid_t, mayContinue: () async throws -> Void) async throws -> Bool {
        guard mayType(to: pid, press), let (code, extra) = key(for: press.name), let source = CGEventSource(stateID: .privateState) else { return false }
        func send(isDown: Bool, isRepeat: Bool = false) {
            guard let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: isDown) else { return }
            event.flags = CGEventFlags(rawValue: press.flags).union(extra)
            if isRepeat { event.setIntegerValueField(.keyboardEventAutorepeat, value: 1) }
            // macOS drops the repeats of a key posted to one app.
            event.post(tap: .cgSessionEventTap)
        }
        let deadline = ContinuousClock.now + .seconds(min(max(seconds, 0.05), 60))
        send(isDown: true)
        // Never left held down, even if the task is cancelled here.
        defer { send(isDown: false) }
        try? await Task.sleep(for: .milliseconds(min(250, Int(seconds * 1000))))
        while ContinuousClock.now < deadline, !Task.isCancelled, mayType(to: pid, press) {
            try await mayContinue()
            send(isDown: true, isRepeat: true)
            try? await Task.sleep(for: .milliseconds(33))
        }
        return true
    }

    static func post(_ events: [CGEvent], to pid: pid_t) {
        let isInPanel = isInPanel(pid)
        if isInPanel { PerfMark.mark("keys.panel") }
        for event in events { if isInPanel { event.post(tap: .cgSessionEventTap) } else { event.postToPid(pid) } }
    }

    /// A process of macOS runs the Open and Save panels, so keys sent to the app that shows one never reach it. Its cursor is in a window
    /// that the app doesn't count as its own.
    private static func isInPanel(_ pid: pid_t) -> Bool {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.05)
        guard let front = AXQuery.frontWindow(app) else { return false }
        if PanelItem.isPanel(front) { return true }
        guard let focused = AXQuery.element(app, kAXFocusedUIElementAttribute).flatMap(AXQuery.windowID), let window = AXQuery.windowID(front) else { return false }
        return focused != window
    }

    /// Where typing goes in an editor that draws its own text. A list or a button would take each letter as a command.
    private static let canvases: Set<String> = [kAXSplitGroupRole, kAXGroupRole, kAXScrollAreaRole, kAXUnknownRole, kAXLayoutAreaRole, kAXWindowRole, "AXTextArea"]
    /// What apps give when they won't say that the cursor is in a name being edited.
    static let vague: Set<String> = ["AXApplication", kAXStaticTextRole]
    private static let maxLength = 40_000

    /// The cursor is where an editor draws its own cells or text. A bare window can still be getting its document ready.
    static func isInCanvas(_ pid: pid_t) -> Bool {
        [kAXSplitGroupRole, kAXGroupRole, kAXScrollAreaRole, kAXLayoutAreaRole].contains(cursorRole(pid) ?? "")
    }

    /// Letters typed in a list go to the row that begins with them.
    static func isInList(_ pid: pid_t) -> Bool { [kAXOutlineRole, kAXTableRole, kAXListRole, kAXBrowserRole].contains(cursorRole(pid) ?? "") }

    /// False when nothing was sent. `isAimed` when something was clicked to take the text: a dial takes digits without ever showing a cursor,
    /// and some apps say that they have the cursor themselves while a name in them is being edited. `isInField` when the caller has found the
    /// box and knows that it holds no secret.
    static func type(_ text: String, to pid: pid_t, bundleID: String, isAimed: Bool = false, isInField: Bool = false) async throws -> Bool {
        let text = CursorText.typable(text)
        guard mayType(to: pid), (1...maxLength).contains(text.count), let source = CGEventSource(stateID: .privateState) else { return false }
        guard isInField || NativeDocumentInput.terminals.contains(bundleID) || canvases.contains(cursorRole(pid) ?? "") || !isAnswering(pid) || (isAimed && (cursorRole(pid).map(vague.contains) == true || text.wholeMatch(of: #/[0-9:., \n\t]{1,12}/#) != nil || (isInList(pid) && text.count <= 60 && !text.contains(where: \.isNewline)))) else { return false }
        for character in text {
            try Task.checkCancellation()
            guard mayType(to: pid) else { throw ScreenError.targetMismatch }
            // In a spreadsheet these move to the next cell, which only the real keys do.
            if let key = ["\n": "return", "\t": "tab"][character] {
                _ = send(Press(name: key, flags: 0), to: pid)
                try await Task.sleep(for: .milliseconds(30))
                continue
            }
            let units = Array(String(character).utf16)
            for isDown in [true, false] {
                guard let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: isDown) else { continue }
                event.flags = []
                event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                event.postToPid(pid)
            }
            try await Task.sleep(for: .milliseconds(2))
        }
        return true
    }

    /// False while an app is too busy to say anything, as when it opens its first document.
    static func isAnswering(_ pid: pid_t) -> Bool {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        var role: CFTypeRef?
        let isAnswering = AXUIElementCopyAttributeValue(app, kAXRoleAttribute as CFString, &role) != .cannotComplete
        if isAnswering { _ = stuck.withLock { $0.remove(pid) } }
        return isAnswering
    }

    private static let stuck = OSAllocatedUnfairLock(initialState: Set<pid_t>())

    /// How long to wait for a busy app. One that has already used all of that up is probably stuck, so it gets a second from then on.
    static func patience(_ pid: pid_t?, _ usual: Duration) -> Duration {
        guard let pid else { return usual }
        return stuck.withLock { $0.contains(pid) } ? min(usual, .seconds(1)) : usual
    }

    static func gaveUp(on pid: pid_t) { _ = stuck.withLock { $0.insert(pid) } }

    /// An app that has just opened a document can stop for seconds. What it shows until then is from before.
    /// Unless it has drawn something since the last step and then come to rest: a sheet can show the result and still be busy for seconds.
    static func awaken(_ pid: pid_t, within limit: Duration = .seconds(8), orDrawnSince acted: ContinuousClock.Instant? = nil) async {
        let deadline = ContinuousClock.now + patience(pid, limit)
        while !isAnswering(pid) {
            guard ContinuousClock.now < deadline else { return gaveUp(on: pid) }
            if let acted, let drawn = WindowFeed.lastDrawn(pid), drawn > acted, drawn.duration(to: .now) > .milliseconds(300) { return }
            guard (try? await Task.sleep(for: .milliseconds(40))) != nil else { return }
        }
    }

    /// An app can go silent for 20 seconds while it still takes keys and shows what they did. One that draws all of itself never says where
    /// its cursor is, so there is nothing to wait for. Any other has to have come to rest, since its names say more than its picture.
    static func worksInSilence(_ pid: pid_t, since acted: ContinuousClock.Instant?, in bundleID: String?) -> Bool {
        guard let drawn = WindowFeed.lastDrawn(pid) else { return false }
        if WindowEyes.isBlind(bundleID) { return acted.map { drawn > $0 } ?? true }
        // What a step did is often drawn just before it is written down as done.
        return acted.map { drawn > $0 - .milliseconds(300) } == true && drawn.duration(to: .now) > .milliseconds(300)
    }

    static func cursorRole(_ pid: pid_t) -> String? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        return AXQuery.element(app, kAXFocusedUIElementAttribute).flatMap { AXQuery.string($0, kAXRoleAttribute) }
    }

    /// Tab, Return and shortcuts do no harm in a password box. Letters are for the user to type.
    private static func mayType(to pid: pid_t, _ press: Press? = nil) -> Bool {
        CGPreflightPostEventAccess() && NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
            && (press.map { $0.name.count > 1 || !$0.isPlain } == true || !isInPassword(pid))
    }

    static func isInPassword(_ pid: pid_t) -> Bool {
        // Some apps switch this on for good, a terminal's Secure Keyboard Entry for one, so it only says that a password box is possible.
        guard IsSecureEventInputEnabled() else { return false }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        guard let field = AXQuery.element(app, kAXFocusedUIElementAttribute) else { return !isAnswering(pid) }
        return AXQuery.isSecure(role: AXQuery.string(field, kAXRoleAttribute), subrole: AXQuery.string(field, kAXSubroleAttribute))
    }

    /// Letters sit on different keys in different layouts, and some signs, like ">", share a key that needs Shift.
    static func key(for name: String) -> (CGKeyCode, CGEventFlags)? {
        if let code = named[name] { return (CGKeyCode(code), []) }
        if let layout = layout.withLock(\.self) { return layout[name] }
        return Thread.isMainThread ? MainActor.assumeIsolated { readLayout()[name] } : DispatchQueue.main.sync { readLayout()[name] }
    }

    private static let layout = OSAllocatedUnfairLock(initialState: [String: (CGKeyCode, CGEventFlags)]?.none)

    /// Which key types what. macOS ends an app that asks for it anywhere but on the main thread.
    @MainActor @discardableResult static func readLayout() -> [String: (CGKeyCode, CGEventFlags)] {
        _ = layoutChanges
        var found: [String: (CGKeyCode, CGEventFlags)] = [:]
        for flags in [CGEventFlags(), .maskShift] {
            for code in 0..<CGKeyCode(51) {
                guard let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true) else { continue }
                event.flags = flags
                if let name = NSEvent(cgEvent: event)?.characters?.lowercased(), !name.isEmpty, found[name] == nil { found[name] = (code, flags) }
            }
        }
        layout.withLock { [found] in $0 = found }
        return found
    }

    @MainActor private static let layoutChanges = DistributedNotificationCenter.default().addObserver(
        forName: Notification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String), object: nil, queue: .main
    ) { _ in MainActor.assumeIsolated { _ = readLayout() } }
}
