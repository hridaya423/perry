import AppKit
import PerryBrain
import PerryCore
import PerryGuide

/// Clicks and scrolls at places in the last picture, once the window is proven to look there as it did.
struct SpotRunner {
    static let most = 20

    let worker: ToolWorkerContext
    var onActuation: (@Sendable (CGPoint, String?) -> Void)?

    private typealias Stopped = NamedStepsTool.Stopped
    private static let gone = "the window changed. The steps after that were not sent."

    /// What was done, step by step. When a step can't be done it stops there, and says so together with what was done before it.
    /// `beforeKeys` when keys come next. They wait their turn behind the clicks in the app, so what the last click did needn't be seen first.
    func run(_ given: [Spot], isFresh: Bool, beforeKeys: Bool = false, context: ToolContext) async throws -> [String] {
        let observations = worker.observations, runID = context.runID
        let (spots, placedIn) = try await placed(given, context: context)
        let seen = placedIn == nil ? observations.snapshot(runID: runID) : nil, front = EnvironmentProbe.frontmostTarget()
        let usesPlaces = spots.contains { $0.point != nil }
        var found = placedIn
        if found == nil, usesPlaces { found = await window(of: seen) }
        guard let window = found ?? VerifiedAXSession.frontTarget(front), window.windowID == front.windowID,
              !usesPlaces || placedIn != nil || seen?.screenshotData != nil && seen?.window.map({ $0.windowID == window.windowID }) != false else {
            PerfMark.write("steps.stale.picture", runID: runID)
            throw Stopped(reason: "those places are from a picture of another window. Take them from this one.", needsPicture: true)
        }
        guard !NativeDocumentInput.terminals.contains(window.bundleID) else { throw Stopped(reason: "Perry never clicks in a terminal, however it is asked.") }
        let width = placedIn == nil && usesPlaces ? (seen?.imageSize?.width).map(Double.init) ?? window.width : window.width
        guard width > 0 else { throw Stopped(reason: "there is no picture to take places from.", needsPicture: true) }
        var receipts: [String] = []
        func stop(_ reason: String, needsPicture: Bool = true) -> Stopped {
            Stopped(reason: reason, needsPicture: needsPicture, hasActed: !receipts.isEmpty, done: receipts)
        }
        for (index, spot) in spots.enumerated() {
            let point = spot.point.map { CGPoint(x: $0.x / width * window.width, y: $0.y / width * window.width) } ?? CGPoint(x: window.width / 2, y: window.height / 2)
            let isBeforeKeys = beforeKeys && index == spots.count - 1
            if spot.action == .scroll {
                receipts.append(try await scroll(spot, at: point, in: window, stop: stop, context: context))
                continue
            }
            let onScreen = CGPoint(x: window.x + point.x, y: window.y + point.y), clicks = spot.action == .doubleclick ? 2 : 1, isRight = spot.action == .rightclick
            // No picture shows a menu that a right click opened, so a place can only be a guess at what is in it.
            if !isRight, let place = observations.errand(runID: runID).menuAt, case let choices = MenuChoice.choices(near: place, pid: window.processID), !choices.isEmpty {
                throw stop("the menu you opened is still open, and the picture doesn't show it. Press one of its choices by name, or key Escape to close it: \(MenuChoice.told(choices))", needsPicture: false)
            }
            guard let held = Keys.flags(spot.held) else { throw stop("a click can't hold \(spot.held.joined(separator: "+")).") }
            if clicks == 1, held.isEmpty, !isRight, let choice = MenuChoice(at: onScreen, pid: window.processID) {
                do { receipts.append(try await press(choice, in: window, context: context)) } catch let stopped as Stopped { throw stop(stopped.reason) }
                continue
            }
            let place = spot.point ?? point
            if !isBeforeKeys, held.isEmpty, !isRight, observations.errand(runID: runID).isDead(place, clicks: clicks) {
                PerfMark.write("steps.dead_spot", runID: runID)
                throw stop("a click at \(Int(place.x)), \(Int(place.y)) just did nothing. It may already be chosen, or not be a control. Press one of the names below or click somewhere else.")
            }
            let receipt = "\(held.isEmpty ? "" : Keys.names(held) + "+")\(isRight ? "Right-clicked" : clicks == 1 ? "Clicked" : "Double-clicked") at \(Int(place.x)), \(Int(place.y))"
            do {
                try await press(at: point, in: window, asSeenIn: index == 0 && isFresh ? seen : nil, clicks: clicks, held: held, button: isRight ? .right : .left, within: .milliseconds(isBeforeKeys ? 60 : 300), context: context)
                receipts.append("\(receipt).")
            } catch let error as VerifiedPlanError where error.reason == .nothingChanged {
                if !isBeforeKeys, held.isEmpty, !isRight { observations.missed(place, clicks: clicks, runID: runID) }
                receipts.append(isBeforeKeys || isRight ? "\(receipt)." : "\(receipt), and nothing visible changed.")
            } catch let failure as VerifiedAXSession.Failure {
                PerfMark.write("steps.no_spot.\(failure)", runID: runID)
                throw stop(receipts.isEmpty ? "the window looks different at \(Int(place.x)), \(Int(place.y)) now. Take the place from this picture." : Self.gone)
            }
            // The menu floats above the window, so the window itself can look the same.
            if isRight, let choices = await openedMenu(at: onScreen, pid: window.processID) {
                observations.menuOpened(at: onScreen, runID: runID)
                receipts[receipts.count - 1] = "\(receipt). Its menu opened: \(MenuChoice.told(choices)). Press one by name."
            }
        }
        return receipts
    }

    private func scroll(_ spot: Spot, at point: CGPoint, in window: ScreenWindowTarget, stop: (String, Bool) -> NamedStepsTool.Stopped, context: ToolContext) async throws -> String {
        let direction = spot.direction ?? "down"
        // Models often give a scroll in pixels.
        let amount = spot.amount ?? 3, lines = min(max(amount > 50 ? amount / 40 : amount, 1), 50)
        do {
            try await press(at: point, in: window, wheel: .init(direction: .init(rawValue: direction) ?? .down, lines: lines), within: .milliseconds(300), context: context)
            return "Scrolled \(direction)."
        } catch let error as VerifiedPlanError where error.reason == .nothingChanged {
            return "Scrolled \(direction), and nothing moved, so this may be the end of it."
        } catch is VerifiedAXSession.Failure {
            PerfMark.write("steps.no_scroll", runID: context.runID)
            throw stop(Self.gone, true)
        }
    }

    /// Something that moves by itself can be in the way for a moment, and a window can shift as it opens. Nothing has been sent when this tries again.
    private func press(
        at point: CGPoint, in window: ScreenWindowTarget, asSeenIn seen: AgentObservationStore.Snapshot? = nil, clicks: Int = 1, held: CGEventFlags = [], button: CGMouseButton = .left,
        wheel: WindowEyes.Wheel? = nil, within limit: Duration, context: ToolContext
    ) async throws {
        let runID = context.runID
        for attempt in 0... {
            do {
                var spot = seen == nil ? nil : await WindowEyes.Target.spot(point, in: window, asSeenIn: seen?.screenshotData, seen?.pixels)
                if spot == nil {
                    if seen != nil { PerfMark.write("steps.looks_different", runID: runID) }
                    spot = await WindowEyes.Target.spot(point, in: window, asSeenIn: nil)
                }
                guard let spot else { throw VerifiedAXSession.Failure.windowChanged }
                let panelItem = wheel == nil && held.isEmpty ? await PanelItem.at(spot.screenPoint, in: window, runID: runID) : nil
                try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                    onActuation?(spot.screenPoint, nil)
                    try await spot.press(clicks: clicks, held: held, button: button, wheel: wheel, on: panelItem, within: limit, mayContinue: { try await context.checkContinuation() }, didPress: {
                        if wheel == nil { AppActionJournal.shared.record(AppUndoCapture.planStep(.click, spot.control, pid: window.processID), run: runID) }
                        worker.observations.acted(runID: runID)
                        PerfMark.write("steps.spot", runID: runID)
                    })
                }
                SharedLook.forget()
                return
            } catch let failure as VerifiedAXSession.Failure where attempt < 2 && [.controlChanged, .windowChanged].contains(failure) {
                PerfMark.write("steps.spot_again", runID: runID)
                try await Task.sleep(for: .milliseconds(60))
            }
        }
    }

    /// The picture that came with the request says where its window was, and not which one it was.
    private func window(of seen: AgentObservationStore.Snapshot?) async -> ScreenWindowTarget? {
        if let window = seen?.window { return window }
        guard let bounds = seen?.windowBoundsAX, let front = VerifiedAXSession.frontTarget(EnvironmentProbe.frontmostTarget()) else { return nil }
        let edge = WindowCamera.sizeTolerance
        return abs(front.x - bounds.minX) <= edge && abs(front.y - bounds.minY) <= edge && abs(front.width - bounds.width) <= edge && abs(front.height - bounds.height) <= edge ? front : nil
    }

    // MARK: Things with a name

    /// Files, pictures and words can be double-clicked and right-clicked by name too, wherever the window says they are.
    /// The places are in pixels of the last picture, or in points of `window` when there is no picture of it.
    private func placed(_ spots: [Spot], context: ToolContext) async throws -> (spots: [Spot], window: ScreenWindowTarget?) {
        let runID = context.runID, names = spots.compactMap(\.control)
        guard !names.isEmpty else { return (spots, nil) }
        let front = EnvironmentProbe.frontmostTarget(), seen = worker.observations.snapshot(runID: runID)
        var picture: (window: ScreenWindowTarget, width: Double)?
        if let width = seen?.imageSize?.width, width > 0, let window = await window(of: seen), window.windowID == front.windowID { picture = (window, width) }
        guard let window = picture?.window ?? VerifiedAXSession.frontTarget(front), picture != nil || names.count == spots.count else { return (spots, nil) }
        for attempt in 0..<3 {
            // Things in a list slide to a new place for a moment after one is added or taken away.
            if attempt > 0 {
                SharedLook.forget()
                try? await Task.sleep(for: .milliseconds(60))
            }
            guard case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID) else { break }
            let found = names.map { ($0, Self.place(of: $0, in: controls, window: window)) }
            if let (name, _) = found.first(where: { $0.1 == nil }) { throw Stopped(reason: "nothing here is called “\(name)”. Take its place from the picture.", needsPicture: true) }
            guard attempt == 2 || found.allSatisfy({ $0.1.map { Self.isStill($0, pid: window.processID) } == true }) else { continue }
            PerfMark.write("steps.placed", runID: runID)
            let scale = picture.map { $0.width / window.width } ?? 1
            var places = found.compactMap(\.1).makeIterator()
            return (spots.map { spot in
                guard spot.control != nil, let place = places.next()?.frame else { return spot }
                var spot = spot
                spot.point = CGPoint(x: ((place.midX - window.x) * scale).rounded(), y: ((place.midY - window.y) * scale).rounded())
                spot.control = nil
                return spot
            }, picture == nil ? window : nil)
        }
        throw Stopped(reason: "Perry can't find “\(names[0])” by name in this window. Take its place from the picture.", needsPicture: true)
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

    // MARK: Menus that are open

    private func openedMenu(at place: CGPoint, pid: pid_t) async -> [MenuChoice]? {
        let deadline = ContinuousClock.now + .milliseconds(300)
        while ContinuousClock.now < deadline, !Task.isCancelled {
            let choices = MenuChoice.choices(near: place, pid: pid)
            if !choices.isEmpty { return choices }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return nil
    }

    /// In the menu a right click has opened. Nil when no menu is open.
    func choose(_ name: String, context: ToolContext) async throws -> String? {
        guard let place = worker.observations.errand(runID: context.runID).menuAt else { return nil }
        var found = VerifiedAXSession.frontTarget(EnvironmentProbe.frontmostTarget())
        // For a moment after a menu opens, macOS counts no window as being in front.
        for _ in 0..<12 where found == nil && !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(20))
            found = VerifiedAXSession.frontTarget(EnvironmentProbe.frontmostTarget())
        }
        guard let front = found, case let choices = MenuChoice.choices(near: place, pid: front.processID), !choices.isEmpty else { return nil }
        guard let choice = MenuChoice(named: name, among: choices) else {
            throw Stopped(reason: "the open menu has no “\(name)”. It has: \(MenuChoice.told(choices)). key Escape closes it.")
        }
        let request = worker.observations.errand(runID: context.runID).request
        guard NamedStepsTool.removes(choice.title) || !PreparedText.isSensitive(choice.title) || !Set(MenuCommand.words(choice.title)).isDisjoint(with: MenuCommand.words(request)) else {
            throw Stopped(reason: "“\(choice.title)” may send, pay or lose something, and the user didn't ask for it.")
        }
        return try await press(choice, in: front, context: context)
    }

    /// Keys would go to a menu that is open, where Return takes whichever choice they landed on.
    func openMenu(runID: UUID) async -> String? {
        guard let place = worker.observations.errand(runID: runID).menuAt, let pid = EnvironmentProbe.frontmostTarget().processID,
              case let choices = MenuChoice.choices(near: place, pid: pid), !choices.isEmpty else { return nil }
        return MenuChoice.told(choices)
    }

    private func press(_ choice: MenuChoice, in window: ScreenWindowTarget, context: ToolContext) async throws -> String {
        let runID = context.runID, frame = AXQuery.frame(of: choice.element)
        if NamedStepsTool.removes(choice.title), let objection = worker.observations.errand(runID: runID).objection(toRemovingIn: nil) { throw Stopped(reason: objection) }
        try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            onActuation?(frame.map { CGPoint(x: $0.midX, y: $0.midY) } ?? .zero, nil)
            try await context.checkContinuation()
            // An app that goes on to do the work before it answers looks like one that never heard.
            let sent = AXUIElementPerformAction(choice.element, kAXPressAction as CFString)
            guard sent == .success || sent == .cannotComplete else { throw ScreenError.targetMismatch }
            AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "chose “\(choice.title.prefix(60))”", change: .irreversible), run: runID)
            worker.observations.acted(runID: runID)
            PerfMark.write("steps.menu_choice", runID: runID)
            // Until the menu has gone the app hasn't done what was chosen, and the window still shows every choice.
            if let frame, await choice.closes(at: CGPoint(x: frame.midX, y: frame.midY), pid: window.processID, within: .milliseconds(600)) { worker.observations.acted(runID: runID) }
        }
        SharedLook.forget()
        return "Chose \(choice.title)."
    }
}

func targetResources(_ bundleID: String?) -> Set<BackgroundTaskResource> {
    bundleID.map { [.application($0.lowercased())] } ?? []
}
