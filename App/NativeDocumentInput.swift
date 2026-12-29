import AppKit
import Carbon.HIToolbox
import PerryBrain

/// Puts words where the cursor is and proves that they landed.
enum NativeDocumentInput {
    struct Unconfirmed: ToolEffectError, LocalizedError {
        let needsReconciliation = true
        var errorDescription: String? { "I couldn’t confirm the text in the original editor. Check the document before trying again." }
    }

    static let terminals: Set<String> = ["com.apple.Terminal", "com.googlecode.iterm2", "com.mitchellh.ghostty", "dev.warp.Warp-Stable"]
    private static let limit: Duration = .milliseconds(300)
    static let maxCompared = 65_536
    static let secureFieldNeedsTheUser = ScreenError.toolRejected("I can’t enter text in a password field. Type it yourself, then continue.")

    private static func focus(_ app: AXUIElement) -> (window: AXUIElement, field: AXUIElement)? {
        if let values = AXQuery.batch(app, [kAXFocusedWindowAttribute, kAXFocusedUIElementAttribute]),
           let window = AXQuery.element(values[0]), let field = AXQuery.element(values[1]) { return (window, field) }
        // WebKit can expose a remote focused element only on the individual query.
        guard let window = AXQuery.frontWindow(app),
              let field = AXQuery.element(app, kAXFocusedUIElementAttribute) else { return nil }
        return (window, field)
    }

    /// The keys that write these pieces, or nil when one of them doesn't fit in a key. A piece that is only a line break can be sent as Shift and Return.
    static func events(_ pieces: [String], pressingReturn: Bool) -> [CGEvent]? {
        guard let source = CGEventSource(stateID: .privateState) else { return nil }
        var events: [CGEvent] = []
        for piece in pieces {
            let units = Array(piece.utf16), isReturn = pressingReturn && piece == "\n"
            for isDown in [true, false] {
                guard let event = CGEvent(keyboardEventSource: source, virtualKey: isReturn ? CGKeyCode(kVK_Return) : 0, keyDown: isDown) else { return nil }
                event.flags = isReturn ? .maskShift : []
                if !isReturn { event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units) }
                if units.count > 64 {
                    var length = 0
                    var encoded = [UniChar](repeating: 0, count: units.count)
                    event.keyboardGetUnicodeString(maxStringLength: encoded.count, actualStringLength: &length, unicodeString: &encoded)
                    guard length == units.count, encoded == units else { return nil }
                }
                events.append(event)
            }
        }
        return events
    }

    /// False when nothing was sent, because the cursor isn't in an editor that says what it holds.
    static func insert(_ insertion: String, into target: ScreenWindowTarget, focus destination: CursorText.Focus? = nil, verbatim: Bool = false) async throws -> Bool {
        try Task.checkCancellation()
        guard target.isOnScreen, !insertion.isEmpty else { return false }
        PerfMark.write("editor.insert.begin")
        let app = AXUIElementCreateApplication(target.processID)
        AXUIElementSetMessagingTimeout(app, 0.2)
        func focus() -> (window: AXUIElement, field: AXUIElement)? { Self.focus(app) }

        guard let running = NSRunningApplication(processIdentifier: target.processID),
              !running.isTerminated, running.bundleIdentifier == target.bundleID,
              let (window, field) = focus(),
              AXQuery.windowID(window) == target.windowID else { return false }

        let windowNames = [kAXTitleAttribute, kAXDocumentAttribute, kAXMinimizedAttribute, "AXModal", kAXChildrenAttribute]
        guard let info = AXQuery.batch(window, windowNames), (info[0] as? String ?? "") == target.title,
              info[2] as? Bool != true, info[3] as? Bool != true,
              let children = info[4] as? [AXUIElement] else { return false }

        let path = info[1] as? String
        let fieldNames = [kAXRoleAttribute, kAXSubroleAttribute, kAXWindowAttribute, kAXSelectedTextRangeAttribute,
                          kAXEnabledAttribute, kAXIdentifierAttribute]
        guard let attributes = AXQuery.batch(field, fieldNames) else { return false }
        let role = attributes[0] as? String
        let subrole = attributes[1] as? String
        if AXQuery.isSecure(role: role, subrole: subrole) { throw secureFieldNeedsTheUser }
        guard insertion.utf16.count <= NativeInputPlan.limit, role == kAXTextAreaRole || ![kAXTitleAttribute, kAXDescriptionAttribute, kAXPlaceholderValueAttribute].contains(where: { AXQuery.string(field, $0).map(PreparedText.isPassword) == true }) else { return false }

        guard !children.contains(where: { AXQuery.string($0, kAXRoleAttribute) == kAXSheetRole }) else { return false }

        var editable = DarwinBoolean(false)
        guard [kAXTextAreaRole, kAXTextFieldRole, kAXComboBoxRole].contains(role),
              (subrole ?? "").isEmpty || subrole == "AXSearchField",
              (attributes[4] as? Bool) != false,
              !(attributes[5] as? String ?? "").localizedCaseInsensitiveContains("terminal"),
              !terminals.contains(target.bundleID),
              CursorText.isFloating(field, over: app) || AXQuery.element(attributes[2]).map({ CFEqual($0, window) }) == true || CursorText.isInSheet(field, window),
              AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute as CFString, &editable) == .success,
              editable.boolValue,
              let before = AXQuery.words(field), before.utf8.count <= maxCompared else { return false }

        guard role == kAXTextAreaRole || !insertion.contains(where: { $0 == "\n" || $0 == "\t" }),
              let selection = NativeInputPlan.range(attributes[3]),
              let range = Range(selection, in: before), NSRange(range, in: before) == selection else { return false }
        let direct = (subrole ?? "").isEmpty && role != kAXComboBoxRole && !CursorText.isInPage(field) && !CursorText.dropsLineBreaks(field)
        let pressesReturn = !direct && insertion.contains("\n") && CursorText.dropsLineBreaks(field)
        let keys = direct ? nil : events(pressesReturn ? CursorText.Cursor.keys(insertion) : [insertion], pressingReturn: pressesReturn)
        guard direct || (keys != nil && CGPreflightPostEventAccess()) else { return false }
        let expected = before.replacingCharacters(in: range, with: insertion)
        // Subscribe before writing, so a value change that lands before the first read still wakes the wait.
        let changes = AXAppChangeMonitor()
        let isSubscribed = changes.arm(pid: target.processID, notifications: [kAXValueChangedNotification]) != nil
        defer { DispatchQueue.global(qos: .utility).async { changes.release() } }
        func stillFocused() -> Bool {
            guard !running.isTerminated, let current = focus(), CFEqual(current.field, field), CFEqual(current.window, window),
                  AXQuery.raw(app, kAXFrontmostAttribute) as? Bool == true,
                  let live = AXQuery.batch(field, [kAXRoleAttribute, kAXSubroleAttribute, kAXEnabledAttribute]),
                  live[0] as? String == role, live[1] as? String == subrole, live[2] as? Bool != false else { return false }
            return AXQuery.string(window, kAXDocumentAttribute) == path
        }
        try await ToolContext.current?.checkContinuation()
        guard let identity = AXQuery.batch(window, [kAXTitleAttribute, kAXMinimizedAttribute, "AXModal"]),
              (identity[0] as? String ?? "") == target.title, identity[1] as? Bool != true, identity[2] as? Bool != true,
              destination?.stillMatches() != false, stillFocused(), let text = AXQuery.words(field), text.utf8.elementsEqual(before.utf8),
              AXQuery.raw(field, kAXSelectedTextRangeAttribute).flatMap(NativeInputPlan.range) == selection else {
            throw ScreenError.targetMismatch
        }
        guard !expected.utf8.elementsEqual(before.utf8) else { return true }
        try ToolContext.requireDispatch()
        let mark = changes.changeCount
        PerfMark.write("editor.insert.dispatch")
        if let keys {
            Keys.post(keys, to: target.processID)
        } else {
            let result = InputDispatch.set(field, kAXSelectedTextAttribute as CFString, insertion as CFString)
            guard result == .success || result == .cannotComplete else { throw Unconfirmed() }
        }
        func verified() -> Bool {
            guard stillFocused(), let now = AXQuery.words(field) else { return false }
            return verbatim ? now.utf8.elementsEqual(expected.utf8) : NativeInputPlan.matches(now, expected)
        }
        if !direct || !verified() {
            let landed = try await SettleWait.until(
                signals: isSubscribed ? changes : nil, after: mark, limit: limit, early: .milliseconds(6), late: .milliseconds(16),
                check: verified
            )
            if !landed {
                await Keys.awaken(target.processID)
                let settled = try await SettleWait.until(signals: isSubscribed ? changes : nil, after: changes.changeCount,
                                                       limit: limit, early: .milliseconds(6), late: .milliseconds(16), check: verified)
                guard settled else { throw Unconfirmed() }
            }
        }
        PerfMark.write("editor.insert.verified")
        return true
    }
}

/// A source of "something changed" wakes. A wake only says to look again.
protocol ChangeSignal: AnyObject, Sendable {
    var changeMark: Int { get }
    func wait(after mark: Int, within: Duration) async -> Bool
}

extension AXAppChangeMonitor: ChangeSignal {
    var changeMark: Int { changeCount }
}

enum SettleWait {
    /// The pause before the next read after `elapsed`: doubling from `delay` up to `early`, and up to `late` once the
    /// editor has had `slowAfter`. A busy editor then sees fewer reads while it is already slow to publish.
    static func nextDelay(
        after delay: Duration, elapsed: Duration, early: Duration, late: Duration,
        slowAfter: Duration = .milliseconds(50)
    ) -> Duration {
        min(delay * 2, elapsed < slowAfter ? early : late)
    }

    /// Waits until `check` holds, reading only after a wake or a short pause, never before the first one: right after
    /// sending, the editor has not changed yet and that read could only cost a round trip. `mark` must be taken before
    /// sending, so a change that lands first still ends the wait. Without `signals` it polls on the same schedule.
    /// Returns false when `limit` runs out, and throws on cancellation.
    static func until(
        signals: (any ChangeSignal)?, after mark: Int, limit: Duration,
        early: Duration, late: Duration, check: () throws -> Bool
    ) async throws -> Bool {
        let start = ContinuousClock.now
        let deadline = start.advanced(by: limit)
        var delay = Duration.milliseconds(1)
        var seen = mark
        while true {
            try Task.checkCancellation()
            if let signals { _ = await signals.wait(after: seen, within: delay) } else { try await Task.sleep(for: delay) }
            try Task.checkCancellation()
            // Taken before the read, so a change that lands during it wakes the next wait.
            let next = signals?.changeMark ?? seen
            let ready = try check()
            try Task.checkCancellation()
            if ready { return true }
            guard ContinuousClock.now < deadline else { return false }
            seen = next
            delay = nextDelay(after: delay, elapsed: start.duration(to: .now), early: early, late: late)
        }
    }
}

enum NativeInputPlan {
    static let limit = ProcessInfo.processInfo.environment["PERRY_NATIVE_INPUT_BULK"] == "0" ? 64 : 1024

    static func matches(_ actual: String, _ expected: String) -> Bool {
        if actual.utf8.elementsEqual(expected.utf8) { return true }
        // Editors may substitute typographic quotes and dashes, but a similar length is never evidence.
        func plain(_ text: String) -> String {
            text.replacingOccurrences(of: "“", with: "\"").replacingOccurrences(of: "”", with: "\"")
                .replacingOccurrences(of: "‘", with: "'").replacingOccurrences(of: "’", with: "'")
                .replacingOccurrences(of: "—", with: "--").replacingOccurrences(of: "…", with: "...")
                .replacingOccurrences(of: "\r\n", with: "\n")
        }
        return plain(actual) == plain(expected)
    }

    static func range(_ raw: Any) -> NSRange? {
        let reference = raw as CFTypeRef
        var range = CFRange()
        guard CFGetTypeID(reference) == AXValueGetTypeID(),
              AXValueGetValue(reference as! AXValue, .cfRange, &range),
              range.location >= 0, range.length >= 0 else { return nil }
        return NSRange(location: range.location, length: range.length)
    }
}
