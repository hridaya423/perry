import AppKit
import os
import PerryBrain
import PerryCore

/// Text at the cursor: a document, a note, a script. These have no name to find them by, and a new one is ready to type in as
/// soon as it opens.
enum CursorText {
    static let maxShownBytes = 2000

    /// What the document the cursor is in says. Nil when the cursor is anywhere else.
    static func document(_ pid: pid_t?) -> String? {
        guard let pid, let field = field(pid), let values = AXQuery.batch(field, [kAXRoleAttribute, kAXValueAttribute]),
              values[0] as? String == kAXTextAreaRole else { return nil }
        return values[1] as? String
    }

    /// Where the cursor was at one moment.
    struct Place: @unchecked Sendable {
        private let element: AXUIElement?

        init(_ pid: pid_t?) { element = pid.flatMap(CursorText.field) }

        /// It has moved into a box since then.
        func hasLeft(forBoxIn pid: pid_t?) -> Bool {
            guard CursorText.isInField(pid), let now = pid.flatMap(CursorText.field) else { return false }
            return element.map { !CFEqual($0, now) } ?? true
        }
    }

    static func isInField(_ pid: pid_t?) -> Bool {
        guard let pid, let field = field(pid) else { return false }
        return [kAXTextFieldRole, kAXComboBoxRole].contains(AXQuery.string(field, kAXRoleAttribute))
    }

    /// A box that belongs to no window, such as the one a file's name is edited in.
    static func isFloating(_ field: AXUIElement, over app: AXUIElement) -> Bool {
        AXQuery.element(app, kAXFocusedWindowAttribute) == nil && AXQuery.element(field, kAXParentAttribute).map { CFEqual($0, app) } == true
    }

    /// The controls of a sheet name the window behind it as theirs.
    static func isInSheet(_ field: AXUIElement, _ window: AXUIElement) -> Bool {
        guard AXQuery.string(window, kAXRoleAttribute) == kAXSheetRole || AXQuery.string(window, kAXSubroleAttribute) == kAXDialogSubrole else { return false }
        return sequence(first: field) { AXQuery.element($0, kAXParentAttribute) }.prefix(25).contains { CFEqual($0, window) }
    }

    /// What the box says while a name is edited in place.
    static func floating(_ pid: pid_t?) -> String? {
        guard let pid, let field = field(pid), isFloating(field, over: AXUIElementCreateApplication(pid)), isInField(pid) else { return nil }
        return AXQuery.string(field, kAXValueAttribute) ?? ""
    }

    /// The words selected in that document, which typing would replace.
    static func selection(_ pid: pid_t?) -> String? {
        guard let pid, let field = field(pid), AXQuery.string(field, kAXRoleAttribute) == kAXTextAreaRole else { return nil }
        return AXQuery.string(field, kAXSelectedTextAttribute)
    }

    /// The cursor in a document that has already taken some words, for writing more there without reading the whole document every time.
    /// It holds on to the document itself, because a new one gets its name from its first line.
    struct Cursor: @unchecked Sendable {
        /// Saving a new document can hold an app up for seconds.
        private static let patience: Duration = .seconds(15)
        private static let lost: Duration = .milliseconds(700)
        /// Small corrections by the editor move the cursor a little.
        private static let slack = 8

        private let pid: pid_t
        private let field: AXUIElement
        private let place = OSAllocatedUnfairLock(initialState: 0)

        init?(_ pid: pid_t) {
            guard let field = CursorText.field(pid) else { return nil }
            (self.pid, self.field) = (pid, field)
            guard let at = location else { return nil }
            place.withLock { $0 = at }
        }

        private var location: Int? {
            guard let values = AXQuery.batch(field, [kAXSelectedTextRangeAttribute]), let selected = CursorText.range(values[0]) else { return nil }
            // A word the editor suggests is selected after the cursor until the next one replaces it.
            return selected.location
        }

        /// A key that begins with a line break can be taken for Return alone, and the words after it are lost.
        static func keys(_ text: String) -> [String] {
            text.split(separator: "\n", omittingEmptySubsequences: false).reduce(into: [String]()) { keys, line in
                if !keys.isEmpty { keys.append("\n") }
                keys.append(String(line))
            }.filter { !$0.isEmpty }
        }

        private var length: Int? { AXQuery.batch(field, [kAXNumberOfCharactersAttribute])?.first as? Int }

        private func now() async throws -> Int {
            let deadline = ContinuousClock.now + Self.patience
            while ContinuousClock.now < deadline {
                try Task.checkCancellation()
                if let location { return location }
                try await Task.sleep(for: .milliseconds(20))
            }
            throw ScreenDriverError.targetMismatch
        }

        func write(_ text: String) async throws {
            var rest = Substring(text)
            while !rest.isEmpty {
                var piece = ""
                while let next = rest.first, piece.utf16.count + next.utf16.count <= NativeInputPlan.limit {
                    piece.append(next)
                    rest = rest.dropFirst()
                }
                let count = piece.utf16.count, keys = Self.keys(piece)
                guard count > 0 else { throw ScreenDriverError.targetMismatch }
                let start = try await now()
                guard abs(start - place.withLock { $0 }) <= Self.slack, await isFocused() else { throw ScreenDriverError.targetMismatch }
                guard let source = CGEventSource(stateID: .privateState) else { throw ScreenDriverError.targetMismatch }
                func send() throws {
                    for units in keys.map({ Array($0.utf16) }) {
                        for isDown in [true, false] {
                            guard let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: isDown) else { throw ScreenDriverError.targetMismatch }
                            event.flags = []
                            event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                            event.postToPid(pid)
                        }
                    }
                }
                let length = self.length, sent = ContinuousClock.now, deadline = sent + Self.patience
                try send()
                var delay = Duration.milliseconds(1), at = start, isSentAgain = false
                while at < start + count - max(count / 10, Self.slack) || at == start {
                    guard ContinuousClock.now < deadline else {
                        PerfMark.write("cursor.stuck.\(start).\(count).\(at).\(length ?? -1).\(self.length ?? -1)")
                        throw ScreenDriverError.toolRejected("The app stopped taking them.")
                    }
                    // Keys can get lost while an app saves. It answers again, and nothing has changed in it since.
                    if !isSentAgain, sent.duration(to: .now) > Self.lost, location == start, let length, self.length == length {
                        PerfMark.write("cursor.sent_again.\(count)")
                        isSentAgain = true
                        try send()
                    }
                    try await Task.sleep(for: delay)
                    delay = min(delay * 2, .milliseconds(16))
                    at = location ?? at
                }
                place.withLock { $0 = at }
            }
        }

        private func isFocused() async -> Bool {
            for _ in 0..<50 {
                if let now = CursorText.field(pid) { return CFEqual(now, field) }
                try? await Task.sleep(for: .milliseconds(20))
            }
            return false
        }

        /// Whether the document holds these words, whatever the editor made of the quotes and dashes.
        func shows(_ text: String) -> Bool {
            guard let value = AXQuery.string(field, kAXValueAttribute) else { return false }
            let words = WindowEyes.Writing.bare(text), document = WindowEyes.Writing.bare(value)
            return document.contains(words) || document.count >= words.count && document.contains(words.prefix(60)) && document.contains(words.suffix(60))
        }
    }

    static let styles: Set<String> = ["bold", "italic", "italics", "underline", "strikethrough", "bigger", "smaller"]

    /// Selects what Perry has written there, when nothing is selected: all of it if that is all there is, or else the last of it.
    static func select(_ written: [String], _ pid: pid_t) -> Bool {
        guard let field = field(pid), let values = AXQuery.batch(field, [kAXRoleAttribute, kAXValueAttribute, kAXSelectedTextRangeAttribute]),
              values[0] as? String == kAXTextAreaRole, let text = values[1] as? String, let selected = range(values[2]), selected.length == 0,
              let wanted = Self.written(written, in: text) else { return false }
        return select(wanted, in: field)
    }

    static func written(_ written: [String], in text: String) -> CFRange? {
        func bare(_ text: String) -> String { text.filter { !$0.isWhitespace } }
        guard let last = written.last, !bare(last).isEmpty else { return nil }
        if bare(written.joined()) == bare(text) { return CFRange(location: 0, length: text.utf16.count) }
        let found = (text as NSString).range(of: last, options: .backwards)
        return found.location == NSNotFound ? nil : CFRange(location: found.location, length: found.length)
    }

    /// Leaves the cursor after the words, so what is typed next doesn't replace them.
    static func deselect(_ pid: pid_t) {
        guard let field = field(pid), let value = AXQuery.raw(field, kAXSelectedTextRangeAttribute), let selected = range(value) else { return }
        _ = select(CFRange(location: selected.location + selected.length, length: 0), in: field)
    }

    private static func select(_ range: CFRange, in field: AXUIElement) -> Bool {
        var range = range
        guard let value = AXValueCreate(.cfRange, &range) else { return false }
        return AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, value) == .success
    }

    private static func range(_ value: Any) -> CFRange? {
        let value = value as CFTypeRef
        var range = CFRange()
        guard CFGetTypeID(value) == AXValueGetTypeID(), AXValueGetValue(value as! AXValue, .cfRange, &range) else { return nil }
        return range
    }

    /// False when nothing was sent, because the cursor isn't somewhere Perry can check its own typing.
    static func type(_ text: String, into window: ScreenWindowTarget, runID: UUID) async throws -> Bool {
        let undo = AppUndoCapture([.init(operation: .typeText(text: text, target: nil), point: nil, label: nil)], pid: window.processID)
        do {
            guard try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: window, sessionID: runID.uuidString) != nil else { return false }
        } catch {
            undo.record(runID: runID, succeeded: false)
            throw error
        }
        undo.record(runID: runID, succeeded: true)
        SharedLook.forget()
        return true
    }

    /// Whether the line the cursor is on begins with a bullet or a number the editor put there.
    static func isInList(_ pid: pid_t?) -> Bool {
        guard let pid, let field = field(pid), let values = AXQuery.batch(field, [kAXValueAttribute, kAXSelectedTextRangeAttribute]),
              let text = values[0] as? String, let selected = range(values[1]) else { return false }
        return isListed(text, at: selected.location)
    }

    static func isListed(_ text: String, at location: Int) -> Bool {
        let text = text as NSString
        guard (0...text.length).contains(location) else { return false }
        return text.substring(with: text.lineRange(for: NSRange(location: location, length: 0))).prefixMatch(of: #/\s*(?:[•◦▪‣⁃–✓☐☑-]|\d{1,3}[.)])[\t ]/#) != nil
    }

    /// Words put in all at once make one item of a list. Only the Return key begins the next one.
    static func typeLines(_ text: String, into window: ScreenWindowTarget, runID: UUID) async throws -> Bool {
        let first = String(text.prefix { $0 != "\n" })
        if !first.isEmpty { guard try await type(first, into: window, runID: runID) else { return false } }
        guard let cursor = Cursor(window.processID) else {
            guard first.isEmpty else { throw ScreenDriverError.targetMismatch }
            return false
        }
        let undo = AppUndoCapture([.init(operation: .typeText(text: "", target: nil), point: nil, label: nil)], pid: window.processID)
        do { try await cursor.write(String(text.dropFirst(first.count))) } catch {
            undo.record(runID: runID, succeeded: false)
            SharedLook.forget()
            throw error
        }
        undo.record(runID: runID, succeeded: true)
        SharedLook.forget()
        PerfMark.write("do.typed_lines", runID: runID)
        return true
    }

    private static func field(_ pid: pid_t) -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        return AXQuery.element(app, kAXFocusedUIElementAttribute)
    }
}

/// Words from one of Perry's own plans, typed where the cursor is. `ui.do` offers the same to models.
struct WriteTool: ToolExecutor {
    static let name = "ui.write"
    let worker: ToolWorkerContext

    let spec = ToolSpec(
        name: Self.name, description: "Type text into the document the cursor is in.",
        inputSchema: .object(["type": .string("object"), "properties": .object(["text": .object(["type": .string("string")])]), "required": .array([.string("text")])]),
        tier: .yellow, surfaces: [.agent], requiredCapabilities: [.tools]
    )

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard !context.unattended else { return .text(call.id, "ui.write needs the user's own window in front.", isError: true) }
        do {
            let text = call.arguments["text"]?.stringValue ?? ""
            let deadline = ContinuousClock.now.advanced(by: NamedStepsTool.settleLimit)
            // The document may have been asked for a moment ago and still be opening.
            while true {
                if let receipt = try await NamedStepsTool(worker: worker).write(text, context: context) { return .text(call.id, receipt) }
                guard ContinuousClock.now < deadline else { return .text(call.id, "The cursor isn't in a document.", isError: true) }
                try await Task.sleep(for: .milliseconds(30))
            }
        } catch let stopped as NamedStepsTool.Stopped {
            return .text(call.id, stopped.reason, isError: true)
        }
    }

    static func choice(_ text: String) -> QuickPick.Choice {
        .init(call: ToolCall(id: UUID().uuidString, name: name, arguments: .object(["text": .string(text)])), receipt: receipt(text), preparation: nil)
    }

    static func receipt(_ text: String) -> String {
        text.count <= 200 ? "Typed “\(text)”." : "Typed all \(words(text)) words, from “\(text.prefix(100))” to “\(text.suffix(100))”."
    }

    static func words(_ text: String) -> Int { text.split(whereSeparator: \.isWhitespace).count }
}
