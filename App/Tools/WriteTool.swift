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
            guard let receipt = try await NamedStepsTool(worker: worker).write(text, context: context) else {
                return .text(call.id, "The cursor isn't in a document.", isError: true)
            }
            return .text(call.id, receipt)
        } catch let stopped as NamedStepsTool.Stopped {
            return .text(call.id, stopped.reason, isError: true)
        }
    }

    static func choice(_ text: String) -> QuickPick.Choice {
        .init(call: ToolCall(id: UUID().uuidString, name: name, arguments: .object(["text": .string(text)])), receipt: receipt(text), preparation: nil)
    }

    static func receipt(_ text: String) -> String { "Typed “\(text.prefix(200))”." }
}
