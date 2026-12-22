import AppKit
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

    static func isInField(_ pid: pid_t?) -> Bool {
        guard let pid, let field = field(pid) else { return false }
        return [kAXTextFieldRole, kAXComboBoxRole].contains(AXQuery.string(field, kAXRoleAttribute))
    }

    /// The words selected in that document, which typing would replace.
    static func selection(_ pid: pid_t?) -> String? {
        guard let pid, let field = field(pid), AXQuery.string(field, kAXRoleAttribute) == kAXTextAreaRole else { return nil }
        return AXQuery.string(field, kAXSelectedTextAttribute)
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

    static func receipt(_ text: String) -> String { "Typed “\(text.prefix(200))”." }
}
