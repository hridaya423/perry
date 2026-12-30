import AppKit
import ApplicationServices
import PerryBrain
import PerryCore
import PerryGuide

extension AppActionJournal {
    static let shared = AppActionJournal()
}

/// Holds the very control Perry acted on, so undo can never land on a look-alike.
final class AXUndoControl: AppUndoTarget, @unchecked Sendable {
    private static let fieldRoles: Set<String> = ["AXTextField", "AXTextArea"]
    private static let knownRoles: Set<String> = fieldRoles.union([
        "AXCheckBox", "AXButton", "AXRadioButton", "AXPopUpButton", "AXMenuButton",
        "AXComboBox", "AXLink", "AXSlider", "AXMenuItem",
    ])
    private static let timeout: Float = 0.25

    let element: AXUIElement
    let pid: pid_t
    let role: String
    let label: String?
    private let owner: AXUIElement?
    private let windowTitle: String?
    private let document: String?

    private init(_ element: AXUIElement, pid: pid_t) {
        AXUIElementSetMessagingTimeout(element, Self.timeout)
        self.element = element
        self.pid = pid
        role = AXQuery.string(element, kAXRoleAttribute) ?? ""
        label = Self.label(element, role: role)
        owner = AXQuery.element(element, kAXWindowAttribute)
        windowTitle = owner.flatMap { AXQuery.string($0, kAXTitleAttribute) }
        document = owner.flatMap { AXQuery.string($0, kAXDocumentAttribute) }
    }

    static func at(_ point: CGPoint, pid: pid_t) -> AXUndoControl? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, timeout)
        guard let hit = AXQuery.hit(app, at: point) else { return nil }
        var element = hit
        for _ in 0..<3 {
            if knownRoles.contains(AXQuery.string(element, kAXRoleAttribute) ?? "") { break }
            guard let parent = AXQuery.element(element, kAXParentAttribute) else { break }
            element = parent
        }
        let known = knownRoles.contains(AXQuery.string(element, kAXRoleAttribute) ?? "")
        return AXUndoControl(known ? element : hit, pid: pid)
    }

    static func focused(pid: pid_t) -> AXUndoControl? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, timeout)
        return AXQuery.element(app, kAXFocusedUIElementAttribute).map { AXUndoControl($0, pid: pid) }
    }

    var isField: Bool { Self.fieldRoles.contains(role) }
    var isToggle: Bool { role == "AXCheckBox" }
    var quotedLabel: String { label.map { "“\($0.prefix(60))”" } ?? "an unnamed control" }

    /// Web fields and Finder names are excluded: a written value can read back without the page or file changing.
    var isRestorable: Bool {
        guard owner != nil, isField || isToggle else { return false }
        if NSRunningApplication(processIdentifier: pid)?.bundleIdentifier == "com.apple.finder" { return false }
        if AXQuery.string(element, kAXSubroleAttribute) == kAXSecureTextFieldSubrole { return false }
        if let label, PreparedText.isSensitive(label) { return false }
        var parent = AXQuery.element(element, kAXParentAttribute)
        for _ in 0..<40 {
            guard let current = parent else { return true }
            if AXQuery.string(current, kAXRoleAttribute) == "AXWebArea" { return false }
            parent = AXQuery.element(current, kAXParentAttribute)
        }
        return false
    }

    func value() -> String? {
        guard isRestorable else { return nil }
        if isToggle { return (AXQuery.raw(element, kAXValueAttribute) as? NSNumber)?.stringValue }
        return AXQuery.string(element, kAXValueAttribute)
    }

    private func liveValue() -> String? {
        guard NSRunningApplication(processIdentifier: pid)?.isTerminated == false, let owner,
              let window = AXQuery.element(element, kAXWindowAttribute), CFEqual(window, owner),
              AXQuery.string(window, kAXTitleAttribute) == windowTitle,
              AXQuery.string(window, kAXDocumentAttribute) == document,
              AXQuery.string(element, kAXRoleAttribute) == role, Self.label(element, role: role) == label else { return nil }
        return value()
    }

    func currentValue() async -> String? { liveValue() }

    func restore(_ value: String, ifCurrent expected: String) async -> Bool {
        guard liveValue()?.utf8.elementsEqual(expected.utf8) == true, ToolContext.mayDispatch else { return false }
        if isToggle {
            InputDispatch.perform(element, kAXPressAction as CFString)
        } else {
            InputDispatch.set(element, kAXValueAttribute as CFString, value as CFString)
        }
        return true
    }

    func isSameControl(as other: any AppUndoTarget) -> Bool {
        (other as? AXUndoControl).map { CFEqual($0.element, element) } ?? false
    }

    private static func label(_ element: AXUIElement, role: String) -> String? {
        for attribute in [kAXTitleAttribute, kAXDescriptionAttribute] {
            if let text = AXQuery.string(element, attribute), !text.isEmpty { return text }
        }
        if let title = AXQuery.element(element, kAXTitleUIElementAttribute) {
            return AXQuery.string(title, kAXValueAttribute) ?? AXQuery.string(title, kAXTitleAttribute)
        }
        return AXQuery.string(element, kAXPlaceholderValueAttribute)
    }
}

/// Reads the controls an action is about to touch, then records what really changed once it has run.
struct AppUndoCapture: Sendable {
    struct Step: Sendable {
        let action: ComputerAction
        var point: CGPoint?
        var label: String?
    }

    private enum Item: Sendable {
        case watch(AXUndoControl, before: String, unchanged: String?)
        case irreversible(String)
    }

    private let pid: pid_t?
    private var items: [Item] = []

    init(_ steps: [Step], pid: pid_t?) {
        self.pid = pid
        var last: AXUndoControl?
        for step in steps {
            add(step, last: &last)
        }
    }

    private mutating func add(_ step: Step, last: inout AXUndoControl?) {
        let hit = pid.flatMap { pid in step.point.flatMap { AXUndoControl.at($0, pid: pid) } }
        func target() -> AXUndoControl? {
            hit ?? last.flatMap { $0.isField ? $0 : nil } ?? pid.flatMap { AXUndoControl.focused(pid: $0) }
        }
        let name = hit?.quotedLabel ?? step.label.map { "“\($0.prefix(60))”" }
        switch step.action {
        case .click, .doubleClick:
            last = hit
            let summary = "clicked \(name ?? "a point")"
            if let hit, hit.isField { watch(hit, otherwise: nil, unchanged: nil) }
            else if let hit, hit.isToggle { watch(hit, otherwise: summary, unchanged: summary) }
            else { items.append(.irreversible(summary)) }
        case .type:
            let control = target()
            let summary = "typed into \(control?.quotedLabel ?? name ?? "a field")"
            watch(control, otherwise: summary, unchanged: summary)
        case .setValue:
            let summary = "changed \(name ?? "a control")"
            watch(hit, otherwise: summary, unchanged: summary)
        case .press(let keys, _):
            addKeys(keys.split(separator: "+").map(String.init), control: target())
        case .drag:
            items.append(.irreversible("dragged something"))
        case .rightClick, .scroll:
            break
        }
    }

    private mutating func addKeys(_ keys: [String], control: AXUndoControl?) {
        let keys = keys.map { $0.lowercased() }
        let summary = "pressed \(keys.joined(separator: "+"))"
        if keys.contains("return") || keys.contains("enter") {
            items.append(.irreversible(summary))
        } else if keys.count > 1, ["cmd", "command"].contains(keys[0]), ["a", "c"].contains(keys.last) {
            return
        } else if keys.count > 1 {
            watch(control, otherwise: summary, unchanged: summary)
        } else {
            let edits = keys[0].count == 1 || ["delete", "backspace", "space", "forwarddelete"].contains(keys[0])
            watch(control, otherwise: edits ? summary : nil, unchanged: nil)
        }
    }

    private mutating func watch(_ control: AXUndoControl?, otherwise: String?, unchanged: String?) {
        guard let control, let before = control.value() else {
            if let otherwise { items.append(.irreversible(otherwise)) }
            return
        }
        let seen = items.contains {
            if case .watch(let other, _, _) = $0 { return other.isSameControl(as: control) }
            return false
        }
        if !seen { items.append(.watch(control, before: before, unchanged: unchanged)) }
    }

    func record(runID: UUID, succeeded: Bool, journal: AppActionJournal = .shared) {
        let app = Self.appName(pid)
        let doubt = succeeded ? "" : " (the step failed, so check it)"
        for item in items {
            switch item {
            case .irreversible(let summary):
                journal.record(AppActionEntry(appName: app, summary: summary + doubt, change: .irreversible), run: runID)
            case .watch(let control, let before, let unchanged):
                if let after = control.value(), after != before {
                    journal.record(AppActionEntry(
                        appName: app, summary: control.quotedLabel,
                        change: .value(before: before, after: after, target: control)
                    ), run: runID)
                } else if succeeded, let unchanged {
                    journal.record(AppActionEntry(appName: app, summary: unchanged, change: .irreversible), run: runID)
                }
            }
        }
    }

    /// The control must be found before the plan acts, while it is still where the plan read it.
    static func planStep(_ action: VerifiedAction, _ control: VerifiedControl, pid: pid_t) -> AppActionEntry {
        let name = "“\(control.label.prefix(60))”"
        let app = appName(pid)
        switch action {
        case .click:
            if control.role == "AXCheckBox", let before = control.value, ["0", "1"].contains(before),
               let target = AXUndoControl.at(CGPoint(x: control.frame.midX, y: control.frame.midY), pid: pid),
               target.role == control.role, target.label == control.label, target.isRestorable {
                return AppActionEntry(appName: app, summary: name, change: .value(before: before, after: before == "0" ? "1" : "0", target: target))
            }
            return AppActionEntry(appName: app, summary: "clicked \(name)", change: .irreversible)
        case .setValue(let text):
            let center = CGPoint(x: control.frame.midX, y: control.frame.midY)
            guard let before = control.value, let target = AXUndoControl.at(center, pid: pid),
                  target.role == control.role, target.label == control.label, target.isRestorable else {
                return AppActionEntry(appName: app, summary: "changed \(name)", change: .irreversible)
            }
            return AppActionEntry(appName: app, summary: name, change: .value(before: before, after: text, target: target))
        }
    }

    private static func appName(_ pid: pid_t?) -> String {
        pid.flatMap { NSRunningApplication(processIdentifier: $0)?.localizedName } ?? ""
    }
}

/// Notes changes made by tools that keep no undo record, so "undo that" names them instead of skipping the run.
@MainActor
final class AppUndoObserver {
    private static let recordedElsewhere: Set<String> = [
        NamedStepsTool.name, VerifiedPlanTool.name, AppTools.launchName, AppUndoTool.name,
    ]

    private let runID: UUID
    private let host: PerryToolHost
    private var pending: [String: String] = [:]

    init(runID: UUID, goal: String, host: PerryToolHost) {
        self.runID = runID
        self.host = host
        AppActionJournal.shared.begin(run: runID, goal: goal)
    }

    func observe(_ event: AgentLoopEvent) {
        switch event {
        case .toolCallStarted(let call):
            guard !Self.recordedElsewhere.contains(call.name), !ToolGate.observeTools.contains(call.name),
                  !ToolGate.drawTools.contains(call.name),
                  host.spec(named: call.name)?.readOnly == false else { return }
            pending[call.id] = ToolWords.within(call)
        case .toolCallFinished(let result):
            guard let step = pending.removeValue(forKey: result.callID), !result.isError else { return }
            AppActionJournal.shared.record(
                AppActionEntry(appName: "", summary: step, change: .irreversible), run: runID
            )
        default:
            break
        }
    }
}

struct AppUndoTool: ToolExecutor {
    static let name = "app.undo"
    let selected: AppActionRun
    let journal: AppActionJournal

    var spec: ToolSpec {
        ToolSpec(
            name: Self.name, description: "Put back Perry's last app changes.",
            inputSchema: .object(["type": .string("object")]), tier: .orange, surfaces: [.agent]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard !context.unattended else { return .text(call.id, "Undo needs you here.", isError: true) }
        guard journal.matches(selected) else { throw ScreenError.targetMismatch }
        let report = await AppUndoEngine.undo(selected) {
            try await context.checkContinuation()
            guard context.allowsDispatch, journal.matches(selected) else { throw CancellationError() }
        }
        journal.remove(report.settled, run: selected.id)
        if !report.unconfirmed.isEmpty { return .unresolved(call.id, report.message) }
        return .text(call.id, report.message)
    }
}

/// Drives the one undo call through the ordinary agent loop, so approval, Pause and Stop apply. No model is involved.
struct AppUndoProvider: ModelProvider {
    let id: ProviderID = "perry-undo"
    let displayName = "Undo"
    let capabilities: ModelCapabilities = [.tools, .streaming]

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let result = request.messages.lazy.compactMap { message -> String? in
            guard case .toolResult(_, let content, let isError) = message else { return nil }
            if isError { return "I didn’t undo anything." }
            return content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: "\n")
        }.first
        return AsyncThrowingStream { continuation in
            if let result {
                continuation.yield(.textDelta(result))
                continuation.yield(.done(.endTurn))
            } else {
                continuation.yield(.toolCall(ToolCall(id: UUID().uuidString, name: AppUndoTool.name, arguments: .object([:]))))
                continuation.yield(.done(.toolUse))
            }
            continuation.finish()
        }
    }

    func warm() async {}
}

enum AppUndoTurn {
    case answer(String)
    case run(AppActionRun)

    init(_ request: AppUndoRequest, journal: AppActionJournal = .shared) {
        guard let run = journal.run(matching: request.target) else {
            let what = request.target.map { "for “\($0)”" } ?? "since I started"
            self = .answer("I have no app changes \(what) to undo. File changes from a task can be undone from that task.")
            return
        }
        if run.entries.contains(where: \.isReversible) {
            self = .run(run)
        } else {
            var report = AppUndoReport()
            report.notUndoable = run.entries.reversed().map(\.name)
            self = .answer(report.message)
        }
    }

    static func host(for run: AppActionRun, journal: AppActionJournal = .shared) -> PerryToolHost {
        PerryToolHost(executors: [AppUndoTool(selected: run, journal: journal)])
    }

    static func approve(_ run: AppActionRun) -> @Sendable (ToolCall, ToolSpec) async -> ToolApproval {
        { _, _ in await confirm(run) ? .approvedOnce : .denied }
    }

    @MainActor
    private static func confirm(_ run: AppActionRun) async -> Bool {
        func list(_ entries: [AppActionEntry]) -> String {
            var seen = Set<String>()
            return entries.reversed().map(\.name).filter { seen.insert($0).inserted }.joined(separator: "\n")
        }
        var detail = "I’ll put back:\n" + list(run.entries.filter(\.isReversible))
        let rest = list(run.entries.filter { !$0.isReversible })
        if !rest.isEmpty { detail += "\n\nI can’t undo:\n" + rest }
        detail += "\n\nAnything you changed since stays as it is."
        let confirmation = NotchConfirmation(
            title: "Undo my changes?", detail: detail, confirmTitle: "Undo", cancelTitle: "Keep them"
        )
        return await withTaskCancellationHandler {
            guard !Task.isCancelled else { return false }
            return await confirmation.confirm()
        } onCancel: {
            Task { @MainActor in confirmation.cancel() }
        }
    }
}
