import AppKit
import Foundation
import os
import PerryBrain
import PerryCore
import PerryGuide
import PerryRuntimes

typealias LocateTarget = @Sendable (_ description: String, _ screenshot: Data, _ windowSize: CGSize, _ candidates: [ClickGrounder.Candidate], _ accepts: @escaping @Sendable (CGPoint) -> Bool) async throws -> ClickGrounder.Located

struct UITools {
    let workers: ScreenWorkerService
    let lease: ForegroundWorkerLease?
    let observations: AgentObservationStore
    var onActuation: (@Sendable (CGPoint, String?) -> Void)?
    var locate: LocateTarget?

    var executors: [any ToolExecutor] {
        let worker = ToolWorkerContext(workers: workers, lease: lease, observations: observations)
        return UIToolDefinition.all.map {
            UIToolExecutor(definition: $0, worker: worker, onActuation: onActuation, locate: locate)
        } + [UIStepsExecutor(worker: worker, onActuation: onActuation)]
    }

    static func headline(forTool name: String, target: String?) -> String? {
        if name == UIStepsExecutor.name { return "Do these steps in this app?" }
        return UIToolDefinition.all.first { $0.name == name }?.headline(target)
    }
}

private enum UIClickKind: String {
    case click = "ui.click"
    case doubleClick = "ui.doubleclick"
    case rightClick = "ui.rightclick"

    func operation(_ target: ComputerTarget) -> ComputerAction.Operation {
        switch self {
        case .click: .click(target)
        case .doubleClick: .doubleClick(target)
        case .rightClick: .rightClick(target)
        }
    }
}

enum PostActionSettle: Equatable {
    case click
    case key

    static let quiet = Duration.milliseconds(40)
    static let limit = Duration.milliseconds(400)

    init?(_ operation: ComputerAction.Operation) {
        switch operation {
        case .click, .doubleClick, .rightClick: self = .click
        case .pressKey, .hotkey: self = .key
        case .steps(let operations):
            guard let last = operations.last, let settle = Self(last) else { return nil }
            self = settle
        default:
            return nil
        }
    }

    var firstChange: Duration { self == .click ? .milliseconds(200) : .milliseconds(150) }
}

struct SettleWatch: Sendable {
    let changes: AXAppChangeMonitor
    let mark: Int
    let policy: PostActionSettle

    static func arm(_ operation: ComputerAction.Operation, pid: pid_t?) -> SettleWatch? {
        guard let policy = PostActionSettle(operation), let pid else { return nil }
        let changes = AXAppChangeMonitor()
        guard let mark = changes.arm(pid: pid) else { return nil }
        return SettleWatch(changes: changes, mark: mark, policy: policy)
    }

    func wait() async {
        defer { changes.release() }
        _ = await changes.settle(since: mark, firstChange: policy.firstChange, quiet: PostActionSettle.quiet, limit: PostActionSettle.limit)
    }

    func release() {
        changes.release()
    }
}

private struct UIPlan: Sendable {
    var operation: ComputerAction.Operation
    var bundleID: String?
    var actuation: ComputerCoordinates?
    var actuationLabel: String?
    var note: String?
    var reportsWindow = true
    var requiresSnapshotToken = false
}

private struct UIPlanRequest: Sendable {
    let arguments: JSONValue
    let runID: UUID
    let observations: AgentObservationStore
    let locate: LocateTarget?
    let sawLatest: Bool

    var namesTarget: Bool { ["elementID", "x", "y", "label", "describe"].contains { (arguments[$0] ?? .null) != .null } }
}

private struct ToolResolutionError: Error {
    let message: String
}

private struct UIToolDefinition: Sendable {
    typealias Plan = @Sendable (UIPlanRequest) async -> Result<UIPlan, ToolResolutionError>

    let name: String
    let description: String
    let schema: JSONValue
    let headline: @Sendable (String?) -> String
    let plan: Plan

    static let all: [UIToolDefinition] = [
        click(.click, verb: "Click", headline: { $0.map { "Click “\($0)”?" } ?? "Click here?" }),
        click(.doubleClick, verb: "Double-click", headline: { $0.map { "Double-click “\($0)”?" } ?? "Double-click here?" }),
        click(.rightClick, verb: "Right-click", headline: { $0.map { "Right-click “\($0)”?" } ?? "Right-click here?" }),
        UIToolDefinition(
            name: "ui.type",
            description: "Type text into an element or point, without moving the user's cursor. With no target, type into the field that already has focus. The text goes in at the insertion point and does not replace selected text; to replace a native field's text, use ui.setValue.",
            schema: objectSchema(["text": .object(["type": .string("string")])], required: ["text"], target: true),
            headline: { _ in "Type into this field?" },
            plan: { request in
                let arguments = request.arguments
                guard let text = arguments["text"]?.stringValue else {
                    return .failure(ToolResolutionError(message: "missing text"))
                }
                if !request.namesTarget {
                    return .success(UIPlan(
                        operation: .typeText(text: text, target: nil),
                        bundleID: arguments["bundleID"]?.stringValue
                    ))
                }
                return await resolveTarget(request).map { resolved in
                    UIPlan(
                        operation: .typeText(text: text, target: windowPixels(resolved.target, request)),
                        bundleID: resolved.bundleID,
                        actuation: resolved.target.point,
                        actuationLabel: resolved.target.label,
                        note: resolved.note
                    )
                }
            }
        ),
        UIToolDefinition(
            name: "ui.setValue",
            description: "Replace an element's whole value in one step: a native text field's text, a pop-up menu's chosen item, a slider or stepper. On a Finder file name (not being edited) it renames the file; give the full new name with its extension. Not for web pages: for a web input, click it and use ui.type; for a web dropdown, click it, then pick with ui.key (down, return), because setting it directly makes macOS ask the user for Automation access.",
            schema: objectSchema([
                "elementID": .object(["type": .string("string"), "description": .string("From the latest screen.observe: an id like e12 from elements, or for a control in controls the view number and its bracket number, like 3:12")]),
                "value": .object(["type": .string("string")]),
                "bundleID": .object(["type": .string("string"), "description": .string("App to claim and target")]),
            ], required: ["elementID", "value"]),
            headline: { $0.map { "Change “\($0)”?" } ?? "Change this field?" },
            plan: { request in
                guard let elementID = request.arguments["elementID"]?.stringValue,
                      let value = request.arguments["value"]?.stringValue else {
                    return .failure(ToolResolutionError(message: "needs elementID and value"))
                }
                return await resolveTarget(request).map { resolved in
                    UIPlan(operation: .setValue(value: value, target: .element(id: resolved.target.id ?? elementID, label: resolved.target.label, point: nil)),
                           bundleID: resolved.bundleID)
                }
            }
        ),
        UIToolDefinition(
            name: "ui.scroll",
            description: "Scroll within an element or window.",
            schema: objectSchema([
                "direction": .object(["type": .string("string"), "enum": .array(directions.map { .string($0) })]),
                "amount": .object(["type": .string("integer"), "description": .string("Scroll units (default 3)")]),
            ], required: ["direction"], target: true),
            headline: { _ in "Scroll this window?" },
            plan: { request in
                guard let direction = request.arguments["direction"]?.stringValue.flatMap(ComputerAction.Direction.init(rawValue:)) else {
                    return .failure(ToolResolutionError(message: "direction must be up/down/left/right"))
                }
                let amount = request.arguments["amount"]?.doubleValue.map { Int($0) } ?? 3
                let target = request.namesTarget ? await resolveTarget(request).map(Optional.some) : .success(nil)
                return target.map { resolved in UIPlan(
                    operation: .scroll(direction: direction, amount: amount, by: nil, target: resolved.map { windowPixels($0.target, request) }),
                    bundleID: resolved?.bundleID,
                    actuation: resolved?.target.point,
                    actuationLabel: resolved?.target.label,
                    note: resolved?.note
                ) }
            }
        ),
        UIToolDefinition(
            name: "ui.key",
            description: "Press a key (optionally with modifiers like cmd/shift) in the target app.",
            schema: objectSchema([
                "key": .object(["type": .string("string")]),
                "modifiers": .object(["type": .string("array"), "items": .object(["type": .string("string")])]),
            ].merging(finishSchemaProperties) { own, _ in own }, required: ["key"], target: true),
            headline: { $0.map { "Press \($0)?" } ?? "Press a key?" },
            plan: { request in
                guard let key = request.arguments["key"]?.stringValue else {
                    return .failure(ToolResolutionError(message: "missing key"))
                }
                let modifiers = request.arguments["modifiers"]?.arrayValue?.compactMap(\.stringValue)
                let target = request.namesTarget ? await resolveTarget(request).map(Optional.some) : .success(nil)
                return target.map { resolved in UIPlan(
                    operation: .pressKey(key: key.lowercased(), modifiers: modifiers, target: resolved.map { windowPixels($0.target, request) }),
                    bundleID: resolved?.bundleID,
                    actuation: resolved?.target.point,
                    actuationLabel: resolved?.target.label,
                    note: resolved?.note
                ) }
            }
        ),
        UIToolDefinition(
            name: "ui.hotkey",
            description: "Press a key chord like [cmd, shift, s] in the target app.",
            schema: objectSchema([
                "keys": .object(["type": .string("array"), "items": .object(["type": .string("string")])]),
                "bundleID": .object(["type": .string("string")]),
            ], required: ["keys"]),
            headline: { _ in "Press a keyboard shortcut?" },
            plan: { request in
                let keys = request.arguments["keys"]?.arrayValue?.compactMap(\.stringValue) ?? []
                guard !keys.isEmpty else {
                    return .failure(ToolResolutionError(message: "keys must be a non-empty list"))
                }
                return .success(UIPlan(
                    operation: .hotkey(keys: keys.map { $0.lowercased() }, target: nil),
                    bundleID: request.arguments["bundleID"]?.stringValue,
                    reportsWindow: false
                ))
            }
        ),
        UIToolDefinition(
            name: "ui.drag",
            description: "Drag between two pixels of the latest screen.observe screenshot. Reviewed: drags have unknown effects.",
            schema: objectSchema([
                "fromX": .object(["type": .string("number")]),
                "fromY": .object(["type": .string("number")]),
                "toX": .object(["type": .string("number")]),
                "toY": .object(["type": .string("number")]),
                "bundleID": .object(["type": .string("string")]),
            ], required: ["fromX", "fromY", "toX", "toY"]),
            headline: { _ in "Drag here?" },
            plan: { request in
                let arguments = request.arguments
                guard let fromX = arguments["fromX"]?.doubleValue, let fromY = arguments["fromY"]?.doubleValue,
                      let toX = arguments["toX"]?.doubleValue, let toY = arguments["toY"]?.doubleValue else {
                    return .failure(ToolResolutionError(message: "needs fromX/fromY/toX/toY"))
                }
                let from = screenPoint(fromX, fromY, request)
                let to = screenPoint(toX, toY, request)
                return .success(UIPlan(
                    operation: .drag(
                        from: windowPixels(from, request),
                        to: windowPixels(to, request),
                        durationMilliseconds: nil,
                        steps: nil
                    ),
                    bundleID: arguments["bundleID"]?.stringValue,
                    actuation: to,
                    reportsWindow: false
                ))
            }
        ),
    ]

    private static func click(_ kind: UIClickKind, verb: String, headline: @escaping @Sendable (String?) -> String) -> UIToolDefinition {
        UIToolDefinition(
            name: kind.rawValue,
            description: "\(verb) an element, a point, or a described target without moving the user's cursor. Prefer elementID from screen.observe; use describe for targets missing from the element list.",
            schema: objectSchema(finishSchemaProperties, target: true),
            headline: headline,
            plan: { request in
                await resolveTarget(request, isClick: kind == .click).map { resolved in
                    UIPlan(
                        operation: kind.operation(windowPixels(resolved.target, request)),
                        bundleID: resolved.bundleID,
                        actuation: resolved.target.point,
                        actuationLabel: resolved.target.label,
                        note: resolved.note,
                        requiresSnapshotToken: resolved.requiresSnapshotToken
                    )
                }
            }
        )
    }
}

private let directions = ["up", "down", "left", "right"]

private let targetSchemaProperties: [String: JSONValue] = [
    "elementID": .object(["type": .string("string"), "description": .string("From the latest screen.observe: an id like e12 from elements, or for a control in controls the view number and its bracket number, like 3:12")]),
    "x": .object(["type": .string("number"), "description": .string("Pixel in the latest screen.observe screenshot, from its top-left corner; used when elementID is absent")]),
    "y": .object(["type": .string("number")]),
    "label": .object(["type": .string("string"), "description": .string("Accessible label text to match")]),
    "describe": .object(["type": .string("string"), "description": .string("When the target has no element id: describe it for this Mac's click model. Quote its visible text or name its icon, say where it is relative to nearby controls, and say what it does, e.g. \"gear icon at the top right of the sidebar, opens the action menu\".")]),
    "bundleID": .object(["type": .string("string"), "description": .string("App to claim and target")]),
]

private let finishSchemaProperties: [String: JSONValue] = [
    "doneWhen": .object(["type": .string("string"), "description": .string("For the last call a request needs, when it finishes everything the user asked: exact text that is not in the window yet and will be once it worked, like the new pane's title or the new value. Perry looks for it, tells the user what you put in say, and ends the task without asking you again. Leave out if anything is left to do or to read back, or if you are not sure.")]),
    "say": .object(["type": .string("string"), "description": .string("With doneWhen: one short sentence telling the user it is done")]),
]

private func objectSchema(_ properties: [String: JSONValue], required: [String] = [], target: Bool = false) -> JSONValue {
    var fields: [String: JSONValue] = [
        "type": .string("object"),
        "properties": .object((target ? targetSchemaProperties : [:]).merging(properties) { _, new in new }),
    ]
    if !required.isEmpty {
        fields["required"] = .array(required.map { .string($0) })
    }
    return .object(fields)
}

private struct ResolvedTarget {
    let target: ComputerTarget
    let bundleID: String?
    var note: String?
    var requiresSnapshotToken = false
}

private func staleElement(_ elementID: String) -> ToolResolutionError {
    ToolResolutionError(message: "element \(elementID) is stale or unknown")
}

private func resolveTarget(_ request: UIPlanRequest, isClick: Bool = false) async -> Result<ResolvedTarget, ToolResolutionError> {
    let args = request.arguments
    let observations = request.observations
    if let elementID = args["elementID"]?.stringValue {
        if let snapshot = observations.snapshot(runID: request.runID), let control = snapshot.liveControl(elementID, sawLatest: request.sawLatest) ?? snapshot.liveControl(named: elementID) {
            return .success(ResolvedTarget(target: .element(id: String(control.row), label: control.name.nilIfEmpty, point: nil), bundleID: snapshot.window?.bundleID))
        }
        guard let element = observations.resolveElement(elementID, runID: request.runID) else {
            if let live = observations.liveView(runID: request.runID), LiveRows.number(elementID) != nil {
                if let control = observations.renumbered(elementID, runID: request.runID) {
                    PerfMark.write("steps.renumbered", runID: request.runID)
                    return .success(ResolvedTarget(target: .element(id: String(control.row), label: control.name, point: nil), bundleID: observations.snapshot(runID: request.runID)?.window?.bundleID))
                }
                return .failure(ToolResolutionError(message: "\(elementID) is not from the current view. Numbers change after every action"))
            }
            // Some controls are listed by name alone.
            if let snapshot = observations.snapshot(runID: request.runID), snapshot.live != nil, let name = snapshot.liveOutline.flatMap({ LiveRows.unnumbered(elementID, in: $0) }) {
                return .success(ResolvedTarget(target: .label(name, point: nil), bundleID: snapshot.window?.bundleID))
            }
            return .failure(staleElement(elementID))
        }
        return .success(ResolvedTarget(
            target: .element(id: element.id, label: element.label.nilIfEmpty, point: ComputerCoordinates(x: element.frame.midX, y: element.frame.midY)),
            bundleID: observations.snapshot(runID: request.runID)?.window?.bundleID
        ))
    }
    if let x = args["x"]?.doubleValue, let y = args["y"]?.doubleValue {
        let screen = screenPoint(x, y, request)
        return .success(ResolvedTarget(
            target: args["label"]?.stringValue.map { ComputerTarget.label($0, point: screen) } ?? ComputerTarget.point(screen),
            bundleID: args["bundleID"]?.stringValue
        ))
    }
    if let description = args["describe"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !description.isEmpty {
        return await locateDescribed(description, request, click: isClick)
    }
    if let label = args["label"]?.stringValue {
        return .success(ResolvedTarget(target: .label(label, point: nil), bundleID: args["bundleID"]?.stringValue))
    }
    return .failure(ToolResolutionError(message: "needs elementID, x/y, or label"))
}

private func locateDescribed(_ description: String, _ request: UIPlanRequest, click: Bool) async -> Result<ResolvedTarget, ToolResolutionError> {
    guard let locate = request.locate else {
        return .failure(ToolResolutionError(message: "describe needs this Mac's click model, which isn't downloaded. Use elementID or x/y instead."))
    }
    guard let snapshot = request.observations.snapshot(runID: request.runID),
          let screenshot = snapshot.screenshotData,
          let bounds = snapshot.windowBoundsAX else {
        return .failure(ToolResolutionError(message: "run screen.observe first so there is a screenshot to search"))
    }
    let elements = snapshot.index.entries.map(\.element)
    let wanted = description.lowercased()
    let named = elements.filter { $0.label.count >= 3 && wanted.contains($0.label.lowercased()) }
    let accepts: @Sendable (CGPoint) -> Bool = { point in
        let found = CGPoint(x: bounds.minX + point.x, y: bounds.minY + point.y)
        if let label = ClickGrounder.snapTarget(found, elements: elements, window: bounds)?.label.lowercased(),
           label.count >= 3, wanted.contains(label) {
            return true
        }
        guard named.count == 1, let row = named.first else { return false }
        return abs(found.y - row.frame.midY) <= max(row.frame.height / 2, 8)
    }
    let candidates = click && !PreparedText.isSensitive(description)
        ? snapshot.clickCandidates(bundleID: request.arguments["bundleID"]?.stringValue) : []
    let located: ClickGrounder.Located
    do {
        located = try await locate(description, screenshot, bounds.size, candidates, accepts)
    } catch {
        return .failure(ToolResolutionError(message: "describe: \(error.localizedDescription)"))
    }
    if let id = located.candidateID {
        guard candidates.contains(where: { $0.id == id }), let element = snapshot.index.element(for: id),
              let current = request.observations.snapshot(runID: request.runID),
              current.window == snapshot.window, !current.liveDropped, current.live == nil,
              current.index.element(for: id) == element else { return .failure(staleElement(id)) }
        let point = ComputerCoordinates(x: element.frame.midX, y: element.frame.midY)
        return .success(ResolvedTarget(target: .element(id: element.id, label: element.label, point: point),
                                       bundleID: snapshot.window?.bundleID, requiresSnapshotToken: true))
    }
    let found = CGPoint(x: bounds.minX + located.point.x, y: bounds.minY + located.point.y)
    let element = ClickGrounder.snapTarget(found, elements: elements, window: bounds)
    let point = element.map { CGPoint(x: $0.frame.midX, y: $0.frame.midY) } ?? found
    let shown = snapshot.imageRect(fromScreen: CGRect(origin: point, size: .zero)).origin
    var note = "Found \"\(description)\" at (\(Int(shown.x)), \(Int(shown.y)))"
    if let element { note += " on \(element.role) \"\(element.label)\"" }
    note += located.confident ? "." : ". The click model was unsure, so check the window below before going on."
    let coordinates = ComputerCoordinates(x: point.x, y: point.y)
    return .success(ResolvedTarget(
        target: element.map { ComputerTarget.element(id: $0.id, label: $0.label.nilIfEmpty ?? description, point: coordinates) }
            ?? ComputerTarget.label(description, point: coordinates),
        bundleID: snapshot.window?.bundleID,
        note: note
    ))
}

private func windowPixels(_ target: ComputerTarget, _ request: UIPlanRequest) -> ComputerTarget {
    target.mappingPoint { windowPixels($0, request) }
}

private func windowPixels(_ point: ComputerCoordinates, _ request: UIPlanRequest) -> ComputerCoordinates {
    guard let snapshot = request.observations.snapshot(runID: request.runID), let bounds = snapshot.windowBoundsAX else { return point }
    return ComputerCoordinates(x: (point.x - bounds.minX) * snapshot.driverScale, y: (point.y - bounds.minY) * snapshot.driverScale)
}

private func screenPoint(_ x: Double, _ y: Double, _ request: UIPlanRequest) -> ComputerCoordinates {
    let point = request.observations.screenPoint(fromImage: CGPoint(x: x, y: y), runID: request.runID)
    return ComputerCoordinates(x: point.x, y: point.y)
}

@discardableResult
func bringForward(_ bundleID: String?, observations: AgentObservationStore, context: ToolContext) async -> pid_t? {
    guard !context.unattended else { return nil }
    let window = observations.snapshot(runID: context.runID)?.window
    let target = await MainActor.run { () -> (app: NSRunningApplication, wasActive: Bool)? in
        let app = window.flatMap { NSRunningApplication(processIdentifier: $0.processID) }
            ?? bundleID.flatMap { NSRunningApplication.runningApplications(withBundleIdentifier: $0).first }
        guard let app, app.bundleIdentifier != Bundle.main.bundleIdentifier else { return nil }
        let wasActive = app.isActive
        if let window { raise(window, in: app.processIdentifier) }
        if !wasActive { app.activate() }
        return (app, wasActive)
    }
    guard let target else { return nil }
    if target.wasActive { return target.app.processIdentifier }
    return await waitUntilActive(target.app, within: .milliseconds(300)) ? target.app.processIdentifier : nil
}

@discardableResult
func waitUntilActive(_ app: NSRunningApplication, within timeout: Duration) async -> Bool {
    let gate = ReadinessGate()
    let observation = app.observe(\.isActive, options: [.initial, .new]) { app, _ in
        if app.isActive { gate.open() }
    }
    let timer = Task {
        try? await Task.sleep(for: timeout)
        gate.open()
    }
    await withTaskCancellationHandler { await gate.wait() } onCancel: { gate.open() }
    timer.cancel()
    observation.invalidate()
    return app.isActive
}

final class ReadinessGate: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var isOpen = false

    func wait() async {
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            lock.lock()
            if isOpen {
                lock.unlock()
                cont.resume()
            } else {
                continuation = cont
                lock.unlock()
            }
        }
    }

    func open() {
        lock.lock()
        isOpen = true
        let waiting = continuation
        continuation = nil
        lock.unlock()
        waiting?.resume()
    }
}

@MainActor
private func raise(_ window: ScreenWindowTarget, in pid: pid_t) {
    let app = AXUIElementCreateApplication(pid)
    let match = AXQuery.elements(app, kAXWindowsAttribute).first { AXQuery.string($0, kAXTitleAttribute) == window.title }
    guard let match else { return }
    AXUIElementPerformAction(match, kAXRaiseAction as CFString)
    AXUIElementSetAttributeValue(match, kAXMainAttribute as CFString, kCFBooleanTrue)
}

func observedWindow(_ bundleID: String?, observations: AgentObservationStore, runID: UUID) -> ExecutableAction.WindowIdentity? {
    guard let window = observations.snapshot(runID: runID)?.window,
          let windowID = UInt32(exactly: window.windowID),
          bundleID == nil || bundleID?.caseInsensitiveCompare(window.bundleID) == .orderedSame else { return nil }
    return ExecutableAction.WindowIdentity(
        bundleID: window.bundleID, processID: window.processID, windowID: windowID, connectionGeneration: window.connectionGeneration
    )
}

func requireFrontmost(_ targetPID: pid_t?) async throws {
    guard let targetPID else { return }
    let frontmost = await MainActor.run { NSWorkspace.shared.frontmostApplication?.processIdentifier }
    guard frontmost == targetPID else { throw UIStepsError.targetNotFrontmost }
}

private func windowChanged(_ name: String, step: Int? = nil) -> String {
    "\(name)\(step.map { ": step \($0)" } ?? ""): the window changed since screen.observe, so I didn't act. Run screen.observe again."
}

func targetResources(_ bundleID: String?) -> Set<BackgroundTaskResource> {
    bundleID.map { [.application($0.lowercased())] } ?? []
}

private func verifiedResult(
    _ call: ToolCall, _ result: StepResult, worker: ScreenWorkerHandle,
    observations: AgentObservationStore, runID: UUID, located: String? = nil, settle: SettleWatch? = nil
) async -> ToolResult {
    let message = [located, result.message].compactMap { $0 }.joined(separator: "\n")
    observations.acted(runID: runID)
    if result.success, !Task.isCancelled { await settle?.wait() }
    guard result.success,
          !Task.isCancelled,
          let hint = try? observations.prepareCapture(runID: runID),
          let after = try? await observeWindow(worker: worker, hint: hint, observations: observations, runID: runID) else {
        return .text(call.id, message, isError: !result.success)
    }
    let note = "\(message)\nThe window after this action is below. Element ids are refreshed, so use these ids from now on."
    return ToolResult(callID: call.id, content: [.text(note)] + after)
}

private struct UIToolExecutor: ToolExecutor {
    let definition: UIToolDefinition
    let worker: ToolWorkerContext
    let onActuation: (@Sendable (CGPoint, String?) -> Void)?
    let locate: LocateTarget?

    var spec: ToolSpec {
        ToolSpec(
            name: definition.name,
            description: definition.description,
            inputSchema: definition.schema,
            tier: .yellow,
            surfaces: [.agent],
            requiredCapabilities: [.tools, .vision]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let places = ["fromX", "fromY", "toX", "toY"].compactMap { call.arguments[$0]?.doubleValue }.map { Int(max(0, min($0, 99_999))) }
        if definition.name == "ui.drag", !context.unattended, places.count == 4, let drag = Spot("drag \(places[0]),\(places[1]) to \(places[2]),\(places[3])") {
            return try await NamedStepsTool(worker: worker, onActuation: onActuation).run(StepFeed([.spot(drag)], call: call), context: context)
        }
        let request = UIPlanRequest(arguments: call.arguments, runID: context.runID, observations: worker.observations, locate: locate, sawLatest: context.sawLatestResult)
        let plan: UIPlan
        switch await definition.plan(request) {
        case .success(let built): plan = built
        case .failure(let error): return .text(call.id, "\(definition.name): \(error.message)", isError: true)
        }
        let engagedPID = await bringForward(plan.bundleID, observations: worker.observations, context: context)
        let action = ComputerAction(
            stepID: call.id, operation: plan.operation,
            expectedWindow: observedWindow(plan.bundleID, observations: worker.observations, runID: context.runID),
            requiresSnapshotToken: plan.requiresSnapshotToken
        )
        let onActuation = onActuation
        let observations = worker.observations
        let targetPID = await targetProcessID(plan.bundleID, observations: observations, runID: context.runID)
        let element = call.arguments["elementID"]?.stringValue.flatMap {
            observations.resolveElement($0, runID: context.runID)
        }
        let touched = AppUndoCapture.Step(
            operation: plan.operation,
            point: plan.actuation.map { CGPoint(x: $0.x, y: $0.y) }
                ?? element.map { CGPoint(x: $0.frame.midX, y: $0.frame.midY) },
            label: plan.actuationLabel ?? element?.label
        )
        let live: LiveRoute?
        switch liveState(plan.operation, observations: observations, runID: context.runID, holdsRunWorker: worker.holdsRunWorker(runID: context.runID)) {
        case .legacy: live = nil
        case .live(let route): live = route
        case .needsObserve: return await freshView(call, definition.name, worker: worker, context: context)
        case .keys:
            guard !context.unattended, let steps = NamedKeys.steps(plan.operation) else { return await freshView(call, definition.name, worker: worker, context: context) }
            return try await NamedStepsTool(worker: worker).run(StepFeed(steps, call: NamedKeys.call(call)), context: context, isAtCursor: true)
        case .rejected(let reason): return .text(call.id, "\(definition.name): \(reason)", isError: true)
        }
        return try await recordingUndo([touched], pid: targetPID, runID: context.runID) {
            try await worker.withWorker(runID: context.runID, resources: targetResources(plan.bundleID)) { handle in
            try Task.checkCancellation()
            try await requireFrontmost(engagedPID)
            if let live {
                if let point = plan.actuation {
                    onActuation?(CGPoint(x: point.x, y: point.y), plan.actuationLabel)
                }
                return try await LiveToolRoute.perform(
                    callID: call.id, name: definition.name,
                    message: [plan.note, plan.operation.defaultMessage].compactMap { $0 }.joined(separator: "\n"),
                    actions: live.actions, finish: FinishClaim(call.arguments), settle: plan.reportsWindow ? LiveToolRoute.settle(for: plan.operation) : nil,
                    token: live.token, handle: handle, observations: observations, runID: context.runID
                )
            }
            let settle = plan.reportsWindow ? SettleWatch.arm(plan.operation, pid: targetPID) : nil
            if let point = plan.actuation {
                onActuation?(CGPoint(x: point.x, y: point.y), plan.actuationLabel)
            }
            let result: StepResult
            do {
                result = try await handle.execute(action)
            } catch let error as ScreenDriverError where error == .targetMismatch {
                settle?.release()
                return .text(call.id, windowChanged(definition.name), isError: true)
            }
            guard plan.reportsWindow else { return .text(call.id, result.message, isError: !result.success) }
            return await verifiedResult(call, result, worker: handle, observations: observations, runID: context.runID, located: plan.note, settle: settle)
            }
        }
    }
}

private func recordingUndo(
    _ steps: [AppUndoCapture.Step], pid: pid_t?, runID: UUID, _ body: () async throws -> ToolResult
) async throws -> ToolResult {
    let capture = AppUndoCapture(steps, pid: pid)
    do {
        let result = try await body()
        capture.record(runID: runID, succeeded: !result.isError)
        return result
    } catch {
        capture.record(runID: runID, succeeded: false)
        throw error
    }
}

private struct LiveRoute {
    let token: ScreenLiveViewToken
    let actions: [ScreenLiveAction]
}

private enum LiveState {
    case legacy
    case live(LiveRoute)
    case needsObserve
    /// Plain keys and most shortcuts are ones the live driver has no word for. Perry presses those itself.
    case keys
    case rejected(String)
}

private func liveState(
    _ operation: ComputerAction.Operation, observations: AgentObservationStore, runID: UUID, holdsRunWorker: Bool
) -> LiveState {
    guard let snapshot = observations.snapshot(runID: runID) else { return .legacy }
    guard let token = snapshot.live else { return snapshot.liveDropped ? .needsObserve : .legacy }
    guard holdsRunWorker, let size = snapshot.imageSize else {
        observations.dropLiveView(runID: runID)
        return .needsObserve
    }
    do {
        return .live(LiveRoute(token: token, actions: try LiveToolRoute.actions(for: operation, viewSize: size)))
    } catch LiveToolRouteError.outsideView {
        return .rejected("a point is outside the screenshot, so I sent nothing. Use x and y inside it.")
    } catch {
        if NamedKeys.steps(operation) != nil { return .keys }
        if let problem = LiveToolRoute.problem(operation) { return .rejected("I sent nothing: \(problem).") }
        observations.disableLive(runID: runID)
        return .needsObserve
    }
}

/// Actions that only press keys or type where the cursor is, as steps Perry can do without the driver.
private enum NamedKeys {
    static func steps(_ operation: ComputerAction.Operation) -> [OnePlan.Step]? {
        switch operation {
        case .steps(let operations):
            let steps = operations.compactMap(Self.steps)
            return steps.count == operations.count ? steps.flatMap(\.self) : nil
        case .typeText(let text, nil): return [.type(text)]
        case .pressKey(let key, let modifiers, nil): return chord((modifiers ?? []) + [key])
        case .hotkey(let keys, nil): return chord(keys)
        default: return nil
        }
    }

    /// Without `say`: what these calls promise to see in the window is for the model to check in the picture that comes back.
    static func call(_ call: ToolCall) -> ToolCall {
        ToolCall(id: call.id, name: call.name, arguments: .object(call.arguments.objectValue?.filter { $0.key == "replaces" } ?? [:]))
    }

    private static func chord(_ keys: [String]) -> [OnePlan.Step]? {
        let name = keys.joined(separator: "+")
        return Keys.parse(name) == nil ? nil : [.key(name)]
    }
}

/// The model's view was out of date, so it gets the current one instead of being sent to ask for it.
private func freshView(
    _ call: ToolCall, _ name: String, reason: String = "the window has changed since the view you used", worker: ToolWorkerContext, context: ToolContext
) async -> ToolResult {
    guard let seen = try? await observeFront(worker: worker, context: context) else {
        return .text(call.id, "\(name): \(reason), and I sent nothing. Run screen.observe, then retry.", isError: true)
    }
    return ToolResult(callID: call.id, content: [.text("\(name): \(reason), so I sent nothing. This is the window now. Use its numbers and pixels.")] + seen, isError: true)
}

private enum UIStepsError: LocalizedError {
    case targetNotFrontmost

    var errorDescription: String? {
        "The app I was using is no longer in front, so I stopped."
    }
}

private func targetProcessID(_ bundleID: String?, observations: AgentObservationStore, runID: UUID) async -> pid_t? {
    if let pid = observations.snapshot(runID: runID)?.window?.processID { return pid }
    guard let bundleID else { return nil }
    return await MainActor.run { NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).first?.processIdentifier }
}

struct UIStepsExecutor: ToolExecutor {
    static let name = "ui.steps"

    let worker: ToolWorkerContext
    let onActuation: (@Sendable (CGPoint, String?) -> Void)?

    private struct PlannedStep {
        let operation: ComputerAction.Operation
        let target: ComputerTarget?

        var guardsFocus: Bool {
            switch operation {
            case .click, .doubleClick, .rightClick: target?.point != nil
            case .pressKey: true
            default: false
            }
        }
    }

    var spec: ToolSpec {
        ToolSpec(
            name: Self.name,
            description: "Run several actions in one call when you already know them, then see the window once: for example click a row, press return, type a name, press return. Steps run in order and stop at the first failure. Element ids and pixels are from the latest view and hold through the batch, so end it at a click that opens another screen. The answer shows that screen, so there is no need to observe.",
            inputSchema: objectSchema([
                "bundleID": .object(["type": .string("string"), "description": .string("App to claim and target")]),
                "steps": .object([
                    "type": .string("array"),
                    "maxItems": .number(20),
                    "items": .object([
                        "type": .string("object"),
                        "properties": .object([
                            "action": .object(["type": .string("string"), "enum": .array(["click", "doubleclick", "rightclick", "type", "setValue", "key", "hotkey", "scroll"].map { .string($0) })]),
                            "elementID": .object(["type": .string("string")]),
                            "x": .object(["type": .string("number"), "description": .string("Screenshot pixel, as in ui.click")]),
                            "y": .object(["type": .string("number")]),
                            "text": .object(["type": .string("string"), "description": .string("For type; with no target it goes to the focused field")]),
                            "value": .object(["type": .string("string"), "description": .string("For setValue")]),
                            "key": .object(["type": .string("string"), "description": .string("For key")]),
                            "modifiers": .object(["type": .string("array"), "items": .object(["type": .string("string")]), "description": .string("For key. A click can't hold any")]),
                            "keys": .object(["type": .string("array"), "items": .object(["type": .string("string")]), "description": .string("For hotkey, like [\"cmd\", \"s\"]")]),
                            "direction": .object(["type": .string("string"), "enum": .array(directions.map { .string($0) })]),
                            "amount": .object(["type": .string("number"), "description": .string("lines to scroll, default 3")]),
                        ]),
                        "required": .array([.string("action")]),
                    ]),
                ]),
                "replaces": .object(["type": .string("boolean"), "description": .string("true only if the user asked for words that are already there to be changed or removed")]),
            ].merging(finishSchemaProperties) { own, _ in own }, required: ["steps"]),
            tier: .yellow,
            surfaces: [.agent],
            requiredCapabilities: [.tools, .vision]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard var steps = call.arguments["steps"]?.arrayValue, steps.count <= 20 else {
            return .text(call.id, "ui.steps: needs 1 to 20 steps", isError: true)
        }
        guard !steps.isEmpty else { return await freshView(call, Self.name, reason: "there were no steps", worker: worker, context: context) }
        if !context.unattended, let result = try await runNatively(steps, call: call, context: context) { return result }
        var call = call
        if !context.unattended, worker.holdsRunWorker(runID: context.runID), !worker.observations.isLiveOff(runID: context.runID) {
            switch await refresh(steps, call: call, context: context) {
            case .stale(let result): return result
            case .steps(let same): (steps, call) = (same, ToolCall(id: call.id, name: call.name, arguments: .object((call.arguments.objectValue ?? [:]).merging(["steps": .array(same)]) { $1 })))
            }
        }
        if !context.unattended, let names = Self.namedClicks(steps, in: worker.observations.snapshot(runID: context.runID)?.liveOutline ?? "") {
            let press = (call.arguments.objectValue ?? [:]).merging(["steps": .array(names.map { .string("press \($0)") }), "say": .string("")]) { $1 }
            return try await NamedStepsTool(worker: worker).run(ToolCall(id: call.id, name: NamedStepsTool.name, arguments: .object(press)), context: context)
        }
        if let outline = worker.observations.snapshot(runID: context.runID)?.liveOutline {
            steps = Self.clickingFirst(steps, in: outline)
            call = ToolCall(id: call.id, name: call.name, arguments: .object((call.arguments.objectValue ?? [:]).merging(["steps": .array(steps)]) { $1 }))
        }
        var planned: [PlannedStep] = []
        for (index, step) in steps.enumerated() {
            let request = UIPlanRequest(arguments: step, runID: context.runID, observations: worker.observations, locate: nil, sawLatest: context.sawLatestResult)
            switch await plannedStep(request) {
            case .success(let next): planned.append(next)
            case .failure(let error): return await freshView(call, Self.name, reason: "step \(index + 1): \(error.message)", worker: worker, context: context)
            }
        }
        if !context.unattended, call.arguments["replaces"]?.boolValue != true, let objection = losesText(planned.map(\.operation), context: context) {
            return .text(call.id, "I sent nothing: \(objection)", isError: true)
        }
        let bundleID = call.arguments["bundleID"]?.stringValue ?? worker.observations.snapshot(runID: context.runID)?.window?.bundleID
        await bringForward(bundleID, observations: worker.observations, context: context)
        let observations = worker.observations
        let onActuation = onActuation
        let targetPID = await targetProcessID(bundleID, observations: observations, runID: context.runID)
        let expectedWindow = observedWindow(call.arguments["bundleID"]?.stringValue, observations: observations, runID: context.runID)
        let batch = ComputerAction.Operation.steps(planned.map(\.operation))
        if !context.unattended, observations.liveView(runID: context.runID) != nil,
           let result = try await splitAtKeys(planned, call: call, context: context) { return result }
        let live: LiveRoute?
        switch liveState(batch, observations: observations, runID: context.runID, holdsRunWorker: worker.holdsRunWorker(runID: context.runID)) {
        case .legacy: live = nil
        case .live(let route): live = route
        case .needsObserve, .keys: return await freshView(call, Self.name, worker: worker, context: context)
        case .rejected(let reason): return .text(call.id, "\(Self.name): \(reason)", isError: true)
        }
        let touched = planned.map {
            AppUndoCapture.Step(operation: $0.operation,
                                point: $0.target?.point.map { CGPoint(x: $0.x, y: $0.y) }, label: $0.target?.label)
        }
        let result: ToolResult
        do { result = try await recordingUndo(touched, pid: targetPID, runID: context.runID) {
            try await worker.withWorker(runID: context.runID, resources: targetResources(bundleID)) { [planned] handle in
            if let live {
                try Task.checkCancellation()
                if onActuation != nil, planned.contains(where: \.guardsFocus) { try await requireFrontmost(targetPID) }
                for step in planned {
                    if let point = step.target?.point { onActuation?(CGPoint(x: point.x, y: point.y), step.target?.label) }
                }
                return try await LiveToolRoute.perform(
                    callID: call.id, name: Self.name, message: batch.defaultMessage,
                    actions: live.actions, finish: FinishClaim(call.arguments), settle: LiveToolRoute.settle(for: batch),
                    token: live.token, handle: handle, observations: observations, runID: context.runID
                )
            }
            guard !context.unattended else {
                let batch = ComputerAction.Operation.steps(planned.map(\.operation))
                try Task.checkCancellation()
                let settle = SettleWatch.arm(batch, pid: targetPID)
                let result: StepResult
                do {
                    result = try await handle.execute(ComputerAction(stepID: call.id, operation: batch, expectedWindow: expectedWindow))
                } catch let error as ScreenDriverError where error == .targetMismatch {
                    settle?.release()
                    return .text(call.id, windowChanged(Self.name), isError: true)
                }
                return await verifiedResult(call, result, worker: handle, observations: observations, runID: context.runID, settle: settle)
            }
            var last: StepResult?
            var settle: SettleWatch?
            for (index, step) in planned.enumerated() {
                try Task.checkCancellation()
                if onActuation != nil, step.guardsFocus { try await requireFrontmost(targetPID) }
                if index == planned.count - 1 {
                    settle = SettleWatch.arm(step.operation, pid: targetPID)
                }
                if let point = step.target?.point {
                    onActuation?(CGPoint(x: point.x, y: point.y), step.target?.label)
                }
                let result: StepResult
                do {
                    var action = ComputerAction(stepID: "\(call.id)-\(index)", operation: step.operation, expectedWindow: expectedWindow)
                    action.skipsWindowReport = step.operation.skipsWindowReport(before: index + 1 < planned.count ? planned[index + 1].operation : nil)
                    result = try await handle.execute(action)
                } catch let error as ScreenDriverError where error == .targetMismatch {
                    settle?.release()
                    return .text(call.id, windowChanged(Self.name, step: index + 1), isError: true)
                }
                guard result.success else {
                    settle?.release()
                    return .text(call.id, "ui.steps: step \(index + 1): \(result.message)", isError: true)
                }
                last = result
            }
            guard let last else { return .text(call.id, "ui.steps: needs 1 to 20 steps", isError: true) }
            return await verifiedResult(call, last, worker: handle, observations: observations, runID: context.runID, settle: settle)
            }
        } } catch let error as ScreenDriverError where error.isTargetFact && error != .protectedTarget && !context.unattended {
            result = .text(call.id, "\(Self.name): \(error.localizedDescription)", isError: true)
        }
        guard !context.unattended else { return result }
        let seen = await LiveToolRoute.addingView(to: result) { try await observeFront(worker: worker, context: context) }
        return await LiveToolRoute.addingMenu(to: seen) { await NamedStepsTool.look(runID: context.runID, screenIsChanging: false).text }
    }

    /// Files, pictures and words can be double-clicked and right-clicked by name too, wherever the window says they are.
    /// The places are in pixels of the last picture, or in points of `window` when there is no picture of it.
    private func placed(_ spots: [Spot], context: ToolContext) async -> (spots: [Spot], window: ScreenWindowTarget?) {
        let runID = context.runID, named = spots.filter { $0.control.map { LiveRows.number($0) == nil } == true }
        guard !named.isEmpty else { return (spots, nil) }
        let front = await EnvironmentProbe.frontmostTarget(), seen = worker.observations.snapshot(runID: runID)
        var picture: (window: ScreenWindowTarget, size: CGSize)?
        if let size = seen?.imageSize, size.width > 0, worker.observations.errand(runID: runID).seesPictures, let window = if let seen { await Self.window(of: seen) } else { nil as ScreenWindowTarget? }, window.windowID == front.windowID { picture = (window, size) }
        guard let window = picture?.window ?? VerifiedAXSession.frontTarget(front), picture != nil || named.count == spots.count else { return (spots, nil) }
        for attempt in 0..<3 {
            // Things in a list slide to a new place for a moment after one is added or taken away.
            if attempt > 0 {
                SharedLook.forget()
                try? await Task.sleep(for: .milliseconds(60))
            }
            guard case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID) else { return (spots, nil) }
            let found = named.compactMap { $0.control.flatMap { Self.place(of: $0, in: controls, window: window) } }
            guard found.count == named.count else { return (spots, nil) }
            guard attempt == 2 || found.allSatisfy({ Self.isStill($0, pid: window.processID) }) else { continue }
            PerfMark.write("steps.placed", runID: runID)
            let scale = picture.map { Double($0.size.width) / window.width } ?? 1
            var places = found.makeIterator()
            return (spots.map { spot in
                guard let name = spot.control, LiveRows.number(name) == nil, let place = places.next()?.frame else { return spot }
                var spot = spot
                spot.point = CGPoint(x: ((place.midX - window.x) * scale).rounded(), y: ((place.midY - window.y) * scale).rounded())
                spot.control = nil
                return spot
            }, picture == nil ? window : nil)
        }
        return (spots, nil)
    }

    private static func place(of name: String, in controls: [VerifiedControl], window: ScreenWindowTarget) -> VerifiedControl? {
        let wanted = PreparedText.key(name)
        let called = controls.filter { PreparedText.key($0.label) == wanted || $0.value.map { PreparedText.key($0) == wanted } == true }
        // The same name often shows again in the title and in a pane about the thing itself, to the right of it.
        func order(_ control: VerifiedControl) -> (Int, CGFloat) { (["AXImage", "AXStaticText"].firstIndex(of: control.role) ?? 2, control.frame.minX) }
        let inside = called.filter { $0.frame.midY > window.y + 60 }
        return (inside.isEmpty ? called : inside).min { order($0) < order($1) }
    }

    /// False when another item is where this one was.
    private static func isStill(_ control: VerifiedControl, pid: pid_t) -> Bool {
        guard control.role == kAXImageRole else { return true }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        var hit: AXUIElement?
        guard AXUIElementCopyElementAtPosition(app, Float(control.frame.midX), Float(control.frame.midY), &hit) == .success, let hit, AXQuery.string(hit, kAXRoleAttribute) == kAXImageRole else { return true }
        return [kAXTitleAttribute, kAXDescriptionAttribute].contains { AXQuery.string(hit, $0) == control.label }
    }

    /// Steps at places in the picture, from the middle of a `ui.do` call. The answer holds a view only when the driver had to do them.
    static let maxSpots = 20

    /// `beforeKeys` when keys come next. They wait their turn behind the clicks in the app, so what the last click did needn't be seen first.
    func run(_ spots: [Spot], isFresh: Bool, beforeKeys: Bool = false, callID: String, context: ToolContext) async throws -> ToolResult {
        let (found, window) = await placed(spots, context: context), steps = found.map(\.wire), call = ToolCall(id: callID, name: Self.name, arguments: .object(["steps": .array(steps)]))
        if let result = try await runNatively(steps, in: window, call: call, context: context, isFresh: isFresh, isMidway: true, beforeKeys: beforeKeys) { return result }
        return try await run(window == nil ? call : ToolCall(id: callID, name: Self.name, arguments: .object(["steps": .array(spots.map(\.wire))])), context: context)
    }

    /// Reading by name leaves no view to act in. Pixels from the last picture still hold if the window is the same one at the same
    /// size, and control numbers never do.
    private func refresh(_ steps: [JSONValue], call: ToolCall, context: ToolContext) async -> Refreshed {
        let observations = worker.observations
        let before = observations.snapshot(runID: context.runID)
        guard before?.live == nil, before?.index.entries.isEmpty != false else { return .steps(steps) }
        let usesPixels = steps.contains { ($0["x"] ?? .null) != .null }, usesNumbers = steps.contains { $0["elementID"]?.stringValue.map { LiveRows.number($0) != nil } == true }
        if usesPixels, !usesNumbers, observations.errand(runID: context.runID).seesPictures, let front = await EnvironmentProbe.frontmostTarget().windowID,
           before?.screenshotData == nil || before?.window.map({ $0.windowID != front }) == true {
            PerfMark.write("steps.stale.picture", runID: context.runID)
            return .stale(await NamedStepsTool(worker: worker).show("I sent nothing: those places are from a picture of another window. Take them from this one.\n\n", isError: true, call: call, context: context))
        }
        guard let seen = try? await observeFront(worker: worker, context: context), let now = observations.snapshot(runID: context.runID), now.live != nil else { return .steps(steps) }
        PerfMark.write("steps.refreshed", runID: context.runID)
        let isSame = before?.window?.windowID == now.window?.windowID && before?.imageSize == now.imageSize
        guard usesNumbers || (usesPixels && !isSame) else { return .steps(steps) }
        // The first picture is made for looking at, so the same window can be a different number of pixels across in it.
        if !usesNumbers, let old = before?.imageSize, old.width > 0, let new = now.imageSize, let bounds = before?.windowBoundsAX, let current = now.windowBoundsAX,
           abs(bounds.width - current.width) <= WindowCamera.sizeTolerance, abs(bounds.height - current.height) <= WindowCamera.sizeTolerance,
           before?.window.map({ $0.windowID == now.window?.windowID }) ?? true {
            return .steps(Self.scaled(steps, by: new.width / old.width))
        }
        PerfMark.write("steps.stale.\(usesNumbers ? "numbers" : isSame ? "size" : "window")", runID: context.runID)
        return .stale(ToolResult(callID: call.id, content: [.text("ui.steps: the window has changed since the view you used, so I sent nothing. This is the window now. Use its numbers and pixels.")] + seen, isError: true))
    }

    enum NativeStep: Equatable {
        /// In pixels of the picture the model saw.
        case spot(CGPoint, clicks: Int = 1, held: CGEventFlags = [], button: CGMouseButton = .left)
        /// In the middle of the window when no place was given.
        case scroll(CGPoint?, WindowEyes.Wheel)
        case keys([OnePlan.Step])
    }

    /// Nil unless every step is a click on a spot, a scroll, a key, or typing where the cursor is.
    static func native(_ steps: [JSONValue]) -> [NativeStep]? {
        var result: [NativeStep] = []
        for step in steps {
            guard (step["elementID"] ?? .null) == .null else { return nil }
            if let clicks = ["click": 1, "doubleclick": 2, "rightclick": 1][step["action"]?.stringValue ?? ""] {
                guard let x = step["x"]?.doubleValue, let y = step["y"]?.doubleValue, let held = Keys.flags(step["modifiers"]?.arrayValue?.compactMap(\.stringValue) ?? []) else { return nil }
                result.append(.spot(CGPoint(x: x, y: y), clicks: clicks, held: held, button: step["action"]?.stringValue == "rightclick" ? .right : .left))
                continue
            }
            if step["action"]?.stringValue == "scroll" {
                guard let direction = step["direction"]?.stringValue.flatMap(ComputerAction.Direction.init(rawValue:)), step["modifiers"] == nil else { return nil }
                let place = step["x"]?.doubleValue.flatMap { x in step["y"]?.doubleValue.map { CGPoint(x: x, y: $0) } }
                result.append(.scroll(place, .init(direction: direction, lines: LiveToolRoute.lines(step["amount"]?.doubleValue.map { Int($0) } ?? 3))))
                continue
            }
            guard (step["x"] ?? .null) == .null, (step["y"] ?? .null) == .null, let keys = operation(step).flatMap(NamedKeys.steps) else { return nil }
            if case .keys(let before) = result.last { result[result.count - 1] = .keys(before + keys) } else { result.append(.keys(keys)) }
        }
        return result
    }

    private static func operation(_ step: JSONValue) -> ComputerAction.Operation? {
        switch step["action"]?.stringValue {
        case "type": step["text"]?.stringValue.map { .typeText(text: $0, target: nil) }
        case "key": step["key"]?.stringValue.map { .pressKey(key: $0.lowercased(), modifiers: step["modifiers"]?.arrayValue?.compactMap(\.stringValue), target: nil) }
        case "hotkey": step["keys"]?.arrayValue.map { .hotkey(keys: $0.compactMap { $0.stringValue?.lowercased() }, target: nil) }
        default: nil
        }
    }

    /// The driver lists every control before and after it acts, which clicks on a spot and keys don't need, and in a window that draws its own
    /// contents it takes a second or more to find nothing. Perry does these itself. Nil when nothing was sent and the driver should try.
    /// Places are in points of `placedIn` when it is given, and in pixels of the last picture otherwise.
    private func runNatively(_ steps: [JSONValue], in placedIn: ScreenWindowTarget? = nil, call: ToolCall, context: ToolContext, isFresh: Bool = true, isMidway: Bool = false, beforeKeys: Bool = false) async throws -> ToolResult? {
        let observations = worker.observations, runID = context.runID
        guard let parts = Self.native(steps) else { return nil }
        let seen = observations.snapshot(runID: runID), usesPlaces = parts.contains { switch $0 { case .spot, .scroll(.some, _): true; case .scroll(nil, _), .keys: false } }
        let known = if let placedIn { placedIn } else if let seen { await Self.window(of: seen) } else { nil as ScreenWindowTarget? }
        guard let window = usesPlaces ? known : VerifiedAXSession.frontTarget(await EnvironmentProbe.frontmostTarget()),
              let size = placedIn == nil && seen?.imageSize != nil ? seen?.imageSize : usesPlaces && placedIn == nil ? nil : CGSize(width: window.width, height: window.height), size.width > 0,
              case let picture = placedIn == nil ? seen?.screenshotData : nil, !usesPlaces || placedIn != nil || (picture != nil && observations.errand(runID: runID).seesPictures),
              WindowEyes.isBlind(window.bundleID) || FinishClaim(call.arguments) == nil, !NativeDocumentInput.terminals.contains(window.bundleID),
              await EnvironmentProbe.frontmostTarget().windowID == window.windowID else { return nil }
        if call.arguments["replaces"]?.boolValue != true, let objection = losesText(steps.compactMap { Self.operation($0) ?? .click(.point(ComputerCoordinates(x: 0, y: 0))) }, context: context) {
            return .text(call.id, "I sent nothing: \(objection)", isError: true)
        }
        let tool = NamedStepsTool(worker: worker)
        var receipts: [String] = [], hasMissed = false
        // The driver would only look again and then click the same place. A list that has scrolled is caught by the picture the answer brings.
        func target(_ point: CGPoint, isFirst: Bool) async -> WindowEyes.Target? {
            if isFirst, let spot = await WindowEyes.Target.spot(point, in: window, asSeenIn: picture, picture == nil ? nil : seen?.pixels) { return spot }
            if isFirst { PerfMark.write("steps.looks_different", runID: runID) }
            return await WindowEyes.Target.spot(point, in: window, asSeenIn: nil)
        }
        for (index, part) in parts.enumerated() {
            let isLast = index == parts.count - 1, next = isLast ? nil : parts[index + 1]
            let isBeforeKeys = if case .keys = next { true } else { isLast && beforeKeys }
            switch part {
            case .spot(let pixel, let clicks, let held, let button):
                let receipt = "\(held.isEmpty ? "" : Keys.names(held) + "+")\(button == .right ? "Right-clicked" : clicks == 1 ? "Clicked" : "Double-clicked") at \(Int(pixel.x)), \(Int(pixel.y))"
                let point = CGPoint(x: pixel.x / size.width * window.width, y: pixel.y / size.width * window.width)
                // No picture shows a menu that a right click opened, so a place can only be a guess at what is in it.
                if button == .left, let place = observations.errand(runID: runID).menuAt, case let choices = MenuChoice.choices(near: place, pid: window.processID), !choices.isEmpty {
                    return .text(call.id, "\(receipts.isEmpty ? "I sent nothing" : "Done: \(receipts.joined(separator: " "))\nThen it stopped"): the menu you opened is still open, and the picture doesn't show it. Press one of its choices by name, or key Escape to close it: \(choices.prefix(40).map(\.title).joined(separator: " | "))", isError: true)
                }
                if clicks == 1, held.isEmpty, button == .left, let choice = MenuChoice(at: CGPoint(x: window.x + point.x, y: window.y + point.y), pid: window.processID) {
                    do { receipts.append(try await press(choice, in: window, context: context)) } catch let stopped as NamedStepsTool.Stopped {
                        return .text(call.id, "\(receipts.isEmpty ? "I sent nothing" : "Done: \(receipts.joined(separator: " "))\nThen it stopped"): \(stopped.reason)", isError: true)
                    }
                    if isLast, isMidway { return .text(call.id, receipts.joined(separator: " ")) }
                    if isLast { return await tool.show("Done: \(receipts.joined(separator: " "))\n\n", isError: false, call: call, context: context) }
                    continue
                }
                if !isBeforeKeys, held.isEmpty, button == .left, observations.errand(runID: runID).isDead(pixel, clicks: clicks) {
                    PerfMark.write("steps.dead_spot", runID: runID)
                    return await tool.show("\(receipts.isEmpty ? "I sent nothing" : "Done: \(receipts.joined(separator: " "))\nThen it stopped"): a click at \(Int(pixel.x)), \(Int(pixel.y)) just did nothing. It may already be chosen, or not be a control. Press one of the names below or click somewhere else.\n\n", isError: true, wantsNames: true, call: call, context: context)
                }
                // Its menu floats above the window, so the window itself can look the same.
                func noteMenu() async {
                    let place = CGPoint(x: window.x + point.x, y: window.y + point.y), deadline = ContinuousClock.now + .milliseconds(300)
                    while ContinuousClock.now < deadline, !Task.isCancelled {
                        let choices = MenuChoice.choices(near: place, pid: window.processID)
                        if !choices.isEmpty {
                            observations.menuOpened(at: place, runID: runID)
                            receipts[receipts.count - 1] = "\(receipt). Its menu opened: \(choices.prefix(40).map(\.title).joined(separator: " | ")). Press one by name."
                            return
                        }
                        try? await Task.sleep(for: .milliseconds(10))
                    }
                }
                let spot = await target(point, isFirst: index == 0 && isFresh), unseen = "\(receipt), and nothing visible changed."
                let glance = OSAllocatedUnfairLock<NamedStepsTool.Glance?>(initialState: nil), sofar = "Done: \((receipts + [unseen]).joined(separator: " "))\n\n"
                do {
                    guard let spot else { throw VerifiedAXSession.Failure.windowChanged }
                    try await press(spot, clicks: clicks, held: held, button: button, within: .milliseconds(isBeforeKeys ? 60 : 300), context: context, whenUnseen: {
                        guard isLast, !isMidway, !isBeforeKeys, button == .left else { return }
                        let begun = tool.glance(sofar, isError: false, wantsNames: held.isEmpty, call: call, context: context)
                        glance.withLock { $0 = begun }
                    })
                    glance.withLock { $0 }?.cancel()
                    receipts.append("\(receipt).")
                    if button == .right { await noteMenu() }
                } catch let error as VerifiedPlanError where error.reason == .nothingChanged {
                    if button == .right {
                        receipts.append("\(receipt).")
                        await noteMenu()
                    } else {
                        if !isBeforeKeys, held.isEmpty {
                            observations.missed(pixel, clicks: clicks, runID: runID)
                            hasMissed = true
                        }
                        receipts.append(isBeforeKeys ? "\(receipt)." : unseen)
                    }
                } catch let failure as VerifiedAXSession.Failure {
                    glance.withLock { $0 }?.cancel()
                    PerfMark.write("steps.no_spot.\(spot == nil ? "stale" : "\(failure)")", runID: runID)
                    guard index > 0 else { return nil }
                    return await tool.show("Done: \(receipts.joined(separator: " "))\nThen it stopped, because the window changed. The steps after that were not sent.\n\n", isError: true, call: call, context: context)
                }
                if isLast, isMidway { return .text(call.id, receipts.joined(separator: " ")) }
                if isLast { return await tool.show("Done: \(receipts.joined(separator: " "))\n\n", isError: false, wantsNames: hasMissed, glance: receipts.last == unseen ? glance.withLock { $0 } : nil, call: call, context: context) }
            case .scroll(let pixel, let wheel):
                let point = pixel.map { CGPoint(x: $0.x / size.width * window.width, y: $0.y / size.width * window.width) } ?? CGPoint(x: window.width / 2, y: window.height / 2)
                do {
                    guard let spot = await target(point, isFirst: false) else { throw VerifiedAXSession.Failure.windowChanged }
                    try await press(spot, wheel: wheel, within: .milliseconds(300), context: context)
                    receipts.append("Scrolled \(wheel.direction.rawValue).")
                } catch let error as VerifiedPlanError where error.reason == .nothingChanged {
                    receipts.append("Scrolled \(wheel.direction.rawValue), and nothing moved, so this may be the end of it.")
                } catch is VerifiedAXSession.Failure {
                    PerfMark.write("steps.no_scroll", runID: runID)
                    guard index > 0 else { return nil }
                    return await tool.show("Done: \(receipts.joined(separator: " "))\nThen it stopped, because the window changed. The steps after that were not sent.\n\n", isError: true, call: call, context: context)
                }
                if isLast, isMidway { return .text(call.id, receipts.joined(separator: " ")) }
                if isLast { return await tool.show("Done: \(receipts.joined(separator: " "))\n\n", isError: false, call: call, context: context) }
            case .keys(let keys):
                let result = try await tool.run(StepFeed(keys, call: NamedKeys.call(call)), context: context, screenIsChanging: index > 0, isAtCursor: true, isMidway: !isLast)
                guard !isLast, !result.isError else {
                    return receipts.isEmpty ? result : ToolResult(callID: call.id, content: [.text(receipts.joined(separator: " "))] + result.content, isError: result.isError)
                }
                receipts += result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }
            }
        }
        return nil
    }

    /// The picture that came with the request says where its window was, and not which one it was.
    private static func window(of seen: AgentObservationStore.Snapshot) async -> ScreenWindowTarget? {
        if let window = seen.window { return window }
        guard let bounds = seen.windowBoundsAX, let front = VerifiedAXSession.frontTarget(await EnvironmentProbe.frontmostTarget()),
              abs(front.x - bounds.minX) <= WindowCamera.sizeTolerance, abs(front.y - bounds.minY) <= WindowCamera.sizeTolerance,
              abs(front.width - bounds.width) <= WindowCamera.sizeTolerance, abs(front.height - bounds.height) <= WindowCamera.sizeTolerance else { return nil }
        return front
    }

    /// A choice in a menu that is open. Menus float above the window, so a click sent to the window goes to what is underneath.
    struct MenuChoice {
        let element: AXUIElement
        let title: String

        init?(at point: CGPoint, pid: pid_t) {
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, 0.1)
            var hit: AXUIElement?
            guard AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit) == .success, let hit,
                  AXQuery.string(hit, kAXRoleAttribute) == kAXMenuItemRole else { return nil }
            (element, title) = (hit, AXQuery.string(hit, kAXTitleAttribute) ?? "")
            guard !title.isEmpty, !PreparedText.isSensitive(title) else { return nil }
        }

        /// One of the choices in a menu opened at this place.
        init?(named name: String, near point: CGPoint, pid: pid_t) {
            let choices = Self.choices(near: point, pid: pid), wanted = MenuCommand.key(name)
            let exact = choices.filter { MenuCommand.key($0.title) == wanted }
            // Finder calls the item that opens its tags "Tags… Customise Folder…".
            let found = exact.isEmpty ? choices.filter { MenuCommand.key($0.title).hasPrefix(wanted + " ") } : exact
            guard let first = found.first, Set(found.map(\.title)).count == 1 else { return nil }
            (element, title) = first
        }

        static func choices(near point: CGPoint, pid: pid_t) -> [(element: AXUIElement, title: String)] {
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, 0.1)
            for (x, y) in [(12.0, 12.0), (12.0, -12.0), (-12.0, 12.0)] {
                var hit: AXUIElement?
                guard AXUIElementCopyElementAtPosition(app, Float(point.x + x), Float(point.y + y), &hit) == .success, let hit,
                      let menu = AXQuery.string(hit, kAXRoleAttribute) == kAXMenuRole ? hit : AXQuery.element(hit, kAXParentAttribute),
                      AXQuery.string(menu, kAXRoleAttribute) == kAXMenuRole, let items = AXQuery.batch(menu, [kAXChildrenAttribute])?.first as? [AXUIElement] else { continue }
                let choices = items.compactMap { item in AXQuery.string(item, kAXTitleAttribute).flatMap { $0.isEmpty ? nil : (item, $0) } }
                if !choices.isEmpty { return choices }
            }
            return []
        }

        /// False when it is still open after `limit`. A choice that opens more choices stays open.
        func closes(at point: CGPoint, pid: pid_t, within limit: Duration) async -> Bool {
            if let more = AXQuery.batch(element, [kAXChildrenAttribute])?.first as? [AXUIElement], !more.isEmpty { return false }
            let app = AXUIElementCreateApplication(pid), deadline = ContinuousClock.now + limit
            AXUIElementSetMessagingTimeout(app, 0.1)
            while ContinuousClock.now < deadline, !Task.isCancelled {
                var hit: AXUIElement?
                let answer = AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit)
                if answer != .cannotComplete, hit.flatMap({ AXQuery.string($0, kAXRoleAttribute) }) != kAXMenuItemRole { return true }
                try? await Task.sleep(for: .milliseconds(10))
            }
            PerfMark.mark("steps.menu_stayed")
            return false
        }
    }

    /// In the menu a right click has opened. Nil when it has no such choice.
    func choose(_ name: String, context: ToolContext) async throws -> String? {
        guard let place = worker.observations.errand(runID: context.runID).menuAt else { return nil }
        var found = VerifiedAXSession.frontTarget(await EnvironmentProbe.frontmostTarget())
        // For a moment after a menu opens, macOS counts no window as being in front.
        for _ in 0..<12 where found == nil && !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(20))
            found = VerifiedAXSession.frontTarget(await EnvironmentProbe.frontmostTarget())
        }
        guard let front = found else { return nil }
        guard let choice = MenuChoice(named: name, near: place, pid: front.processID) else {
            let choices = MenuChoice.choices(near: place, pid: front.processID)
            guard !choices.isEmpty else { return nil }
            throw NamedStepsTool.Stopped(reason: "the open menu has no “\(name)”. It has: \(choices.prefix(40).map(\.title).joined(separator: " | ")). key Escape closes it.")
        }
        let request = worker.observations.errand(runID: context.runID).request
        guard NamedStepsTool.removes(choice.title) || !PreparedText.isSensitive(choice.title) || !Set(MenuCommand.words(choice.title)).isDisjoint(with: MenuCommand.words(request)) else {
            throw NamedStepsTool.Stopped(reason: "“\(choice.title)” may send, pay or lose something, and the user didn't ask for it.")
        }
        return try await press(choice, in: front, context: context)
    }

    /// Keys would go to a menu that is open, where Return takes whichever choice they landed on.
    func openMenu(runID: UUID) async -> String? {
        guard let place = worker.observations.errand(runID: runID).menuAt, let pid = await EnvironmentProbe.frontmostTarget().processID, case let choices = MenuChoice.choices(near: place, pid: pid), !choices.isEmpty else { return nil }
        return choices.prefix(40).map(\.title).joined(separator: " | ")
    }

    private func press(_ choice: MenuChoice, in window: ScreenWindowTarget, context: ToolContext) async throws -> String {
        let runID = context.runID, frame = AXQuery.frame(of: choice.element)
        if NamedStepsTool.removes(choice.title), let objection = worker.observations.errand(runID: runID).objection(toRemovingIn: nil) { throw NamedStepsTool.Stopped(reason: objection) }
        try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            onActuation?(frame.map { CGPoint(x: $0.midX, y: $0.midY) } ?? .zero, nil)
            try await context.checkContinuation()
            // An app that goes on to do the work before it answers looks like one that never heard.
            let sent = AXUIElementPerformAction(choice.element, kAXPressAction as CFString)
            guard sent == .success || sent == .cannotComplete else { throw ScreenDriverError.targetMismatch }
            AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "chose “\(choice.title.prefix(60))”", change: .irreversible), run: runID)
            worker.observations.acted(runID: runID)
            PerfMark.write("steps.menu_choice", runID: runID)
            // Until the menu has gone the app hasn't done what was chosen, and the window still shows every choice.
            if let frame, await choice.closes(at: CGPoint(x: frame.midX, y: frame.midY), pid: window.processID, within: .milliseconds(600)) { worker.observations.acted(runID: runID) }
        }
        SharedLook.forget()
        return "Chose \(choice.title)."
    }

    private func press(_ spot: WindowEyes.Target, clicks: Int = 1, held: CGEventFlags = [], button: CGMouseButton = .left, wheel: WindowEyes.Wheel? = nil, within limit: Duration, context: ToolContext, whenUnseen: (@Sendable () -> Void)? = nil) async throws {
        let window = spot.camera.target, runID = context.runID
        let panelItem = wheel == nil && held.isEmpty ? await PanelItem.at(spot.screenPoint, in: window, runID: runID) : nil
        try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            onActuation?(spot.screenPoint, nil)
            try await spot.press(clicks: clicks, held: held, button: button, wheel: wheel, on: panelItem, within: limit, mayContinue: { try await context.checkContinuation() }, didPress: {
                if wheel == nil { AppActionJournal.shared.record(AppUndoCapture.planStep(.click, spot.control, pid: window.processID), run: runID) }
                worker.observations.acted(runID: runID)
                PerfMark.write("steps.spot", runID: runID)
            }, whenUnseen: whenUnseen)
        }
        SharedLook.forget()
    }

    /// Clicks that all give a name, when one of the names has no number in the list. The driver can't press those, and `ui.do` can.
    static func namedClicks(_ steps: [JSONValue], in outline: String) -> [String]? {
        let names = steps.compactMap { step -> String? in
            guard step["action"]?.stringValue == "click", step["modifiers"] == nil, step["x"] == nil, let name = step["elementID"]?.stringValue,
                  LiveRows.number(name) == nil, name.contains(#/\p{L}{2}/#), !name.hasPrefix("_NS:") else { return nil }
            return name.replacing(#/^[0-9]{1,9}:/#, with: "")
        }
        guard !steps.isEmpty, names.count == steps.count, names.contains(where: { LiveRows.row(named: $0, in: outline) == nil }) else { return nil }
        return names
    }

    /// A key sent to a box is a click in the box, then the key.
    static func clickingFirst(_ steps: [JSONValue], in outline: String) -> [JSONValue] {
        steps.flatMap { step -> [JSONValue] in
            guard ["key", "hotkey"].contains(step["action"]?.stringValue), var fields = step.objectValue, let id = fields["elementID"], let row = id.stringValue.flatMap(LiveRows.number)?.row,
                  LiveRows.takesText(row, in: outline) else { return [step] }
            for name in ["elementID", "x", "y"] { fields[name] = nil }
            return [.object(["action": .string("click"), "elementID": id]), .object(fields)]
        }
    }

    private enum Refreshed { case stale(ToolResult), steps([JSONValue]) }

    static func scaled(_ steps: [JSONValue], by scale: Double) -> [JSONValue] {
        steps.map { step in
            guard var fields = step.objectValue else { return step }
            for name in ["x", "y"] { if let value = fields[name]?.doubleValue { fields[name] = .number((value * scale).rounded()) } }
            return .object(fields)
        }
    }

    /// The driver does the steps up to the first typing, or key it has no word for, and Perry does the keys and typing from there. A click
    /// may still be opening the document, and Perry waits for it where the driver refuses.
    private func splitAtKeys(_ planned: [PlannedStep], call: ToolCall, context: ToolContext) async throws -> ToolResult? {
        let before = worker.observations.snapshot(runID: context.runID)
        guard let size = before?.imageSize, let split = planned.indices.first(where: { index in
            let operation = planned[index].operation
            guard NamedKeys.steps(operation) != nil else { return false }
            if case .typeText = operation { return true }
            return (try? LiveToolRoute.actions(for: operation, viewSize: size)) == nil
        }) else { return nil }
        let keys = planned[split...].prefix { NamedKeys.steps($0.operation) != nil }, left = planned.count - split - keys.count
        if split > 0 {
            var first = call.arguments.objectValue ?? [:]
            first["steps"] = .array(Array((first["steps"]?.arrayValue ?? []).prefix(split)))
            for name in ["say", "doneWhen"] { first[name] = nil }
            let result = try await run(ToolCall(id: call.id, name: call.name, arguments: .object(first)), context: context)
            // A click on a canvas changes nothing anyone can read, and the keys after it are why it was made.
            guard !result.isError || result.content.contains(where: { if case .text(let text) = $0 { text.contains(LiveToolRoute.noChange) } else { false } }) else { return result }
        }
        let result = try await NamedStepsTool(worker: worker).run(
            StepFeed(keys.compactMap { NamedKeys.steps($0.operation) }.flatMap(\.self), call: NamedKeys.call(call)), context: context, screenIsChanging: split > 0, isAtCursor: true)
        if left == 0, !result.isError, let finish = FinishClaim(call.arguments), let before = before?.liveRows,
           worker.observations.snapshot(runID: context.runID)?.liveRows?.proves(finish.expect, since: before) == true,
           let objection = worker.observations.markFinished(callID: call.id, text: finish.say, runID: context.runID) {
            return ToolResult(callID: call.id, content: [.text(objection)] + result.content)
        }
        guard left > 0 else { return result }
        let rest = Array((call.arguments.objectValue?["steps"]?.arrayValue ?? []).suffix(left)), now = worker.observations.snapshot(runID: context.runID)
        // Places in a picture still hold while the window is the same one at the same size. Numbers belong to the view they came from.
        if !result.isError, rest.count == left, now?.window?.windowID == before?.window?.windowID, now?.imageSize == before?.imageSize,
           !rest.contains(where: { ($0["elementID"] ?? .null) != .null }) {
            var next = call.arguments.objectValue ?? [:]
            next["steps"] = .array(rest)
            let last = try await run(ToolCall(id: call.id, name: call.name, arguments: .object(next)), context: context)
            return ToolResult(callID: call.id, content: [.text("The first \(planned.count - left) steps were done. Then, for the last \(left):")] + last.content, isError: last.isError)
        }
        return ToolResult(callID: call.id, content: [.text("The last \(left) \(left == 1 ? "step was" : "steps were") not sent, because the window may have changed. Use the view below for them.")] + result.content, isError: result.isError)
    }

    /// Selecting everything and typing, or setting a text box, takes away what the box held.
    private func losesText(_ operations: [ComputerAction.Operation], context: ToolContext) -> String? {
        let observations = worker.observations, errand = observations.errand(runID: context.runID)
        var isAllSelected = false
        for (index, operation) in operations.enumerated() {
            switch operation {
            case .hotkey(let keys, nil) where ["cmd+a", "command+a"].contains(keys.joined(separator: "+")): isAllSelected = true
            case .pressKey("a", let modifiers?, nil) where modifiers.contains(where: ["cmd", "command"].contains): isAllSelected = true
            case .typeText(_, nil), .pressKey(_, _, nil), .hotkey(_, nil):
                let erases = NamedKeys.steps(operation)?.contains { if case .key(let name) = $0 { Keys.parse(name)?.erases == true } else { true } } == true
                guard erases else { continue }
                let pid = observations.snapshot(runID: context.runID)?.window?.processID ?? observations.target(runID: context.runID)?.processID
                // A click earlier in the batch moves the cursor, so what is selected now says nothing.
                let text = isAllSelected ? CursorText.document(pid) : index == 0 ? CursorText.selection(pid) : nil
                if let objection = errand.objection(toLosing: text) { return objection }
                let removes = NamedKeys.steps(operation)?.contains { if case .key(let name) = $0 { Keys.parse(name)?.removes == true } else { false } } == true
                let typesLater = operations[(index + 1)...].contains { if case .typeText = $0 { true } else { false } }
                if removes, !typesLater, text == nil, let objection = errand.objection(toRemovingIn: isAllSelected || index == 0 ? pid.flatMap(Keys.cursorRole) : nil) { return objection }
                isAllSelected = false
            case .setValue(_, let target), .typeText(_, let target?):
                guard let row = target.id.flatMap(LiveRows.number)?.row, let outline = observations.snapshot(runID: context.runID)?.liveOutline else { continue }
                if let objection = errand.objection(toLosing: LiveRows.document(row, in: outline)) { return objection }
            default: isAllSelected = false
            }
        }
        return nil
    }

    private func plannedStep(_ request: UIPlanRequest) async -> Result<PlannedStep, ToolResolutionError> {
        let step = request.arguments
        let targeted = step["elementID"] != nil || (step["x"] != nil && step["y"] != nil)
        var resolved: ResolvedTarget?
        if targeted {
            switch await resolveTarget(request) {
            case .success(let target): resolved = target
            case .failure(let error): return .failure(error)
            }
        }
        let pointer = resolved.map { windowPixels($0.target, request) }
        func planned(_ operation: ComputerAction.Operation) -> Result<PlannedStep, ToolResolutionError> {
            .success(PlannedStep(operation: operation, target: resolved?.target))
        }
        switch step["action"]?.stringValue {
        case "click", "doubleclick", "rightclick":
            guard let pointer else { return .failure(ToolResolutionError(message: "needs elementID or x/y")) }
            if let held = step["modifiers"]?.arrayValue?.compactMap(\.stringValue), !held.isEmpty {
                return .failure(ToolResolutionError(message: "a click can't hold \(held.joined(separator: "+")). To select a range, click its start and then use hotkey steps such as shift+down, or drag across it"))
            }
            switch step["action"]?.stringValue {
            case "doubleclick": return planned(.doubleClick(pointer))
            case "rightclick": return planned(.rightClick(pointer))
            default: return planned(.click(pointer))
            }
        case "type":
            guard let text = step["text"]?.stringValue else { return .failure(ToolResolutionError(message: "type needs text")) }
            return planned(.typeText(text: text, target: pointer))
        case "setValue":
            guard let value = step["value"]?.stringValue, let id = resolved?.target.id else {
                return .failure(ToolResolutionError(message: "setValue needs elementID and value"))
            }
            return planned(.setValue(value: value, target: .element(id: id, label: resolved?.target.label, point: nil)))
        case "key":
            guard let key = step["key"]?.stringValue else { return .failure(ToolResolutionError(message: "key needs key")) }
            return planned(.pressKey(key: key.lowercased(), modifiers: step["modifiers"]?.arrayValue?.compactMap(\.stringValue), target: pointer))
        case "hotkey":
            guard let keys = step["keys"]?.arrayValue?.compactMap(\.stringValue), !keys.isEmpty else { return .failure(ToolResolutionError(message: "hotkey needs keys")) }
            return planned(.hotkey(keys: keys.map { $0.lowercased() }, target: pointer))
        case "scroll":
            guard let direction = step["direction"]?.stringValue.flatMap(ComputerAction.Direction.init(rawValue:)) else {
                return .failure(ToolResolutionError(message: "scroll needs a direction"))
            }
            return planned(.scroll(direction: direction, amount: step["amount"]?.doubleValue.map { Int($0) } ?? 3, by: nil, target: pointer))
        default:
            return .failure(ToolResolutionError(message: "unknown action"))
        }
    }
}

private extension String {
    var nilIfEmpty: String? { isEmpty ? nil : self }
}
