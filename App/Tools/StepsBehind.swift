import AppKit
import PerryBrain
import PerryCore
import PerryGuide

/// The steps of `ui.do` for a task that runs while the user works in another window. The window stays where it is, and what they are
/// typing in stays in front.
struct StepsBehind {
    let worker: ToolWorkerContext

    private typealias Stopped = NamedStepsTool.Stopped
    private static let settleLimit: Duration = .milliseconds(1500), firstReadLimit: Duration = .milliseconds(600), openLimit: Duration = .seconds(5)
    private static let fields: Set<String> = [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole]
    /// These take a value, and so does every field.
    private static let choosers: Set<String> = [kAXPopUpButtonRole, kAXSliderRole, kAXIncrementorRole]

    private struct Look {
        let window: ScreenCapturedWindow
        var elements: [AXElement] { window.accessibilitySnapshotModel?.elements ?? [] }
        /// What it says, whatever ids its controls have this time.
        var text: [String] { elements.map { "\($0.rawRole ?? "") \($0.label ?? "") \(window.values[$0.stableID] ?? "")" } }
    }

    func run(_ steps: [OnePlan.Step], call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let observations = worker.observations, runID = context.runID
        let seen = observations.snapshot(runID: runID), mayReplace = call.arguments["replaces"]?.boolValue == true
        return try await worker.withWorker(runID: runID) { handle in
            var rest = steps[...], receipts: [String] = [], stopped: String?, isProven = false, staleLooks = 0
            do {
                while let step = rest.first {
                    try await context.checkContinuation()
                    let front = NSWorkspace.shared.frontmostApplication, start = ContinuousClock.now
                    defer { staysBehind(front, since: start, context) }
                    let receipt: String, count: Int, isChecked: Bool
                    do {
                        (receipt, count, isChecked) = try await perform(step, then: rest.dropFirst().first, isFirst: receipts.isEmpty, seen: seen, mayReplace: mayReplace, in: handle, context: context)
                    } catch ScreenError.staleTarget where staleLooks < 3 {
                        // A web page replaces its controls when they are first read. Nothing was sent to the old one.
                        staleLooks += 1
                        try await Task.sleep(for: .milliseconds(50))
                        continue
                    }
                    staleLooks = 0
                    receipts.append(receipt)
                    observations.did(receipt, runID: runID)
                    isProven = isChecked
                    rest = rest.dropFirst(count)
                }
            } catch let error as Stopped {
                stopped = error.reason
            } catch let error as ScreenError {
                stopped = error.localizedDescription
            }
            let done = receipts.isEmpty ? steps.isEmpty ? "" : "Nothing was done." : "Done: \(receipts.joined(separator: " "))"
            var told = [done, stopped.map { "\(receipts.isEmpty ? "It" : "Then it") stopped: \($0)" } ?? ""].filter { !$0.isEmpty }.joined(separator: "\n")
            if stopped == nil, isProven, let say = FinishClaim.sentence(call.arguments) {
                guard let open = observations.markFinished(callID: call.id, text: say, afterActing: true, runID: runID) else { return .text(call.id, told) }
                told += "\n\n\(open)"
            }
            switch observations.progress(told, isError: stopped != nil, isUnchanged: !isProven && !steps.isEmpty, runID: runID) {
            case .fine: break
            case .stuck, .repeating: told += "\n\nThis keeps coming back the same, so it doesn't work this way. Try something quite different once, or tell the user what is done and what isn't."
            case .hopeless: told += "\n\nPerry has ended the steps for this task, because they keep coming back to the same place. Tell the user in one sentence what is done and what isn't, without a tool."
            }
            do {
                let hint = try observations.prepareCapture(runID: runID)
                return ToolResult(callID: call.id, content: (told.isEmpty ? [] : [.text(told)]) + (try await observeWindow(worker: handle, hint: hint, observations: observations, runID: runID)), isError: stopped != nil)
            } catch let error as ScreenError {
                return .text(call.id, "\(told)\n\nThe window can't be read now. \(error.localizedDescription)", isError: true)
            }
        }
    }

    private func perform(
        _ step: OnePlan.Step, then next: OnePlan.Step?, isFirst: Bool, seen: AgentObservationStore.Snapshot?, mayReplace: Bool, in handle: ScreenWorkerHandle, context: ToolContext
    ) async throws -> (receipt: String, count: Int, isChecked: Bool) {
        switch step {
        case .open(let app):
            return (try await open(app, in: handle, context: context), 1, true)
        case .menu:
            throw Stopped(reason: "menu commands need the app in front, and the user is working in another one. Use a control in the window, or tell the user this part needs them.")
        case .key(let keys):
            let look = try await look(handle, context)
            try await act(.press(keys, nil), at: nil, called: nil, in: look, handle, context)
            return ("Pressed \(keys).", 1, try await changed(from: look, handle, context))
        case .type(let text):
            let look = try await look(handle, context)
            try await act(.type(text, into: nil), at: nil, called: nil, in: look, handle, context)
            worker.observations.wrote(text, runID: context.runID)
            return (CursorText.receipt(text), 1, true)
        case .press(let name):
            let (look, control) = try await find(name, waits: !isFirst, in: handle, context: context)
            let role = control.rawRole ?? "", label = control.label ?? name
            if let value = Self.value(for: role, next) {
                if Self.fields.contains(role), !mayReplace, role == kAXTextAreaRole, let objection = worker.observations.errand(runID: context.runID).objection(toLosing: look.window.values[control.stableID]) {
                    throw Stopped(reason: objection)
                }
                try await act(.setValue(value, .element(control.stableID)), at: control, called: label, in: look, handle, context)
                if Self.fields.contains(role) { worker.observations.wrote(value, runID: context.runID) }
                return (Self.fields.contains(role) ? CursorText.receipt(value) : "Set \(label) to \(value).", 2, true)
            }
            try allows(label, context)
            try await act(.click(.element(control.stableID)), at: control, called: label, in: look, handle, context)
            let isChanged = try await changed(from: look, handle, context)
            return ("Clicked \(label)\(isChanged ? "" : ", and nothing it says changed").", 1, isChanged)
        case .spot(let spot):
            return (try await use(spot, seen: seen, in: handle, context: context), 1, false)
        }
    }

    /// Some apps come forward by themselves, as when they show a sheet. What the user was in goes back in front, unless they moved on themselves.
    private func staysBehind(_ front: NSRunningApplication?, since start: ContinuousClock.Instant, _ context: ToolContext) {
        guard let front, let now = NSWorkspace.shared.frontmostApplication, now.processIdentifier != front.processIdentifier,
              now.processIdentifier == worker.observations.target(runID: context.runID)?.processID,
              CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: CGEventType(rawValue: ~0)!) > start.duration(to: .now) / .seconds(1) else { return }
        AXUIElementSetAttributeValue(AXUIElementCreateApplication(front.processIdentifier), kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        PerfMark.write("do.stayed_behind", runID: context.runID)
    }

    private static func value(for role: String, _ next: OnePlan.Step?) -> String? {
        switch next {
        case .type(let text) where fields.contains(role) || choosers.contains(role): text
        case .press(let choice) where role == kAXPopUpButtonRole: choice
        default: nil
        }
    }

    // MARK: Finding

    private func look(_ handle: ScreenWorkerHandle, _ context: ToolContext) async throws -> Look {
        let hint = worker.observations.target(runID: context.runID)
        guard hint?.bundleID != nil || hint?.processID != nil else { throw Stopped(reason: "open the app first, so that Perry knows where to work.") }
        let window = try await handle.capture(target: hint, .controls)
        if window.target.windowID != hint?.windowID { worker.observations.setTarget(window.target.hint, runID: context.runID) }
        return Look(window: window)
    }

    /// What the step before this one opened can still be on its way, and a web page lists its controls only after it is first read.
    private func find(_ name: String, waits: Bool, in handle: ScreenWorkerHandle, context: ToolContext) async throws -> (Look, AXElement) {
        let deadline = ContinuousClock.now + (waits ? Self.settleLimit : Self.firstReadLimit)
        // By the id it had in the last list, which says nothing about where it is in this one.
        let known = worker.observations.resolveElement(name, runID: context.runID), wanted = PreparedText.key(known?.label ?? name)
        while true {
            var found: [AXElement] = []
            do {
                let look = try await look(handle, context), usable = look.elements.filter { $0.sensitivity != .secure }
                if let known {
                    found = usable.filter { $0.rawRole == known.role && ($0.label ?? "") == known.label && abs($0.frame.x - known.frame.minX) < 8 && abs($0.frame.y - known.frame.minY) < 8 }
                } else {
                    found = usable.filter { PreparedText.key($0.label ?? "") == wanted }
                    // A control and the words on it or beside it often share a name.
                    let controls = found.filter { ![kAXStaticTextRole, kAXImageRole, kAXGroupRole].contains($0.rawRole ?? "") }
                    if !controls.isEmpty { found = controls }
                }
                if found.count == 1 { return (look, found[0]) }
            } catch let error as ScreenError where error == .noTargetWindow && ContinuousClock.now < deadline {}
            guard ContinuousClock.now < deadline, waits || found.isEmpty else {
                throw Stopped(reason: found.isEmpty ? "nothing here is called “\(known?.label ?? name)” now." : "\(found.count) things here are called “\(name)”. Give the id of the right one instead of its name.")
            }
            try await Task.sleep(for: .milliseconds(50))
        }
    }

    /// The user isn't there to be asked, so only what they asked for may send, pay or remove something.
    private func allows(_ name: String, _ context: ToolContext) throws {
        guard SpokenSteps.isConsequential(name) || PreparedText.isSensitive(name) else { return }
        guard !Set(MenuCommand.words(name)).isDisjoint(with: MenuCommand.words(worker.observations.errand(runID: context.runID).request)) else {
            throw Stopped(reason: "“\(name)” may send, delete, pay or lose something, and the user didn't ask for it.")
        }
    }

    // MARK: Acting

    private func act(_ action: ComputerAction, at control: AXElement?, called name: String?, in look: Look, _ handle: ScreenWorkerHandle, _ context: ToolContext) async throws {
        let point = control.map { CGPoint(x: $0.frame.x + $0.frame.width / 2, y: $0.frame.y + $0.frame.height / 2) }
        let undo = AppUndoCapture([.init(action: action, point: point, label: name)], pid: look.window.target.processID)
        do { try await handle.perform(action) } catch {
            undo.record(runID: context.runID, succeeded: false)
            throw error
        }
        undo.record(runID: context.runID, succeeded: true)
        worker.observations.acted(runID: context.runID)
        PerfMark.write("do.behind", runID: context.runID)
    }

    private func changed(from before: Look, _ handle: ScreenWorkerHandle, _ context: ToolContext) async throws -> Bool {
        let deadline = ContinuousClock.now + .milliseconds(600), text = before.text
        while ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(40))
            // A window that closed is a change as well.
            guard let now = try? await look(handle, context) else {
                try Task.checkCancellation()
                worker.observations.setTarget(ScreenTargetHint(bundleID: before.window.target.bundleID, processID: before.window.target.processID), runID: context.runID)
                return true
            }
            if now.text != text { return true }
        }
        return false
    }

    private func use(_ spot: Spot, seen: AgentObservationStore.Snapshot?, in handle: ScreenWorkerHandle, context: ToolContext) async throws -> String {
        guard spot.held.isEmpty, spot.action != .chase else { throw Stopped(reason: "this needs the window in front, and the user is working in another one.") }
        var aim: ComputerAction.Target?, control: AXElement?, now: Look
        if let name = spot.control {
            let (look, found) = try await find(name, waits: false, in: handle, context: context)
            (now, control, aim) = (look, found, .element(found.stableID))
        } else {
            now = try await look(handle, context)
        }
        let window = now.window.target
        func place(_ point: CGPoint) throws -> CGPoint {
            guard let seen, seen.imageSize != nil, seen.window?.isAt(window) == true else { throw Stopped(reason: "those places are from a picture of another window, or it has moved. Take them from this one.") }
            let onScreen = seen.screenPoint(fromImage: point)
            return CGPoint(x: onScreen.x - window.x, y: onScreen.y - window.y)
        }
        if let point = spot.point {
            let inWindow = try place(point), onScreen = CGPoint(x: inWindow.x + window.x, y: inWindow.y + window.y)
            aim = .point(inWindow)
            control = now.elements.filter { CGRect(x: $0.frame.x, y: $0.frame.y, width: $0.frame.width, height: $0.frame.height).contains(onScreen) && $0.isActionable }
                .min { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
        }
        let action: ComputerAction
        if spot.action == .scroll {
            action = .scroll(.init(rawValue: spot.direction ?? "down") ?? .down, lines: spot.amount ?? 3, aim)
        } else {
            guard let aim else { throw Stopped(reason: "\(spot.told) names no place.") }
            if let label = control?.label { try allows(label, context) }
            switch spot.action {
            case .doubleclick: action = .doubleClick(aim)
            case .rightclick: action = .rightClick(aim)
            case .drag:
                guard let start = spot.point, let end = spot.end else { throw Stopped(reason: "a drag needs two places.") }
                action = .drag(try place(start), try place(end))
            default: action = .click(aim)
            }
        }
        try await act(action, at: control, called: control?.label, in: now, handle, context)
        let isChanged = try await changed(from: now, handle, context)
        return isChanged ? spot.receipt : "\(spot.receipt.dropLast()), and nothing the window says changed. Its picture shows the rest."
    }

    private func open(_ app: String, in handle: ScreenWorkerHandle, context: ToolContext) async throws -> String {
        guard let url = AppTools.app(called: app) else { throw Stopped(reason: "no app is called \(app).") }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = false
        let running: NSRunningApplication
        do { running = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration) } catch { throw Stopped(reason: "\(app) could not be opened. \(error.localizedDescription)") }
        guard let bundleID = running.bundleIdentifier, !NativeDocumentInput.terminals.contains(bundleID) else { throw Stopped(reason: "Perry never works in a terminal, however it is asked.") }
        worker.observations.setTarget(ScreenTargetHint(bundleID: bundleID, processID: running.processIdentifier), runID: context.runID)
        let deadline = ContinuousClock.now + Self.openLimit
        while true {
            if (try? await look(handle, context)) != nil { return "Opened \(QuickPick.appName(bundleID)), behind the user's window." }
            try Task.checkCancellation()
            guard ContinuousClock.now < deadline else { return "Opened \(QuickPick.appName(bundleID)), and it shows no window yet." }
            try await Task.sleep(for: .milliseconds(60))
        }
    }
}
