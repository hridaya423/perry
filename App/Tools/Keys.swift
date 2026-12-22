import AppKit
import Carbon.HIToolbox

/// Keys sent straight to one app. Nothing is sent while a password is being typed anywhere.
enum Keys {
    struct Press: Equatable, Sendable {
        let name: String
        let flags: UInt64
    }

    private static let named: [String: Int] = [
        "return": kVK_Return, "enter": kVK_Return, "tab": kVK_Tab, "escape": kVK_Escape, "esc": kVK_Escape, "space": kVK_Space,
        "delete": kVK_Delete, "backspace": kVK_Delete, "forwarddelete": kVK_ForwardDelete, "up": kVK_UpArrow, "down": kVK_DownArrow,
        "left": kVK_LeftArrow, "right": kVK_RightArrow, "home": kVK_Home, "end": kVK_End, "pageup": kVK_PageUp, "pagedown": kVK_PageDown,
    ]
    private static let modifiers: [String: CGEventFlags] = [
        "cmd": .maskCommand, "command": .maskCommand, "⌘": .maskCommand, "shift": .maskShift, "⇧": .maskShift,
        "option": .maskAlternate, "alt": .maskAlternate, "opt": .maskAlternate, "⌥": .maskAlternate, "ctrl": .maskControl, "control": .maskControl, "⌃": .maskControl,
    ]

    /// "Return", "cmd+shift+s". A lone letter is text, not a key.
    static func parse(_ text: String) -> Press? {
        var parts = text.lowercased().split(whereSeparator: { "+- ".contains($0) }).map(String.init)
        guard var key = parts.popLast() else { return nil }
        if key == "arrow", let direction = parts.popLast() { key = direction }
        if ["page", "forward"].contains(parts.last) { key = (parts.popLast() ?? "") + key }
        var flags: CGEventFlags = []
        for part in parts {
            guard let flag = modifiers[part] else { return nil }
            flags.insert(flag)
        }
        guard named[key] != nil || (key.count == 1 && !flags.subtracting(.maskShift).isEmpty) else { return nil }
        return Press(name: key, flags: flags.rawValue)
    }

    static func send(_ press: Press, to pid: pid_t) -> Bool {
        guard mayType(to: pid), let code = named[press.name].map(CGKeyCode.init) ?? code(for: press.name),
              let source = CGEventSource(stateID: .privateState),
              let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
              let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false) else { return false }
        for event in [down, up] {
            event.flags = CGEventFlags(rawValue: press.flags)
            event.postToPid(pid)
        }
        return true
    }

    /// Where typing goes in an editor that draws its own text. A list or a button would take each letter as a command.
    private static let canvases: Set<String> = [kAXSplitGroupRole, kAXGroupRole, kAXScrollAreaRole, kAXUnknownRole, kAXLayoutAreaRole, kAXWindowRole]
    private static let maxLength = 200

    /// False when nothing was sent.
    static func type(_ text: String, to pid: pid_t, bundleID: String) async throws -> Bool {
        guard mayType(to: pid), !NativeDocumentInput.terminals.contains(bundleID), (1...maxLength).contains(text.count),
              !text.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains), let source = CGEventSource(stateID: .privateState) else { return false }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        guard let focus = AXQuery.element(app, kAXFocusedUIElementAttribute), canvases.contains(AXQuery.string(focus, kAXRoleAttribute) ?? "") else { return false }
        for character in text {
            try Task.checkCancellation()
            guard mayType(to: pid) else { throw ScreenDriverError.targetMismatch }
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

    private static func mayType(to pid: pid_t) -> Bool {
        CGPreflightPostEventAccess() && !IsSecureEventInputEnabled() && NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
    }

    /// Letters sit on different keys in different layouts.
    private static func code(for character: String) -> CGKeyCode? {
        (0..<CGKeyCode(50)).first { code in
            CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true).flatMap(NSEvent.init(cgEvent:))?.charactersIgnoringModifiers?.lowercased() == character
        }
    }
}
