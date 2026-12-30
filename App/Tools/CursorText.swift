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

    /// The intended destination before waiting on speech, worker admission or promised clipboard data.
    struct Focus: @unchecked Sendable {
        let pid: pid_t
        let windowID: Int64
        private let window: AXUIElement
        fileprivate let field: AXUIElement?
        fileprivate let selection: NSRange?
        private let length: Int?

        init?(_ pid: pid_t) {
            guard !Task.isCancelled, AXIsProcessTrusted(), pid != getpid() else { return nil }
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, 0.15)
            guard let values = AXQuery.batch(app, [kAXFrontmostAttribute, kAXFocusedWindowAttribute, kAXFocusedUIElementAttribute]),
                  values[0] as? Bool == true, let window = AXQuery.element(values[1]), let id = AXQuery.windowID(window) else { return nil }
            self.pid = pid
            self.window = window
            windowID = id
            field = AXQuery.element(values[2]) ?? AXQuery.element(app, kAXFocusedUIElementAttribute)
            if let field {
                guard let info = AXQuery.batch(field, [kAXRoleAttribute, kAXSubroleAttribute, kAXSelectedTextRangeAttribute, kAXNumberOfCharactersAttribute]),
                      let role = info[0] as? String, !AXQuery.isSecure(role: role, subrole: info[1] as? String) else { return nil }
                selection = NativeInputPlan.range(info[2])
                length = info[3] as? Int
            } else {
                selection = nil
                length = nil
            }
        }

        func stillMatches() -> Bool {
            guard let now = Focus(pid), windowID == now.windowID, CFEqual(window, now.window),
                  selection == now.selection, length == now.length else { return false }
            switch (field, now.field) {
            case let (old?, live?): return CFEqual(old, live)
            case (nil, nil): return true
            default: return false
            }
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
                guard let value = AXValueCreate(.cfRange, &all), InputDispatch.set(field, kAXSelectedTextRangeAttribute as CFString, value) == .success else { return }
            }
            try await Task.sleep(for: .milliseconds(8))
        }
    }

    /// Lives only inside the foreground tool call. The model gets a receipt, never a copy of the selection as a tool argument.
    struct Selection: @unchecked Sendable {
        let text: String
        private let field: AXUIElement
        private let range: NSRange
        let document: URL?
        private let original: FileFinder.Document?
        private let pid: pid_t

        init?(_ pid: pid_t, request: String) {
            guard request.firstMatch(of: #/(?i)\b(?:paste|transfer|insert|quote|include|put|copy .+ (?:to|into|over))\b/#) != nil,
                  request.firstMatch(of: #/(?i)\b(?:don['’]?t|do not|never|without|stop|cancel|before)\s+(?:\w+\s+){0,3}(?:past|transfer|insert|quot|includ|put|copy)/#) == nil,
                  !PreparedText.isSecret(request), let focus = Focus(pid), let field = focus.field,
                  AXQuery.string(field, kAXRoleAttribute) == kAXTextAreaRole,
                  let attrs = AXQuery.batch(field, [kAXSelectedTextAttribute, kAXSelectedTextRangeAttribute]),
                  let text = attrs[0] as? String, !text.isEmpty, text.utf16.count <= NativeInputPlan.limit,
                  let range = NativeInputPlan.range(attrs[1]), range == focus.selection, range.length == text.utf16.count,
                  CursorText.typable(text).utf8.elementsEqual(text.utf8),
                  !PreparedText.isSecret(text), focus.stillMatches() else { return nil }
            self.text = text
            self.field = field
            self.range = range
            self.pid = pid
            self.document = FileStep.open(in: pid)
            guard FileFinder.Reference.permitsSelection(document, request: request) else { return nil }
            original = document.flatMap(FileFinder.Document.init)
            if document != nil && original == nil { return nil }
        }

        func insert(into target: ScreenWindowTarget, context: ToolContext) async throws -> Bool {
            guard let focus = Focus(target.processID), focus.windowID == target.windowID, focus.selection?.length == 0,
                  let editor = focus.field, AXQuery.string(editor, kAXRoleAttribute) == kAXTextAreaRole else { return false }
            let undo = AppUndoCapture([.init(action: .type(text, into: nil))], pid: target.processID)
            try await context.checkContinuation()
            guard original?.isCurrent != false, FileStep.open(in: pid) == document,
                  let attrs = AXQuery.batch(field, [kAXSelectedTextAttribute, kAXSelectedTextRangeAttribute]),
                  NativeInputPlan.range(attrs[1]) == range, let current = attrs[0] as? String,
                  current.utf8.elementsEqual(text.utf8), focus.stillMatches() else { return false }
            do {
                guard try await NativeDocumentInput.insert(text, into: target, focus: focus, verbatim: true) else { return false }
            } catch {
                undo.record(runID: context.runID, succeeded: false)
                throw error
            }
            undo.record(runID: context.runID, succeeded: true)
            SharedLook.forget()
            return true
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

        private struct Position: Equatable, Sendable {
            let selection: NSRange
            let length: Int?
        }

        private let pid: pid_t
        private let field: AXUIElement
        private let app: AXUIElement
        private let window: AXUIElement
        private let place: OSAllocatedUnfairLock<Position>
        private let changes = AXAppChangeMonitor()

        init?(_ pid: pid_t, in box: Box) async {
            var now = box.now(pid)
            for _ in 0..<15 where now == nil {
                guard !Task.isCancelled else { return nil }
                try? await Task.sleep(for: .milliseconds(20))
                now = box.now(pid)
            }
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, 0.1)
            guard let now, CFEqual(now.field, box.field), let window = AXQuery.frontWindow(app),
                  let position = Self.position(in: now.field), let bundle = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier,
                  !NativeDocumentInput.terminals.contains(bundle) else { return nil }
            (self.pid, field, self.app, self.window) = (pid, now.field, app, window)
            place = OSAllocatedUnfairLock(initialState: position)
        }

        private static func position(in field: AXUIElement) -> Position? {
            guard let values = AXQuery.batch(field, [kAXRoleAttribute, kAXSubroleAttribute, kAXEnabledAttribute,
                                                     kAXSelectedTextRangeAttribute, kAXNumberOfCharactersAttribute]),
                  let role = values[0] as? String, [kAXTextAreaRole, kAXTextFieldRole, kAXComboBoxRole].contains(role),
                  !AXQuery.isSecure(role: role, subrole: values[1] as? String), values[2] as? Bool != false,
                  let range = NativeInputPlan.range(values[3]) else { return nil }
            return Position(selection: range, length: values[4] as? Int)
        }

        private var focused: Bool {
            guard let values = AXQuery.batch(app, [kAXFrontmostAttribute, kAXFocusedWindowAttribute, kAXFocusedUIElementAttribute]),
                  values[0] as? Bool == true, let owner = AXQuery.element(values[1]), CFEqual(window, owner),
                  let editor = AXQuery.element(values[2]) ?? CursorText.field(pid) else { return false }
            return CFEqual(editor, field)
        }

        private func inserted(at start: Int, through end: Int) -> String? {
            guard end > start else { return nil }
            var range = CFRange(location: start, length: end - start)
            var text: CFTypeRef?
            if let value = AXValueCreate(.cfRange, &range),
               AXUIElementCopyParameterizedAttributeValue(field, kAXStringForRangeParameterizedAttribute as CFString, value, &text) == .success {
                return text as? String
            }
            guard let all = AXQuery.words(field), let slice = Range(NSRange(location: start, length: end - start), in: all) else { return nil }
            return String(all[slice])
        }

        /// A key that begins with a line break can be taken for Return alone, and the words after it are lost.
        static func keys(_ text: String) -> [String] {
            text.split(separator: "\n", omittingEmptySubsequences: false).reduce(into: [String]()) { keys, line in
                if !keys.isEmpty { keys.append("\n") }
                keys.append(String(line))
            }.filter { !$0.isEmpty }
        }

        private var canReplaceRange: Bool {
            var writable = DarwinBoolean(false)
            return AXQuery.string(field, kAXRoleAttribute) == kAXTextAreaRole &&
                (AXQuery.string(field, kAXSubroleAttribute) ?? "").isEmpty &&
                !CursorText.isInPage(field) && !CursorText.dropsLineBreaks(field) &&
                AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute as CFString, &writable) == .success &&
                writable.boolValue
        }

        func write(_ text: String) async throws {
            let watching = changes.arm(pid: pid, notifications: [kAXValueChangedNotification, kAXSelectedTextChangedNotification]) != nil
            var didWrite = false
            var rest = Substring(text)
            // A page can put a line in after the one that was sent behind it, so there each has to land before the next is sent.
            let multiline = text.contains("\n")
            let goesByLine = multiline && CursorText.isInPage(field)
            let direct = !multiline && text.utf16.count > NativeInputPlan.limit && canReplaceRange
            let limit = direct ? NativeDocumentInput.maxCompared : NativeInputPlan.limit
            while !rest.isEmpty {
                let startIndex = rest.startIndex
                if direct, rest.utf16.count <= limit {
                    rest = rest[rest.endIndex...]
                } else {
                    var count = 0
                    while let next = rest.first, count + next.utf16.count <= limit {
                        if goesByLine, count > 0, next == "\n" || text[startIndex] == "\n" { break }
                        count += next.utf16.count
                        rest = rest.dropFirst()
                    }
                }
                let piece = String(text[startIndex..<rest.startIndex]), count = piece.utf16.count
                let keys = direct ? [] : Self.keys(piece)
                let events = direct ? nil : NativeDocumentInput.events(keys, pressingReturn: keys.contains("\n") && CursorText.dropsLineBreaks(field))
                guard count > 0, direct || events != nil else {
                    if didWrite { throw NativeDocumentInput.Unconfirmed() }
                    throw ScreenError.targetMismatch
                }
                try await ToolContext.current?.checkContinuation()
                let before = place.withLock { $0 }
                guard focused, Self.position(in: field) == before else {
                    if didWrite { throw NativeDocumentInput.Unconfirmed() }
                    throw ScreenError.targetMismatch
                }
                try ToolContext.requireDispatch()
                let mark = changes.changeCount
                if let events {
                    for event in events { event.sendInput(to: pid) }
                } else {
                    let result = InputDispatch.set(field, kAXSelectedTextAttribute as CFString, piece as CFString)
                    guard result == .success || result == .cannotComplete else { throw NativeDocumentInput.Unconfirmed() }
                }
                didWrite = true
                let start = before.selection.location
                let landed = try await SettleWait.until(signals: watching ? changes : nil, after: mark,
                                                       limit: Self.patience, early: .milliseconds(6), late: .milliseconds(20)) {
                    guard let after = Self.position(in: field) else { return false }
                    let end = after.selection.location
                    guard end > start else { return false }
                    guard focused else { throw NativeDocumentInput.Unconfirmed() }
                    guard end - start <= count + 8, let written = inserted(at: start, through: end),
                          NativeInputPlan.matches(written, piece) else { return false }
                    if let old = before.length, let new = after.length, new != old - before.selection.length + end - start {
                        return false
                    }
                    guard Self.position(in: field) == after else { return false }
                    place.withLock { $0 = after }
                    return true
                }
                guard landed else { throw NativeDocumentInput.Unconfirmed() }
            }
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
        return InputDispatch.set(field, kAXSelectedTextRangeAttribute as CFString, value) == .success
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
