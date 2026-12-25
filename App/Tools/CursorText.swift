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
        guard let pid, let field = field(pid), AXQuery.string(field, kAXRoleAttribute) == kAXTextAreaRole else { return nil }
        return AXQuery.words(field)
    }

    struct EmptyArea: @unchecked Sendable {
        private let field: AXUIElement
        private let pid: pid_t
        private let window: Int64

        init?(_ target: ScreenTargetHint) {
            guard let pid = target.processID, let window = target.windowID, let field = CursorText.field(pid),
                  AXQuery.string(field, kAXRoleAttribute) == kAXTextAreaRole,
                  AXQuery.string(field, kAXSubroleAttribute) != kAXSecureTextFieldSubrole,
                  let owner = AXQuery.element(field, kAXWindowAttribute), AXQuery.windowID(owner) == window,
                  AXQuery.string(field, kAXValueAttribute) == "" else { return nil }
            (self.field, self.pid, self.window) = (field, pid, window)
        }

        func readBack() -> String? {
            let front = EnvironmentProbe.frontmostTarget()
            guard front.processID == pid, front.windowID == window,
                  let now = CursorText.field(pid), CFEqual(now, field),
                  let owner = AXQuery.element(now, kAXWindowAttribute), AXQuery.windowID(owner) == window,
                  AXQuery.string(now, kAXSubroleAttribute) != kAXSecureTextFieldSubrole else { return nil }
            return AXQuery.string(now, kAXValueAttribute)
        }
    }

    /// Where the cursor was at one moment.
    struct Place: @unchecked Sendable {
        private let element: AXUIElement?
        private let text: String?

        init(_ pid: pid_t?) {
            element = pid.flatMap(CursorText.field)
            text = element.flatMap { AXQuery.string($0, kAXValueAttribute) }
        }

        /// Return can start a new line in a list a moment after it was pressed, and until then words would run on in the old one.
        func leavesLine(_ pid: pid_t?) async throws {
            guard let pid, let element, let text, !text.isEmpty else { return }
            let limit = ContinuousClock.now + .milliseconds(700)
            while ContinuousClock.now < limit, let now = CursorText.field(pid), CFEqual(element, now), AXQuery.string(now, kAXValueAttribute) == text { try await Task.sleep(for: .milliseconds(15)) }
        }

        /// It has moved into a box since then.
        func hasLeft(forBoxIn pid: pid_t?) -> Bool {
            guard CursorText.isInField(pid), let now = pid.flatMap(CursorText.field) else { return false }
            return element.map { !CFEqual($0, now) } ?? true
        }
    }

    /// The box or document that words are going into, so that the rest of them can't end up in another.
    struct Box: @unchecked Sendable {
        let field: AXUIElement
        private let window: Int64?
        private let frame: CGRect?

        init?(_ pid: pid_t) {
            guard let field = CursorText.field(pid) else { return nil }
            (self.field, window, frame) = (field, AXQuery.windowID(field), AXQuery.frame(of: field))
        }

        var text: String? { AXQuery.string(field, kAXValueAttribute) }

        /// Where the cursor is now, when that is still this box. Editors in web pages put a new one in the place of the one that was typed into.
        func now(_ pid: pid_t) -> Box? {
            guard let box = Box(pid) else { return nil }
            if CFEqual(box.field, field) { return box }
            return box.window == window && (isGone || box.isOver(self)) ? box : nil
        }

        private var isGone: Bool {
            var role: CFTypeRef?
            return AXUIElementCopyAttributeValue(field, kAXRoleAttribute as CFString, &role) == .invalidUIElement
        }

        private func isOver(_ other: Box) -> Bool {
            guard let frame, let old = other.frame, !old.isEmpty else { return false }
            return frame.contains(CGPoint(x: old.midX, y: old.midY))
        }
    }

    /// Chromium leaves out a line break that comes as text. It takes Shift and Return, which begins a new line even where Return alone sends a message.
    static func dropsLineBreaks(_ field: AXUIElement) -> Bool { AXQuery.raw(field, "ChromeAXNodeId") != nil }

    static func isInPage(_ field: AXUIElement) -> Bool { AXQuery.raw(field, "AXDOMIdentifier") != nil }

    static func isInField(_ pid: pid_t?) -> Bool {
        guard let pid, let field = field(pid) else { return false }
        return [kAXTextFieldRole, kAXComboBoxRole].contains(AXQuery.string(field, kAXRoleAttribute))
    }

    /// What the box with the cursor in it says.
    static func inField(_ pid: pid_t) -> String? { isInField(pid) ? field(pid).flatMap { AXQuery.string($0, kAXValueAttribute) } : nil }

    /// Where the box is, when the page says that things are chosen in it. A search takes what is typed.
    static func choosing(_ pid: pid_t) -> CGRect? {
        guard let field = field(pid), AXQuery.string(field, kAXRoleAttribute) == kAXComboBoxRole || ["list", "both"].contains(AXQuery.string(field, "AXAutocompleteValue") ?? ""),
              AXQuery.string(field, kAXSubroleAttribute) != kAXSearchFieldSubrole,
              ![kAXTitleAttribute, kAXDescriptionAttribute, kAXPlaceholderValueAttribute].contains(where: { AXQuery.string(field, $0)?.localizedCaseInsensitiveContains("search") == true }) else { return nil }
        return AXQuery.frame(of: field)
    }

    static func fieldFrame(_ pid: pid_t?) -> CGRect? { isInField(pid) ? pid.flatMap(field).flatMap(AXQuery.frame(of:)) : nil }

    /// False when the cursor is still in some other text. An app that won't say where it is gets the benefit of the doubt.
    static func arrives(in box: CGRect, _ pid: pid_t) async throws -> Bool {
        let clock = ContinuousClock(), limit = clock.now + .milliseconds(200)
        while let frame = field(pid).flatMap(AXQuery.frame(of:)), !box.insetBy(dx: -24, dy: -24).contains(frame) {
            guard clock.now < limit else { return false }
            try await Task.sleep(for: .milliseconds(10))
        }
        return true
    }

    /// False when the box the cursor is in goes on saying only part of this, or this after what was there. One that writes it its own way, or says nothing, may be right.
    static func holds(_ text: String, _ pid: pid_t) async throws -> Bool {
        let clock = ContinuousClock(), limit = clock.now + .milliseconds(300)
        while let value = field(pid).flatMap({ AXQuery.string($0, kAXValueAttribute) }), value != text {
            guard text.contains(value) || value.hasSuffix(text) else { return true }
            guard clock.now < limit else { return value.isEmpty }
            try await Task.sleep(for: .milliseconds(15))
        }
        return true
    }

    static func shown(_ pid: pid_t) -> String? { field(pid).flatMap(AXQuery.words) }
    static func says(_ text: String, _ pid: pid_t) -> Bool { shown(pid) == text }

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

    /// Where typed words would go, when that box has no name to be told by: the title of a new reminder.
    static func unnamed(_ pid: pid_t?, among controls: [VerifiedControl]) -> String? {
        guard let pid, let at = fieldFrame(pid), !at.isEmpty, !Keys.isInPassword(pid),
              !controls.contains(where: { VerifiedPlan.isBox($0.role) && $0.frame.contains(CGPoint(x: at.midX, y: at.midY)) }) else { return nil }
        let said = (field(pid).flatMap { AXQuery.string($0, kAXValueAttribute) } ?? "").prefix(300)
        return said.isEmpty ? "The cursor is in an empty box without a name. type \"<text>\" writes in it." : "The cursor is in a box without a name, which says “\(said)”."
    }

    /// The cursor is in a filled box of a pop-up, or in a name being edited in place. Most apps take what is in it only once it closes.
    static func isUnsaved(_ pid: pid_t?) -> Bool {
        guard let pid, isInField(pid), let field = field(pid), AXQuery.string(field, kAXValueAttribute)?.isEmpty == false else { return false }
        return isFloating(field, over: AXUIElementCreateApplication(pid))
            || sequence(first: field) { AXQuery.element($0, kAXParentAttribute) }.prefix(12).contains { AXQuery.string($0, kAXRoleAttribute) == kAXPopoverRole }
    }

    /// An editor that corrects a quote or a spelling a moment after it was typed drops the selection doing it.
    static func keepAllSelected(_ pid: pid_t?) async throws {
        guard let pid, let field = field(pid), AXQuery.string(field, kAXRoleAttribute) == kAXTextAreaRole else { return }
        var isHeld = 0
        for _ in 0..<12 where isHeld < 2 {
            guard let values = AXQuery.batch(field, [kAXNumberOfCharactersAttribute, kAXSelectedTextRangeAttribute]), let count = values[0] as? Int, count > 0 else { return }
            var range = CFRange()
            let given = values[1] as CFTypeRef
            guard CFGetTypeID(given) == AXValueGetTypeID(), AXValueGetValue(given as! AXValue, .cfRange, &range) else { return }
            if range.length >= count - 1 { isHeld += 1 } else {
                isHeld = 0
                PerfMark.mark("cursor.selected_again")
                var all = CFRange(location: 0, length: count)
                guard let value = AXValueCreate(.cfRange, &all), AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, value) == .success else { return }
            }
            try await Task.sleep(for: .milliseconds(8))
        }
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

        init?(_ pid: pid_t, in box: Box) async {
            var now = box.now(pid)
            // While a page swaps its box for a new one, the cursor is in neither.
            for _ in 0..<15 where now == nil {
                try? await Task.sleep(for: .milliseconds(20))
                now = box.now(pid)
            }
            guard let now else { return nil }
            (self.pid, field) = (pid, now.field)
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
            throw ScreenError.targetMismatch
        }

        func write(_ text: String) async throws {
            var rest = Substring(text)
            // A page can put a line in after the one that was sent behind it, so there each has to land before the next is sent.
            let goesByLine = text.contains("\n") && CursorText.isInPage(field)
            while !rest.isEmpty {
                var piece = ""
                while let next = rest.first, piece.utf16.count + next.utf16.count <= NativeInputPlan.limit {
                    if goesByLine, !piece.isEmpty, next == "\n" || piece == "\n" { break }
                    piece.append(next)
                    rest = rest.dropFirst()
                }
                let count = piece.utf16.count, keys = Self.keys(piece), pressesReturn = keys.contains("\n") && CursorText.dropsLineBreaks(field)
                guard count > 0 else { throw ScreenError.targetMismatch }
                let start = try await now()
                guard abs(start - place.withLock { $0 }) <= Self.slack, await isFocused() else { throw ScreenError.targetMismatch }
                func send() throws {
                    guard let events = NativeDocumentInput.events(keys, pressingReturn: pressesReturn) else { throw ScreenError.targetMismatch }
                    for event in events { event.postToPid(pid) }
                }
                let length = self.length, sent = ContinuousClock.now, deadline = sent + Self.patience
                try send()
                var delay = Duration.milliseconds(1), at = start, isSentAgain = false
                while at < start + count - max(count / 10, Self.slack) || at == start {
                    // Some editors don't say that the cursor has moved until the new line holds something.
                    if goesByLine, piece == "\n", sent.duration(to: .now) > .milliseconds(150) { break }
                    guard ContinuousClock.now < deadline else {
                        PerfMark.write("cursor.stuck.\(start).\(count).\(at).\(length ?? -1).\(self.length ?? -1)")
                        throw ScreenError.toolRejected("The app stopped taking them.")
                    }
                    if !isSentAgain, sent.duration(to: .now) > Self.lost {
                        guard await isFocused() else { throw ScreenError.targetMismatch }
                        // Keys can get lost while an app saves. It answers again, and nothing has changed in it since.
                        if location == start, let length, self.length == length {
                            PerfMark.write("cursor.sent_again.\(count)")
                            isSentAgain = true
                            try send()
                        }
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

    /// Without what no key types. Joined emoji keep what joins them.
    static func typable(_ text: String) -> String {
        let text = text.replacing("\r\n", with: "\n").replacing("\r", with: "\n")
        return String(String.UnicodeScalarView(text.unicodeScalars.filter { $0.properties.generalCategory != .control || $0 == "\n" || $0 == "\t" }))
    }

    /// False when nothing was sent, because the cursor isn't somewhere Perry can check its own typing.
    static func type(_ text: String, into window: ScreenWindowTarget, runID: UUID) async throws -> Bool {
        let text = typable(text)
        guard let box = Box(window.processID) else { return false }
        let undo = AppUndoCapture([.init(action: .type(text, into: nil))], pid: window.processID)
        do {
            let first = String(text.prefix(text.utf16.count <= NativeInputPlan.limit ? text.count : 200))
            if try await NativeDocumentInput.insert(first, into: window) {
                if first.count < text.count {
                    guard let cursor = await Cursor(window.processID, in: box) else { throw ScreenError.targetMismatch }
                    try await cursor.write(String(text.dropFirst(first.count)))
                }
            } else {
                // A document too long to compare as a whole still says where its cursor is.
                guard document(window.processID).map({ $0.utf8.count > NativeDocumentInput.maxCompared }) == true, let cursor = await Cursor(window.processID, in: box) else { return false }
                try await cursor.write(text)
            }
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

    /// Put into an empty note all at once, every line takes the look of its title. Lines with a shape of their own go in as they are.
    static func startsWithTitle(_ text: String, _ pid: pid_t?) -> Bool {
        let lines = text.split(separator: "\n")
        guard lines.count > 1, lines.count <= 40, lines.allSatisfy({ $0.first?.isLetter == true }) else { return false }
        return document(pid) == ""
    }

    static func isListed(_ text: String, at location: Int) -> Bool {
        let text = text as NSString
        guard (0...text.length).contains(location) else { return false }
        return text.substring(with: text.lineRange(for: NSRange(location: location, length: 0))).prefixMatch(of: #/\s*(?:[•◦▪‣⁃–✓☐☑-]|\d{1,3}[.)])[\t ]/#) != nil
    }

    /// Words put in all at once make one item of a list. Only the Return key begins the next one.
    static func typeLines(_ text: String, into window: ScreenWindowTarget, runID: UUID) async throws -> Bool {
        let first = String(text.prefix { $0 != "\n" })
        guard let box = Box(window.processID) else { return false }
        if !first.isEmpty { guard try await type(first, into: window, runID: runID) else { return false } }
        guard let cursor = await Cursor(window.processID, in: box) else {
            guard first.isEmpty else { throw ScreenError.targetMismatch }
            return false
        }
        let undo = AppUndoCapture([.init(action: .type("", into: nil))], pid: window.processID)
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

    static func receipt(_ text: String) -> String {
        text.count <= 200 ? "Typed “\(text)”." : "Typed all \(words(text)) words, from “\(text.prefix(100))” to “\(text.suffix(100))”."
    }

    static func words(_ text: String) -> Int { text.split(whereSeparator: \.isWhitespace).count }
}
