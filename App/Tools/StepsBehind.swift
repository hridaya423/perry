import AppKit
import os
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

    /// What some of the steps came to.
    private struct Outcome {
        var receipts: [String] = [], stopped: String?, isProven = false
        /// What the window takes only in front.
        var left: ArraySlice<OnePlan.Step> = []
    }

    func run(_ steps: [OnePlan.Step], call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let observations = worker.observations, runID = context.runID, mayReplace = call.arguments["replaces"]?.boolValue == true
        var rest = steps[...], sum = Outcome(), isTurnedDown = false
        while !rest.isEmpty, sum.stopped == nil {
            let isInFront = isTurnedDown || Self.needsFront(rest[rest.startIndex]), group = isTurnedDown ? rest.prefix(2) : rest.prefix { Self.needsFront($0) == isInFront }
            let part = isInFront ? try await inFront(Array(group), mayReplace: mayReplace, context: context)
                : try await behind(group, isFirst: sum.receipts.isEmpty, mayReplace: mayReplace, context: context)
            sum = Outcome(receipts: sum.receipts + part.receipts, stopped: part.stopped, isProven: part.isProven)
            isTurnedDown = !part.left.isEmpty
            rest = rest.dropFirst(group.count - part.left.count)
        }
        let done = sum.receipts.isEmpty ? steps.isEmpty ? "" : "Nothing was done." : "Done: \(sum.receipts.joined(separator: " "))"
        var told = [done, sum.stopped.map { "\(sum.receipts.isEmpty ? "It" : "Then it") stopped: \($0)" } ?? ""].filter { !$0.isEmpty }.joined(separator: "\n")
        if sum.stopped == nil, sum.isProven, let say = FinishClaim.sentence(call.arguments) {
            guard let open = observations.markFinished(callID: call.id, text: say, afterActing: true, runID: runID) else { return .text(call.id, told) }
            told += "\n\n\(open)"
        }
        if observations.progress(told, isError: sum.stopped != nil, isUnchanged: !sum.isProven && !steps.isEmpty, runID: runID).0 != .fine {
            told += "\n\nThis keeps coming back the same, so it doesn't work this way. Try something quite different."
        }
        return try await worker.withWorker(runID: runID) { [told, isError = sum.stopped != nil] handle in
            do {
                let hint = try observations.prepareCapture(runID: runID)
                return ToolResult(callID: call.id, content: (told.isEmpty ? [] : [.text(told)]) + (try await observeWindow(worker: handle, hint: hint, observations: observations, runID: runID)), isError: isError)
            } catch let error as ScreenError {
                return .text(call.id, "\(told)\n\nThe window can't be read now. \(error.localizedDescription)", isError: true)
            }
        }
    }

    private func behind(_ steps: ArraySlice<OnePlan.Step>, isFirst: Bool, mayReplace: Bool, context: ToolContext) async throws -> Outcome {
        let observations = worker.observations, runID = context.runID, seen = observations.snapshot(runID: runID)
        return try await worker.withWorker(runID: runID) { handle in
            var rest = steps, sum = Outcome(), staleSince: ContinuousClock.Instant?
            do {
                while let step = rest.first {
                    try await context.checkContinuation()
                    let front = NSWorkspace.shared.frontmostApplication, start = ContinuousClock.now
                    defer { staysBehind(front, since: start, context) }
                    let receipt: String, count: Int, isChecked: Bool
                    do {
                        (receipt, count, isChecked) = try await perform(step, then: rest.dropFirst().first, isFirst: isFirst && sum.receipts.isEmpty, seen: seen, mayReplace: mayReplace, in: handle, context: context)
                    } catch ScreenError.staleTarget where staleSince.map({ $0.duration(to: .now) < Self.settleLimit }) ?? true {
                        // A web page replaces its controls when they are first read. Nothing was sent to the old one.
                        staleSince = staleSince ?? .now
                        PerfMark.write("do.behind.stale", runID: runID)
                        try await Task.sleep(for: .milliseconds(50))
                        continue
                    }
                    staleSince = nil
                    sum.receipts.append(receipt)
                    observations.did(receipt, runID: runID)
                    sum.isProven = isChecked
                    rest = rest.dropFirst(count)
                }
            } catch let error as Stopped {
                sum.stopped = error.reason
            } catch ScreenError.windowNotInFront {
                sum.left = rest
            } catch let error as ScreenError {
                sum.stopped = error.localizedDescription
            }
            return sum
        }
    }

    // MARK: In front for a moment

    /// Menus, shortcuts and the like do nothing in an app that isn't in front.
    private static func needsFront(_ step: OnePlan.Step) -> Bool {
        switch step {
        case .menu, .key, .hold, .keepText, .pasteText: true
        case .spot(let spot): !spot.held.isEmpty || [.chase, .hover, .tripleclick].contains(spot.action) || spot.endControl != nil
        case .open, .press, .type, .wait, .sum, .find, .file: false
        }
    }

    private static let isTaken = OSAllocatedUnfairLock(initialState: false)

    /// Waits for a pause in the user's typing, brings the window forward, does these steps, and puts back what the user was in.
    private func inFront(_ steps: [OnePlan.Step], mayReplace: Bool, context: ToolContext) async throws -> Outcome {
        let runID = context.runID
        guard let hint = worker.observations.target(runID: runID), let pid = hint.processID else { return Outcome(stopped: "open the app first, so that Perry knows where to work.") }
        while Self.isTaken.withLock({ taken in defer { taken = true }; return taken }) {
            try await context.checkContinuation()
            try await Task.sleep(for: .milliseconds(100))
        }
        defer { Self.isTaken.withLock { $0 = false } }
        let isThere = NSWorkspace.shared.frontmostApplication?.processIdentifier == pid, patience = ContinuousClock.now + Self.patience
        while !isThere, VerifiedAXSession.userIsPressing || CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: CGEventType(rawValue: ~0)!) < 0.7 {
            guard ContinuousClock.now < patience else { return Outcome(stopped: "this part needs the window in front for a moment, and the user hasn't stopped typing for \(Int(Self.patience / .seconds(1))) seconds. Do the rest first, then try it again.") }
            try await context.checkContinuation()
            try await Task.sleep(for: .milliseconds(100))
        }
        let user = NSWorkspace.shared.frontmostApplication, start = ContinuousClock.now
        if !isThere {
            PerfMark.write("do.borrowed_front", runID: runID)
            bringForward(pid, hint)
            let deadline = ContinuousClock.now + .seconds(2)
            while EnvironmentProbe.frontmostTarget().processID != pid {
                guard ContinuousClock.now < deadline else { return Outcome(stopped: "\(QuickPick.appName(hint.bundleID ?? "")) didn't come forward, and this part needs it in front.") }
                try await Task.sleep(for: .milliseconds(20))
            }
        }
        defer {
            // Unless the user has moved on to something themselves.
            if !isThere, let user, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
               CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: .leftMouseDown) > start.duration(to: .now) / .seconds(1) {
                AXUIElementSetAttributeValue(AXUIElementCreateApplication(user.processIdentifier), kAXFrontmostAttribute as CFString, kCFBooleanTrue)
            }
        }
        let call = ToolCall(id: UUID().uuidString, name: NamedStepsTool.name, arguments: .object(["quiet": .bool(true), "replaces": .bool(mayReplace)]))
        let result = try await NamedStepsTool(worker: worker).run(StepFeed(steps, call: call), context: context)
        let text = result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.first ?? ""
        let parts = text.split(separator: "stopped: ", maxSplits: 1), done = parts.first.map(String.init)?.prefixMatch(of: #/Done: (.*)/#).map { String($0.1) }
        let stopped = result.isError ? parts.last.flatMap { $0.split(separator: "\n").first.map(String.init) } ?? "it didn't work." : nil
        worker.observations.setTarget(hint, runID: runID)
        return Outcome(receipts: done.map { [$0] } ?? [], stopped: stopped, isProven: !result.isError && !text.contains("No name changed"))
    }

    private static let patience: Duration = .seconds(90)

    private func bringForward(_ pid: pid_t, _ hint: ScreenTargetHint) {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.5)
        if let window = AXQuery.elements(app, kAXWindowsAttribute).first(where: { AXQuery.windowID($0) == hint.windowID }) { InputDispatch.perform(window, kAXRaiseAction as CFString) }
        InputDispatch.set(app, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    }

    private func perform(
        _ step: OnePlan.Step, then next: OnePlan.Step?, isFirst: Bool, seen: AgentObservationStore.Snapshot?, mayReplace: Bool, in handle: ScreenWorkerHandle, context: ToolContext
    ) async throws -> (receipt: String, count: Int, isChecked: Bool) {
        switch step {
        case .open(let app):
            return (try await open(app, in: handle, context: context), 1, true)
        case .menu, .key, .hold, .keepText, .pasteText:
            throw ScreenError.windowNotInFront
        case .file(let step) where step.action == .attach:
            throw ScreenError.windowNotInFront
        case .find(let text):
            return (await FileFinder(text).told(), 1, true)
        case .file(let step):
            return (try await step.run(in: nil, context: context, asked: worker.observations.errand(runID: context.runID).request), 1, true)
        case .sum(let text):
            guard let answer = Sum.told(text) else { throw ScreenError.windowNotInFront }
            return ("\(text) is \(answer).", 1, true)
        case .wait(let seconds, let text):
            return (try await wait(seconds, for: text, in: handle, context: context), 1, text != nil)
        case .type(let text):
            let look = try await look(handle, context)
            try await worker.leaveToType(text, in: look.window.target.bundleID, context: context)
            try await act(.type(text, into: nil), at: nil, called: nil, in: look, handle, context)
            worker.observations.wrote(text, runID: context.runID)
            return (CursorText.receipt(text), 1, true)
        case .press(let name):
            let (look, control) = try await find(name, waits: !isFirst, in: handle, context: context)
            let role = control.rawRole ?? "", label = control.label ?? name
            if let value = Self.value(for: role, next) {
                if Self.fields.contains(role), !mayReplace, role == kAXTextAreaRole, let objection = worker.observations.errand(runID: context.runID).objection(toLosing: look.window.values[control.stableID]), Leave.objects(objection, runID: context.runID) {
                    throw Stopped(reason: objection)
                }
                try await act(.setValue(value, .element(control.stableID)), at: control, called: label, in: look, handle, context)
                if Self.fields.contains(role) { worker.observations.wrote(value, runID: context.runID) }
                return (Self.fields.contains(role) ? CursorText.receipt(value) : "Set \(label) to \(value).", 2, true)
            }
            try await worker.leave(toPress: label, in: look.window.target.bundleID, context: context)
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
                    if found.isEmpty, let (name, number) = SpotRunner.numbered(name) {
                        let all = usable.filter { PreparedText.key($0.label ?? "") == PreparedText.key(name) && ![kAXStaticTextRole, kAXGroupRole].contains($0.rawRole ?? "") }
                            .sorted { abs($0.frame.y - $1.frame.y) > 4 ? $0.frame.y < $1.frame.y : $0.frame.x < $1.frame.x }
                        if all.indices.contains(number - 1) { found = [all[number - 1]] }
                    }
                }
                if found.count == 1 { return (look, found[0]) }
            } catch let error as ScreenError where error == .noTargetWindow && ContinuousClock.now < deadline {}
            guard ContinuousClock.now < deadline, waits || found.isEmpty else {
                throw Stopped(reason: found.isEmpty ? "nothing here is called “\(known?.label ?? name)” now." : "\(found.count) things here are called “\(name)”. Give the id of the right one instead of its name, or say which from the top, as in \(name) #2.")
            }
            try await Task.sleep(for: .milliseconds(50))
        }
    }

    private func wait(_ seconds: Double, for text: String?, in handle: ScreenWorkerHandle, context: ToolContext) async throws -> String {
        let deadline = ContinuousClock.now + .seconds(min(seconds, 900)), wanted = text.map(PreparedText.key), told = Int(seconds.rounded(.up))
        while true {
            try await context.checkContinuation()
            if let wanted, let look = try? await look(handle, context), look.text.contains(where: { PreparedText.key($0).contains(wanted) }) { return "“\(text ?? "")” came up." }
            guard ContinuousClock.now < deadline else { break }
            try await Task.sleep(for: .milliseconds(250))
        }
        guard let text else { return "Waited \(told) \(told == 1 ? "second" : "seconds")." }
        throw Stopped(reason: "“\(text)” hasn't come up after \(told) seconds.")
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
        var aim: ComputerAction.Target?, control: AXElement?, now: Look
        if let name = spot.control {
            let (look, found) = try await find(name, waits: false, in: handle, context: context)
            (now, control, aim) = (look, found, .element(found.stableID))
        } else {
            now = try await look(handle, context)
        }
        let window = now.window.target
        func place(_ point: CGPoint) throws -> CGPoint {
            guard let seen, seen.imageSize != nil, let old = seen.window, old.windowID == window.windowID, abs(old.width - window.width) <= WindowCamera.sizeTolerance, abs(old.height - window.height) <= WindowCamera.sizeTolerance else {
                throw Stopped(reason: "those places are from a picture of another window, or its size has changed. Take them from this one.")
            }
            let onScreen = seen.screenPoint(fromImage: point)
            return CGPoint(x: onScreen.x - old.x, y: onScreen.y - old.y)
        }
        if let point = spot.point {
            let inWindow = try place(point), onScreen = CGPoint(x: inWindow.x + window.x, y: inWindow.y + window.y)
            aim = .point(inWindow)
            control = now.elements.filter { CGRect(x: $0.frame.x, y: $0.frame.y, width: $0.frame.width, height: $0.frame.height).contains(onScreen) && $0.isActionable }
                .min { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
        }
        let action: ComputerAction
        if spot.action == .scroll {
            action = .scroll(.init(rawValue: spot.direction ?? "down") ?? .down, lines: spot.lines, aim)
        } else {
            guard let aim else { throw Stopped(reason: "\(spot.told) names no place.") }
            if let label = control?.label { try await worker.leave(toPress: label, in: window.bundleID, context: context) }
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
        try ToolContext.requireDispatch()
        do { running = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration) } catch { throw Stopped(reason: "\(app) could not be opened. \(error.localizedDescription)") }
        guard let bundleID = running.bundleIdentifier else { throw Stopped(reason: "\(app) could not be opened.") }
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
