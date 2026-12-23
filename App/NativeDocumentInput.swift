import AppKit
import Carbon.HIToolbox
import UniformTypeIdentifiers

enum NativeDocumentInput {
    static let enabled = ProcessInfo.processInfo.environment["PERRY_NATIVE_INPUT"] != "0"
    static let terminals: Set<String> = ["com.apple.Terminal", "com.googlecode.iterm2", "com.mitchellh.ghostty", "dev.warp.Warp-Stable"]
    private static let eventWake = ProcessInfo.processInfo.environment["PERRY_NATIVE_INPUT_EVENTS"] != "0"
    private static let carryLifetime: Duration = .seconds(10)
    private static let insertLimit: Duration = .milliseconds(300)

    static func supports(_ operation: ComputerAction.Operation) -> Bool {
        switch operation {
        case .typeText(_, nil), .hotkey(["cmd", "s"], nil): enabled
        default: false
        }
    }

    /// The editor accepted this exact text in this exact field. Save may reuse it instead of discovering the
    /// window again, but only while the live value still equals `text`.
    private struct Carried: @unchecked Sendable {
        let sessionID: String
        let processID: pid_t
        let windowID: Int64
        let title: String
        let path: String
        let window: AXUIElement
        let field: AXUIElement
        let text: String
        let at: ContinuousClock.Instant
    }

    private final class CarryStore: @unchecked Sendable {
        private let lock = NSLock()
        private var value: Carried?

        func put(_ carried: Carried) {
            lock.withLock { value = carried }
            let stamp = carried.at
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 10) { [weak self] in
                guard let self else { return }
                self.lock.withLock {
                    if self.value?.at == stamp { self.value = nil }
                }
            }
        }
        func take() -> Carried? { lock.withLock { defer { value = nil }; return value } }
        func clear() { lock.withLock { value = nil } }
    }

    private static let carried = CarryStore()

    private static func focus(_ app: AXUIElement) -> (window: AXUIElement, field: AXUIElement)? {
        if let values = AXQuery.batch(app, [kAXFocusedWindowAttribute, kAXFocusedUIElementAttribute]),
           let window = AXQuery.element(values[0]), let field = AXQuery.element(values[1]) { return (window, field) }
        // WebKit can expose a remote focused element only on the individual query.
        guard let window = AXQuery.frontWindow(app),
              let field = AXQuery.element(app, kAXFocusedUIElementAttribute) else { return nil }
        return (window, field)
    }

    // A nil result permits Cua fallback only before posting any input.
    static func perform(_ operation: ComputerAction.Operation, target: ScreenWindowTarget, sessionID: String? = nil) async throws -> String? {
        try Task.checkCancellation()
        guard target.isOnScreen, target.isOnCurrentSpace,
              supports(operation) else { return nil }
        if case .typeText = operation { PerfMark.write("editor.insert.begin") }
        else { PerfMark.write("editor.save.begin") }
        let app = AXUIElementCreateApplication(target.processID)
        AXUIElementSetMessagingTimeout(app, 0.2)
        func focus() -> (window: AXUIElement, field: AXUIElement)? { Self.focus(app) }

        let kept: Carried?
        if case .hotkey = operation { kept = carried.take() } else { carried.clear(); kept = nil }
        if let kept, kept.sessionID == sessionID, kept.processID == target.processID, kept.windowID == target.windowID, kept.title == target.title,
           kept.at.duration(to: .now) < carryLifetime,
           let running = NSRunningApplication(processIdentifier: target.processID), !running.isTerminated,
           running.bundleIdentifier == target.bundleID,
           let message = try await saveCarried(kept, target: target, running: running, app: app) { return message }

        guard let running = NSRunningApplication(processIdentifier: target.processID),
              !running.isTerminated, running.bundleIdentifier == target.bundleID,
              let (window, field) = focus(),
              AXQuery.windowID(window) == target.windowID else { return nil }

        let windowNames = [kAXTitleAttribute, kAXDocumentAttribute, kAXMinimizedAttribute, "AXModal", kAXChildrenAttribute]
        guard let info = AXQuery.batch(window, windowNames), (info[0] as? String ?? "") == target.title,
              info[2] as? Bool != true, info[3] as? Bool != true,
              let children = info[4] as? [AXUIElement] else { return nil }

        let path = info[1] as? String
        if case .hotkey = operation, path == nil { return nil }
        let fieldNames = [kAXRoleAttribute, kAXSubroleAttribute, kAXWindowAttribute, kAXSelectedTextRangeAttribute,
                          kAXEnabledAttribute, kAXIdentifierAttribute]
        guard let attributes = AXQuery.batch(field, fieldNames) else { return nil }
        let role = attributes[0] as? String
        let subrole = attributes[1] as? String
        if CuaElement.isSecure(role: role, subrole: subrole) { throw CuaDriverClient.secureFieldNeedsTheUser }
        let insertion: String?
        switch operation {
        case .typeText(let text, nil) where !text.isEmpty:
            guard text.utf16.count <= NativeInputPlan.limit, role == kAXTextAreaRole || ![kAXTitleAttribute, kAXDescriptionAttribute, kAXPlaceholderValueAttribute].contains(where: { AXQuery.string(field, $0).map(PreparedText.isSecret) == true }), text.unicodeScalars.allSatisfy({
                !CharacterSet.controlCharacters.contains($0) || $0 == "\n" || $0 == "\t" || $0 == "\u{200D}"
            }) else { return nil }
            insertion = text
        case .hotkey(["cmd", "s"], nil):
            insertion = nil
        default: return nil
        }

        guard !children.contains(where: { AXQuery.string($0, kAXRoleAttribute) == kAXSheetRole }) else { return nil }

        var editable = DarwinBoolean(false)
        guard [kAXTextAreaRole, kAXTextFieldRole, kAXComboBoxRole].contains(role),
              (subrole ?? "").isEmpty || subrole == "AXSearchField",
              (attributes[4] as? Bool) != false,
              !(attributes[5] as? String ?? "").localizedCaseInsensitiveContains("terminal"),
              !terminals.contains(target.bundleID),
              CursorText.isFloating(field, over: app) || AXQuery.element(attributes[2]).map({ CFEqual($0, window) }) == true || CursorText.isInSheet(field, window),
              AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute as CFString, &editable) == .success,
              editable.boolValue,
              let before = AXQuery.string(field, kAXValueAttribute), before.utf8.count <= 65536 else { return nil }

        var expectedSelection: NSRange?

        func checkTarget() throws -> String? {
            try Task.checkCancellation()
            guard let identity = AXQuery.batch(window, [kAXDocumentAttribute, kAXTitleAttribute]),
                  identity[0] as? String == path, (identity[1] as? String ?? "") == target.title,
                  let latest = AXQuery.batch(field, [kAXValueAttribute, kAXSelectedTextRangeAttribute, kAXDescriptionAttribute]),
                  let text = latest[0] as? String, text.utf8.elementsEqual(before.utf8),
                  insertion == nil || (expectedSelection != nil && NativeInputPlan.range(latest[1]) == expectedSelection),
                  let current = focus(), CFEqual(current.field, field), CFEqual(current.window, window) else {
                throw ScreenDriverError.targetMismatch
            }
            try Task.checkCancellation()
            return latest[2] as? String
        }

        guard let insertion else {
            return try await saveDocument(
                path: path, role: role, target: target, expected: Data(before.utf8), running: running,
                checkTarget: checkTarget
            ) ? "Verified the saved text." : nil
        }

        guard CGPreflightPostEventAccess(),
              role == kAXTextAreaRole || !insertion.contains(where: { $0 == "\n" || $0 == "\t" }),
              let selection = NativeInputPlan.range(attributes[3]),
              let range = Range(selection, in: before), NSRange(range, in: before) == selection,
              let source = CGEventSource(stateID: .privateState),
              let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
              let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false) else { return nil }
        let expected = before.replacingCharacters(in: range, with: insertion)
        // Boxes such as Go to Folder open with the last words in them, selected.
        guard !expected.utf8.elementsEqual(before.utf8) else { return "The same text was already there." }
        let units = Array(insertion.utf16)
        for event in [down, up] {
            event.flags = []
            event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            if units.count > 64 {
                var length = 0
                var encoded = [UniChar](repeating: 0, count: units.count)
                event.keyboardGetUnicodeString(maxStringLength: encoded.count, actualStringLength: &length, unicodeString: &encoded)
                guard length == units.count, encoded == units else { return nil }
            }
        }
        expectedSelection = selection
        // Subscribe before writing, so a value change that lands before the first read still wakes the wait.
        let changes = AXAppChangeMonitor()
        let subscribed = eventWake && changes.arm(pid: target.processID, notifications: [kAXValueChangedNotification]) != nil
        defer { DispatchQueue.global(qos: .utility).async { changes.release() } }
        let signals: (any ChangeSignal)? = subscribed ? changes : nil
        _ = try checkTarget()
        let mark = changes.changeCount
        PerfMark.write("editor.insert.dispatch")
        Keys.post([down, up], to: target.processID)
        let landed = try await SettleWait.until(
            signals: signals, after: mark, limit: insertLimit, early: .milliseconds(6), late: .milliseconds(16)
        ) {
            AXQuery.string(field, kAXValueAttribute)?.utf8.elementsEqual(expected.utf8) == true
        }
        guard landed else {
            throw ScreenDriverError.toolRejected("Text was sent but could not be verified. Observe again before retrying.")
        }
        PerfMark.write("editor.insert.verified")
        if let sessionID, role == kAXTextAreaRole, let path, expected.utf8.count <= 65536 {
            carried.put(Carried(
                sessionID: sessionID, processID: target.processID, windowID: target.windowID, title: target.title, path: path,
                window: window, field: field, text: expected, at: .now
            ))
        }
        return "Verified the inserted text."
    }

    // Returns nil only before anything is sent, so the caller can run full discovery.
    private static func saveCarried(
        _ kept: Carried, target: ScreenWindowTarget, running: NSRunningApplication, app: AXUIElement
    ) async throws -> String? {
        func checkTarget() throws -> String? {
            try Task.checkCancellation()
            guard let info = AXQuery.batch(kept.window, [kAXDocumentAttribute, kAXTitleAttribute, kAXMinimizedAttribute, "AXModal", kAXChildrenAttribute]),
                  info[0] as? String == kept.path, info[1] as? String == kept.title,
                  info[2] as? Bool == false, info[3] as? Bool != true,
                  let children = info[4] as? [AXUIElement],
                  !children.contains(where: { AXQuery.string($0, kAXRoleAttribute) == kAXSheetRole }),
                  let latest = AXQuery.batch(kept.field, [kAXValueAttribute, kAXDescriptionAttribute]),
                  let value = latest[0] as? String, value.utf8.elementsEqual(kept.text.utf8),
                  let current = focus(app), CFEqual(current.window, kept.window), CFEqual(current.field, kept.field)
            else { throw CarryMismatch() }
            try Task.checkCancellation()
            return latest[1] as? String
        }
        // Editors can briefly withdraw AX focus while applying an edit. Recheck the same field and bytes
        // only before dispatch. A different window or a changed value must never fall through to Cmd+S.
        let deadline = ContinuousClock.now + .milliseconds(150)
        while true {
            do {
                return try await saveDocument(
                    path: kept.path, role: kAXTextAreaRole, target: target, expected: Data(kept.text.utf8),
                    running: running, checkTarget: checkTarget
                ) ? "Verified the saved text." : nil
            } catch is CarryMismatch {
                guard ContinuousClock.now < deadline, running.isActive, !running.isTerminated else {
                    throw ScreenDriverError.targetMismatch
                }
                try await Task.sleep(for: .milliseconds(8))
            }
        }
    }

    private struct CarryMismatch: Error {}

    private static let documentClassLock = NSLock()
    nonisolated(unsafe) private static var documentClasses: [String: Bool] = [:]

    private static func savesThroughDocumentClass(bundleURL: URL, type: UTType) -> Bool {
        let key = "\(bundleURL.path)|\(type.identifier)"
        if let known = documentClassLock.withLock({ documentClasses[key] }) { return known }
        let types = Bundle(url: bundleURL)?.object(forInfoDictionaryKey: "CFBundleDocumentTypes") as? [[String: Any]] ?? []
        let answer = types.contains { entry in
            entry["NSDocumentClass"] is String && entry["CFBundleTypeRole"] as? String == "Editor" &&
            (entry["LSItemContentTypes"] as? [String] ?? []).contains { UTType($0).map(type.conforms(to:)) == true }
        }
        documentClassLock.withLock { documentClasses[key] = answer }
        return answer
    }

    // False means nothing was sent and a fallback is permitted.
    private static func saveDocument(
        path: String?, role: String?, target: ScreenWindowTarget, expected: Data, running: NSRunningApplication,
        checkTarget: () throws -> String?
    ) async throws -> Bool {
        guard role == kAXTextAreaRole, let path, let url = URL(string: path), url.isFileURL,
              url.lastPathComponent == target.title,
              let type = UTType(filenameExtension: url.pathExtension), type.conforms(to: .plainText),
              let properties = try? url.resourceValues(forKeys: [.isRegularFileKey, .volumeIsLocalKey, .isSymbolicLinkKey, .fileSizeKey]),
              properties.isRegularFile == true, properties.volumeIsLocal == true, properties.isSymbolicLink == false,
              let bundleURL = running.bundleURL else { return false }
        if savesThroughDocumentClass(bundleURL: bundleURL, type: type) {
            _ = try checkTarget()
            PerfMark.write("editor.save.dispatch")
            try await save(url, expected: expected)
            PerfMark.write("editor.save.verified")
            return true
        }
        guard running.isActive, let size = properties.fileSize, size <= 65536,
              CGPreflightPostEventAccess(), let source = CGEventSource(stateID: .privateState),
              let down = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_ANSI_S), keyDown: true),
              let up = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_ANSI_S), keyDown: false) else { return false }
        down.flags = .maskCommand
        up.flags = .maskCommand
        guard NSEvent(cgEvent: down)?.charactersIgnoringModifiers?.lowercased() == "s",
              size != expected.count || !matches(url, expected: expected) else { return false }
        // Watch the file and its directory before Save, so a replacement that lands at once still wakes the check.
        let watch = eventWake ? FileChangeWatch(url: url) : nil
        // The last editor read before sending also names the document the field edits.
        guard try checkTarget() == url.lastPathComponent else { return false }
        guard running.isActive else { throw ScreenDriverError.targetMismatch }
        let mark = watch?.mark ?? 0
        PerfMark.write("editor.save.dispatch")
        down.postToPid(target.processID)
        up.postToPid(target.processID)
        let saved = try await SettleWait.until(
            signals: watch, after: mark, limit: .seconds(2), early: .milliseconds(4), late: .milliseconds(16)
        ) { matches(url, expected: expected) }
        guard saved else {
            throw ScreenDriverError.toolRejected("Save was sent but the file did not match. Check it before retrying.")
        }
        try Task.checkCancellation()
        PerfMark.write("editor.save.verified")
        return true
    }

    private static func matches(_ url: URL, expected: Data) -> Bool {
        let descriptor = url.withUnsafeFileSystemRepresentation { path in
            path.map { open($0, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK) } ?? -1
        }
        guard descriptor >= 0 else { return false }
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        defer { try? file.close() }
        var metadata = stat()
        guard fstat(descriptor, &metadata) == 0, metadata.st_mode & S_IFMT == S_IFREG,
              metadata.st_size == expected.count else { return false }
        do { return try (file.read(upToCount: expected.count + 1) ?? Data()) == expected }
        catch { return false }
    }

    private static let saveQueue = OperationQueue()

    private static func save(_ url: URL, expected: Data) async throws {
        // Default coordinated reads ask the file presenter to save pending edits. Perry never writes the file.
        let intent = NSFileAccessIntent.readingIntent(with: url, options: [])
        // NSFileCoordinator explicitly allows cancel() from any thread.
        nonisolated(unsafe) let coordinator = NSFileCoordinator()
        let timeout = Task {
            try await Task.sleep(for: .seconds(3))
            coordinator.cancel()
        }
        defer { timeout.cancel() }
        let verified: Bool = await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                coordinator.coordinate(with: [intent], queue: saveQueue) { error in
                    let sameFile = intent.url == url || intent.url.resolvingSymlinksInPath().path == url.resolvingSymlinksInPath().path
                    continuation.resume(returning: error == nil && sameFile && matches(intent.url, expected: expected))
                }
            }
        } onCancel: {
            coordinator.cancel()
        }
        try Task.checkCancellation()
        guard verified else {
            throw ScreenDriverError.toolRejected("The document save could not be verified. Check the file before retrying.")
        }
    }
}

/// Wakes on a write, extend, rename, delete or attribute change to a file or its directory, which together cover
/// in-place writes and atomic replacement. A wake only says to look again; the caller's byte check decides.
final class FileChangeWatch: @unchecked Sendable {
    private let signals = AXAppChangeMonitor()
    private var sources: [any DispatchSourceFileSystemObject] = []

    var mark: Int { signals.changeCount }

    /// Nil when either descriptor can't be opened, including when `url` is a symbolic link.
    init?(url: URL) {
        let queue = DispatchQueue(label: "perry.file-watch", qos: .userInteractive)
        var descriptors: [Int32] = []
        for (candidate, flags) in [(url, O_EVTONLY | O_CLOEXEC | O_NOFOLLOW),
                                   (url.deletingLastPathComponent(), O_EVTONLY | O_CLOEXEC)] {
            let descriptor = candidate.withUnsafeFileSystemRepresentation { path in path.map { open($0, flags) } ?? -1 }
            guard descriptor >= 0 else {
                descriptors.forEach { close($0) }
                return nil
            }
            descriptors.append(descriptor)
        }
        let signals = signals
        sources = descriptors.map { descriptor in
            let source = DispatchSource.makeFileSystemObjectSource(
                fileDescriptor: descriptor, eventMask: [.write, .extend, .delete, .rename, .attrib, .link], queue: queue
            )
            source.setEventHandler { signals.noteSignal() }
            source.setCancelHandler { close(descriptor) }
            source.resume()
            return source
        }
    }

    deinit { sources.forEach { $0.cancel() } }

    /// True when something changed after `mark`, including before this call. False on timeout or cancellation.
    func wait(after mark: Int, within: Duration) async -> Bool {
        await signals.wait(after: mark, within: within)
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

extension FileChangeWatch: ChangeSignal {
    var changeMark: Int { mark }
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

    static func range(_ raw: Any) -> NSRange? {
        let reference = raw as CFTypeRef
        var range = CFRange()
        guard CFGetTypeID(reference) == AXValueGetTypeID(),
              AXValueGetValue(reference as! AXValue, .cfRange, &range),
              range.location >= 0, range.length >= 0 else { return nil }
        return NSRange(location: range.location, length: range.length)
    }
}
