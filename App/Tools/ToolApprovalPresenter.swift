import AppKit
import PerryBrain
import PerryGuide

@MainActor
enum ToolApprovalPresenter {
    static func present(
        call: ToolCall,
        spec: ToolSpec,
        consentScope: String? = nil,
        consentStore: ToolConsentStore,
        unattended: Bool = false,
        targetFrame: CGRect? = nil
    ) async -> ToolApproval {
        guard ToolContext.mayDispatch else { return .denied }
        let mayRemember = spec.name != "press.verifyRecipients"
        if let consentScope, mayRemember,
           spec.tier < .red,
           await consentStore.isGranted(tool: spec.name, threadID: consentScope) {
            return .approvedOnce
        }
        guard ToolContext.mayDispatch else { return .denied }
#if DEBUG
        if ProcessInfo.processInfo.environment["PERRY_LAB_AUTO_APPROVE"] == "1", spec.tier < .red {
            AgentTrace.record(.note("approval asked: \(call.name)"))
            return .approvedOnce
        }
#endif
        let target = targetValue(call)
        let card = IntentCard(
            title: headline(call, target: target),
            detail: ToolContext.current?.approvalScope?.detail ?? call.arguments["detail"]?.stringValue,
            tier: spec.tier,
            targetSummary: "",
            requiredPhrase: spec.tier >= .red ? (target ?? call.name) : nil,
            approveLabel: "Approve"
        )
        let request = ToolContext.current
        let approved = await IntentCardPresenter.shared.present(
            card: card,
            isQuiet: unattended,
            alwaysAllowLabel: mayRemember && consentScope != nil && spec.tier < .red && spec.name != "press.pay" ? "Always approve" : nil,
            onAlwaysAllow: consentScope.map { scope in
                {
                    guard request?.allowsDispatch != false else { return }
                    Task { try? await consentStore.grantAlways(tool: spec.name, threadID: scope) }
                }
            }
        )
        guard approved else { return .denied }
        return spec.tier >= .red ? .approvedTyped : .approvedOnce
    }

    static func headline(_ call: ToolCall, target: String?) -> String {
        let file = target.map { URL(fileURLWithPath: $0).lastPathComponent }
        switch call.name {
        case "app.launch": return "Open \(target ?? "this app")?"
        case "numbers.sheet": return "Copy matching rows from \(call.arguments["table"]?.stringValue ?? "the selection") to a new sheet in \(call.arguments["document"]?.stringValue ?? "Numbers")?"
        case "files.sheet": return "Add a worksheet to \(file ?? "this workbook")?"
        case "files.undoSheet": return "Restore the previous version of \(file ?? "this workbook")?"
        case "files.write": return "Create \(file ?? "a file")?"
        case "files.overwrite": return "Replace \(file ?? "this file")?"
        case "files.move": return "Move \(file ?? "this file")?"
        case "files.trash": return "Move \(file ?? "this file") to the Trash?"
        case "files.mkdir": return file.map { "Create the folder \($0)?" } ?? "Create a folder?"
        case "memory.write": return "Remember this?"
        case "perry.createPerry": return "Make a new helper?"
        case "perry.schedule": return "Schedule this?"
        case "press.verifyRecipients": return "Send to the recipients shown?"
        case "press.send", "press.pay", "press.remove", "press.goOut": return "Press “\(target ?? "this")”?"
        case "window.look": return "Let Perry use the private page in \(target ?? "this app")?"
        case "terminal.type": return "Let Perry type in \(target ?? "your terminal")?"
        case "browser.js": return "Run a script on this page?"
        case "browser.connect": return "Let Perry use \(target ?? "your browser")?"
        default: return "Approve this step?"
        }
    }

    private static func targetValue(_ call: ToolCall) -> String? {
        let args = call.arguments.objectValue ?? [:]
        for key in ["label", "name", "bundleID", "path", "key", "direction"] {
            if let value = args[key]?.stringValue, !value.isEmpty { return value }
        }
        return nil
    }
}
