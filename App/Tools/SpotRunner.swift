import AppKit
import PerryBrain
import PerryCore
import PerryGuide

/// Clicks and scrolls at places in the last picture, once the window is proven to look there as it did.
struct SpotRunner {
    static let most = 20, unchanged = "nothing visible changed"

    let worker: ToolWorkerContext
    var onActuation: (@Sendable (CGPoint, String?) -> Void)?

    private typealias Stopped = NamedStepsTool.Stopped
    private static let gone = "the window changed. The steps after that were not sent."

    /// What was done, step by step. When a step can't be done it stops there, and says so together with what was done before it.
    /// `beforeKeys` when keys come next. They wait their turn behind the clicks in the app, so what the last click did needn't be seen first.
    func run(_ given: [Spot], isFresh: Bool, beforeKeys: Bool = false, context: ToolContext) async throws -> [String] {
        let observations = worker.observations, runID = context.runID
        if let screen = observations.errand(runID: runID).wholeScreen, given.allSatisfy({ $0.point != nil }) {
            var receipts: [String] = []
            for spot in given { receipts.append(try await screen.run(spot, worker: worker, onActuation: onActuation, context: context)) }
            return receipts
        }
        let (spots, placedIn) = try await placed(given, context: context)
        let seen = placedIn == nil ? observations.snapshot(runID: runID) : nil, front = EnvironmentProbe.frontmostTarget()
        let usesPlaces = spots.contains { $0.point != nil }
        var found = placedIn
        if found == nil, usesPlaces { found = await window(of: seen) }
        guard let window = found ?? VerifiedAXSession.frontTarget(front), window.windowID == front.windowID,
              !usesPlaces || placedIn != nil || seen?.screenshotData != nil && seen?.window.map({ $0.windowID == window.windowID }) != false else {
            PerfMark.write("steps.stale.picture", runID: runID)
            throw Stopped(reason: "\(seen?.screenshotData == nil ? "there was no picture of this window yet" : "those places are from a picture of another window"). Take them from this one.", needsPicture: true)
        }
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
            let onScreen = CGPoint(x: window.x + point.x, y: window.y + point.y), isRight = spot.action == .rightclick
            let clicks = switch spot.action { case .doubleclick: 2; case .tripleclick: 3; default: 1 }
            if spot.action == .hover {
                receipts.append(try await hover(at: onScreen, in: window, context: context) ? spot.receipt : "\(spot.receipt.dropLast()), and \(Self.unchanged).")
                continue
            }
            // No picture shows a menu that a right click opened, so a place in it can only be a guess.
            if !isRight, let place = observations.errand(runID: runID).menuAt, case let choices = MenuChoice.choices(near: place, pid: window.processID), !choices.isEmpty {
                if let guess = MenuChoice(at: onScreen, pid: window.processID), Leave.objects("menu guess \(guess.title)", runID: runID) {
                    throw stop("the menu you opened is still open, and the picture may not show all of it. That place is its “\(guess.title)”. If you mean that, press it by name. If not, key Escape closes the menu. It has: \(MenuChoice.told(choices))", needsPicture: false)
                }
                if MenuChoice(at: onScreen, pid: window.processID) == nil { await closeMenu(runID: runID) }
            }
            guard let held = Keys.flags(spot.held) else { throw stop("a click can't hold \(spot.held.joined(separator: "+")).") }
            let hit = isRight ? nil : MenuChoice.hit(onScreen, window.processID)
            if clicks == 1, held.isEmpty, let choice = MenuChoice(hit) {
                do { receipts.append(try await press(choice, of: window.processID, context: context)) } catch let stopped as Stopped { throw stop(stopped.reason) }
                continue
            }
            let place = spot.seen?.point ?? spot.point ?? point
            if !window.frame.contains(onScreen) {
                let isSeen = try await pressBeside(onScreen, in: window, clicks: clicks, held: held, button: isRight ? .right : .left, stop: stop, context: context)
                receipts.append(isSeen || isRight ? spot.receipt : "\(spot.receipt.dropLast()), and \(Self.unchanged).")
                continue
            }
            let what = Self.told(hit)
            let verb = isRight ? "Right-clicked" : ["Clicked", "Double-clicked", "Triple-clicked"][clicks - 1], receipt = "\(held.isEmpty ? "" : Keys.names(held) + "+")\(verb) at \(Int(place.x)), \(Int(place.y))"
            if !isBeforeKeys, held.isEmpty, !isRight, observations.errand(runID: runID).isDead(place, clicks: clicks) {
                PerfMark.write("steps.dead_spot", runID: runID)
                let watch = await WindowEyes.Watch.begin(window)
                do {
                    try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                        try await context.checkContinuation()
                        onActuation?(onScreen, nil)
                        try await RealPointer.click(at: onScreen, times: clicks)
                    }
                } catch let stopped as Stopped { throw stop(stopped.reason) }
                observations.acted(runID: runID)
                SharedLook.forget()
                receipts.append(await watch?.sawChange() == true ? "\(receipt).\(what)" : "\(receipt), and \(Self.unchanged).\(!what.isEmpty ? what : await named(onScreen, at: place, scale: spot.seen == nil && placedIn == nil ? width / window.width : nil, in: window, runID: runID))")
                continue
            }
            do {
                try await press(at: point, in: window, asSeenIn: index == 0 && isFresh ? seen : nil, clicks: clicks, held: held, button: isRight ? .right : .left, within: .milliseconds(isBeforeKeys ? 60 : 300), context: context)
                receipts.append("\(receipt).\(what)")
            } catch let error as VerifiedPlanError where error.reason == .nothingChanged {
                if !isBeforeKeys, held.isEmpty, !isRight { observations.missed(place, clicks: clicks, runID: runID) }
                receipts.append(isBeforeKeys || isRight ? "\(receipt).\(what)" : "\(receipt), and \(Self.unchanged).\(!what.isEmpty ? what : await named(onScreen, at: place, scale: spot.seen == nil && placedIn == nil ? width / window.width : nil, in: window, runID: runID))")
            } catch let failure as VerifiedAXSession.Failure {
                PerfMark.write("steps.no_spot.\(failure)", runID: runID)
                throw stop(Self.why(failure, at: place, isFirst: receipts.isEmpty))
            }
            // The menu floats above the window, so the window itself can look the same.
            if isRight, let choices = await MenuChoice.opened(at: onScreen, pid: window.processID) {
                observations.menuOpened(at: onScreen, runID: runID)
                receipts[receipts.count - 1] = "\(receipt). Its menu opened: \(MenuChoice.told(choices)). Press one by name."
            }
        }
        return receipts
    }

    /// A model that takes a place from a picture hears what it really pressed.
    private static func told(_ hit: AXUIElement?) -> String {
        guard let hit, let role = AXQuery.string(hit, kAXRoleAttribute), VerifiedPlan.isField(role) || [kAXButtonRole, kAXCheckBoxRole, kAXRadioButtonRole, kAXPopUpButtonRole, kAXMenuButtonRole, "AXLink"].contains(role),
              let name = [kAXTitleAttribute, kAXDescriptionAttribute].lazy.compactMap({ AXQuery.string(hit, $0) }).first(where: { !$0.isEmpty }) else { return "" }
        return " (That is “\(ColourName.spoken(String(name.prefix(60))))”.)"
    }

    /// What was meant by a click that did nothing, since a place taken from a picture can be a little off.
    private func named(_ point: CGPoint, at place: CGPoint, scale: Double?, in window: ScreenWindowTarget, runID: UUID) async -> String {
        guard case .controls(let controls, _, _, _) = await SharedLook.open(EnvironmentProbe.frontmostTarget(), runID: runID), let (control, distance) = Self.nearest(point, among: controls, in: window.frame) else { return "" }
        let name = "“\(control.label.prefix(60))”"
        if distance == 0 { return " (That is \(name).)" }
        PerfMark.write("steps.near_miss", runID: runID)
        return " (The nearest thing there is \(name)\(scale.map { ", at \(Int(place.x + (control.frame.midX - point.x) * $0)), \(Int(place.y + (control.frame.midY - point.y) * $0))" } ?? "").)"
    }

    /// Nothing far off, and nothing that only holds other things.
    static func nearest(_ point: CGPoint, among controls: [VerifiedControl], in window: CGRect) -> (control: VerifiedControl, distance: CGFloat)? {
        controls.filter { $0.enabled && !$0.label.isEmpty && $0.role != kAXStaticTextRole && $0.frame.width * $0.frame.height < window.width * window.height / 8 }
            .map { ($0, hypot(max($0.frame.minX - point.x, point.x - $0.frame.maxX, 0), max($0.frame.minY - point.y, point.y - $0.frame.maxY, 0))) }
            .filter { $0.1 <= 40 }.min { $0.1 < $1.1 }
    }

    private static func why(_ failure: VerifiedAXSession.Failure, at place: CGPoint, isFirst: Bool) -> String {
        switch failure {
        case .notFrontmost: "another window came in front before that click."
        case .controlChanged where VerifiedAXSession.userIsPressing: "the user is holding the mouse button down. Send it again."
        case .controlChanged: "something of the app's own covers \(Int(place.x)), \(Int(place.y)). Close that first, or take the place from this picture."
        default: isFirst ? "the window looks different at \(Int(place.x)), \(Int(place.y)) now. Take the place from this picture." : gone
        }
    }

    /// Most apps go by what they are told about the pointer. The rest look at where it really is, so it goes there when the first does nothing.
    private func hover(at point: CGPoint, in window: ScreenWindowTarget, context: ToolContext) async throws -> Bool {
        try await context.checkContinuation()
        let watch = await WindowEyes.Watch.begin(window)
        onActuation?(point, nil)
        for event in VerifiedAXSession.clickEvents(at: point, in: window, window: window.frame, hoverFirst: true, clicks: 0) ?? [] { event.postToPid(window.processID) }
        worker.observations.acted(runID: context.runID)
        SharedLook.forget()
        if await watch?.sawChange(within: .milliseconds(400)) == true { return true }
        RealPointer.move(to: point)
        return await watch?.sawChange(within: .milliseconds(900)) == true
    }

    /// At one place, as fast as an app can take them. Returns how many went in.
    func click(_ point: CGPoint, in window: ScreenWindowTarget, times: Int, context: ToolContext) async throws -> Int {
        for done in 0..<times {
            try await context.checkContinuation()
            guard VerifiedAXSession.isFrontWindow(pid: window.processID, windowID: window.windowID),
                  let events = VerifiedAXSession.clickEvents(at: point, in: window, window: window.frame, hoverFirst: done == 0) else { return done }
            await VerifiedAXSession.userLetsGo()
            for event in events { event.postToPid(window.processID) }
            if done % 10 == 0 { onActuation?(point, nil) }
            try? await Task.sleep(for: .milliseconds(12))
        }
        return times
    }

    private func scroll(_ spot: Spot, at point: CGPoint, in window: ScreenWindowTarget, stop: (String, Bool) -> NamedStepsTool.Stopped, context: ToolContext) async throws -> String {
        let direction = spot.direction ?? "down"
        let lines = spot.lines, onScreen = CGPoint(x: window.x + point.x, y: window.y + point.y)
        if !window.frame.contains(onScreen) {
            let isSeen = try await pressBeside(onScreen, in: window, clicks: 0, wheel: .init(direction: .init(rawValue: direction) ?? .down, lines: lines), stop: stop, context: context)
            return isSeen ? "Scrolled \(direction)." : "Scrolled \(direction), and nothing moved, so this may be the end of it."
        }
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

    /// In a panel or popover of the app's own, where it sticks out past the window. True when that changed something to be seen.
    private func pressBeside(
        _ point: CGPoint, in window: ScreenWindowTarget, clicks: Int, held: CGEventFlags = [], button: CGMouseButton = .left, wheel: WindowEyes.Wheel? = nil,
        stop: (String, Bool) -> NamedStepsTool.Stopped, context: ToolContext
    ) async throws -> Bool {
        let runID = context.runID
        guard FloatingPiece.at(point, over: window) != nil else { throw stop("nothing of this app is at that place any more. Take the place from this picture.", true) }
        if wheel == nil, button == .left, let name = await WindowEyes.Target.name(at: point, in: window) { try await worker.leave(toPress: name, in: window.bundleID, context: context) }
        let before = await WindowCamera.wide(window).flatMap { WindowEyes.Pixels($0.image) }
        await VerifiedAXSession.userLetsGo()
        try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            try await context.checkContinuation()
            guard let events = VerifiedAXSession.clickEvents(at: point, in: window, window: window.frame, hoverFirst: true, clicks: clicks, held: held, button: button, wheel: wheel) else { throw ScreenError.unsupportedAction }
            onActuation?(point, nil)
            for event in events { event.postToPid(window.processID) }
            worker.observations.acted(runID: runID)
        }
        PerfMark.write("steps.beside", runID: runID)
        SharedLook.forget()
        let deadline = ContinuousClock.now + .milliseconds(600)
        while ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(40))
            guard let before, let now = await WindowCamera.wide(window).flatMap({ WindowEyes.Pixels($0.image) }) else { return true }
            if now.countOfChanges(from: before) > 12 { return true }
        }
        return false
    }

    /// Something that moves by itself can be in the way for a moment, and a window can shift as it opens. Nothing has been sent when this tries again.
    private func press(
        at point: CGPoint, in window: ScreenWindowTarget, asSeenIn seen: AgentObservationStore.Snapshot? = nil, clicks: Int = 1, held: CGEventFlags = [], button: CGMouseButton = .left,
        wheel: WindowEyes.Wheel? = nil, within limit: Duration, context: ToolContext
    ) async throws {
        let runID = context.runID
        // By what the app calls it, since the model only saw a place.
        if wheel == nil, button == .left, let name = await WindowEyes.Target.name(at: CGPoint(x: window.x + point.x, y: window.y + point.y), in: window) {
            try await worker.leave(toPress: name, in: window.bundleID, context: context)
        }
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
                    try await spot.press(clicks: clicks, held: held, button: button, wheel: wheel, on: panelItem, isLastTry: attempt == 2, within: limit, mayContinue: { try await context.checkContinuation() }, didPress: {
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
    func placed(_ spots: [Spot], context: ToolContext) async throws -> (spots: [Spot], window: ScreenWindowTarget?) {
        var spots = spots, wideOf: ScreenWindowTarget?
        let runID = context.runID, names = spots.flatMap { [$0.control, $0.endControl].compactMap(\.self) }
        let seen = worker.observations.snapshot(runID: runID)
        if let seen, seen.isWide, let size = seen.imageSize, size.width > 0, let window = await window(of: seen), let was = seen.window, spots.contains(where: { $0.point != nil }) {
            func inWindow(_ place: CGPoint?) -> CGPoint? { place.map(seen.screenPoint).map { CGPoint(x: $0.x - was.x, y: $0.y - was.y) } }
            for index in spots.indices { (spots[index].point, spots[index].end, spots[index].seen) = (inWindow(spots[index].point), inWindow(spots[index].end), (spots[index].point, spots[index].end)) }
            wideOf = window
        }
        guard !names.isEmpty else { return (spots, wideOf) }
        let front = EnvironmentProbe.frontmostTarget()
        var picture: (window: ScreenWindowTarget, width: Double)?
        if wideOf == nil, let width = seen?.imageSize?.width, width > 0, let window = await window(of: seen), window.windowID == front.windowID { picture = (window, width) }
        guard let window = picture?.window ?? VerifiedAXSession.frontTarget(front), picture != nil || wideOf != nil || spots.allSatisfy({ $0.point == nil && $0.end == nil }) else { return (spots, nil) }
        for attempt in 0..<3 {
            // Things in a list slide to a new place for a moment after one is added or taken away.
            if attempt > 0 {
                SharedLook.forget()
                try? await Task.sleep(for: .milliseconds(60))
            }
            let controls: [VerifiedControl]
            if case .controls(let read, _, _, _) = await SharedLook.open(front, runID: runID) { controls = read } else { controls = [] }
            var found: [(control: VerifiedControl?, frame: CGRect)] = []
            for name in names {
                if let control = Self.place(of: name, in: controls, window: window) { found.append((control, control.frame)) }
                else if let frame = await Self.written(name, in: window) { found.append((nil, frame)) }
                else { throw Stopped(reason: "nothing here is called “\(name)”. Take its place from the picture.", needsPicture: true) }
            }
            guard attempt == 2 || found.allSatisfy({ $0.control.map { Self.isStill($0, pid: window.processID) } ?? true }) else { continue }
            PerfMark.write("steps.placed", runID: runID)
            let scale = picture.map { $0.width / window.width } ?? 1
            var places = found.map(\.frame).makeIterator()
            return (spots.map { spot in
                func next() -> CGPoint? { places.next().map { CGPoint(x: (($0.midX - window.x) * scale).rounded(), y: (($0.midY - window.y) * scale).rounded()) } }
                var spot = spot
                if spot.control != nil { (spot.point, spot.control) = (next(), nil) }
                if spot.endControl != nil { (spot.end, spot.endControl) = (next(), nil) }
                return spot
            }, picture == nil ? window : nil)
        }
        throw Stopped(reason: "Perry can't find “\(names[0])” in this window. Take its place from the picture.", needsPicture: true)
    }

    /// Where the picture of the window says this, for what the app itself has no name for. Nil when it says it more than once.
    static func written(_ name: String, in window: ScreenWindowTarget) async -> CGRect? {
        let texts: [WindowEyes.SeenText], origin: CGPoint
        if let (image, frame) = await WindowCamera.wide(window) {
            (texts, origin) = (await Task.detached { WindowEyes.readText(image, size: frame.size) }.value, frame.origin)
        } else {
            guard let read = await WindowEyes.glimpse(window)?.text.value else { return nil }
            (texts, origin) = (read, window.frame.origin)
        }
        func saying(_ name: String) -> [CGRect] { texts.filter { PreparedText.key($0.text) == PreparedText.key(name) }.map(\.box) }
        var place = saying(name).count == 1 ? saying(name).first : nil
        if place == nil, let (name, number) = numbered(name) {
            let sorted = saying(name).sorted { abs($0.midY - $1.midY) > 4 ? $0.midY < $1.midY : $0.minX < $1.minX }
            if sorted.indices.contains(number - 1) { place = sorted[number - 1] }
        }
        if place != nil { PerfMark.mark("steps.read_place") }
        return place?.offsetBy(dx: origin.x, dy: origin.y)
    }

    /// "Edit #2" is the second Edit from the top.
    static func numbered(_ name: String) -> (name: String, number: Int)? {
        name.wholeMatch(of: #/(.+?)\s*#(\d{1,3})/#).flatMap { match in Int(match.2).map { (String(match.1), $0) } }
    }

    /// Whatever goes by this name, by its label or by what it says.
    static func called(_ name: String, in controls: [VerifiedControl]) -> [VerifiedControl] {
        func named(_ name: String) -> [VerifiedControl] {
            let wanted = PreparedText.key(name), labelled = controls.filter { PreparedText.key($0.label) == wanted }
            return labelled.isEmpty ? controls.filter { $0.value.map { PreparedText.key($0) == wanted } == true } : labelled
        }
        let whole = named(name)
        guard whole.isEmpty, let (name, number) = numbered(name) else {
            guard whole.isEmpty, case let gist = PreparedText.gist(name), !gist.isEmpty else { return whole }
            let alike = controls.filter { PreparedText.gist($0.label) == gist }
            return Set(alike.map(\.label)).count == 1 ? alike : []
        }
        let all = named(name), reachable = all.filter { $0.enabled && $0.role != "AXStaticText" }
        let sorted = (reachable.count >= number ? reachable : all).sorted { abs($0.frame.midY - $1.frame.midY) > 4 ? $0.frame.midY < $1.frame.midY : $0.frame.minX < $1.frame.minX }
        return sorted.indices.contains(number - 1) ? [sorted[number - 1]] : []
    }

    private static func place(of name: String, in controls: [VerifiedControl], window: ScreenWindowTarget) -> VerifiedControl? {
        let called = called(name, in: controls)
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

    /// In the menu a right click has opened. Nil when no menu is open.
    func choose(_ name: String, context: ToolContext) async throws -> String? {
        guard let place = worker.observations.errand(runID: context.runID).menuAt else { return nil }
        guard let (choices, pid) = openMenu(at: place) else { return nil }
        guard let choice = MenuChoice(named: name, among: choices) else {
            throw Stopped(reason: "the open menu has no “\(name)”. It has: \(MenuChoice.told(choices)). key Escape closes it.")
        }
        return try await press(choice, of: pid, context: context)
    }

    private func openMenu(at place: CGPoint) -> (choices: [MenuChoice], pid: pid_t)? {
        for pid in [EnvironmentProbe.frontmostTarget().processID, nil] {
            let choices = MenuChoice.choices(near: place, pid: pid)
            if let pid = pid ?? choices.first?.processID, !choices.isEmpty { return (choices, pid) }
        }
        return nil
    }

    /// Typing and shortcuts would otherwise go to a menu that is open.
    func closeMenu(runID: UUID) async {
        guard let place = worker.observations.errand(runID: runID).menuAt, let (_, pid) = openMenu(at: place), let escape = Keys.parse("escape") else { return }
        // The Dock takes no keys that are sent to it.
        _ = Keys.send(escape, to: pid, isAnywhere: pid != EnvironmentProbe.frontmostTarget().processID)
        worker.observations.acted(runID: runID)
        let deadline = ContinuousClock.now + .milliseconds(400)
        while !MenuChoice.choices(near: place, pid: pid).isEmpty, ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(10)) }
    }

    private func press(_ choice: MenuChoice, of pid: pid_t, context: ToolContext) async throws -> String {
        let bundleID = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier, runID = context.runID, frame = AXQuery.frame(of: choice.element)
        try await worker.leave(toPress: choice.title, in: bundleID, context: context)
        try await worker.withWorker(runID: runID, resources: targetResources(bundleID)) { _ in
            onActuation?(frame.map { CGPoint(x: $0.midX, y: $0.midY) } ?? .zero, nil)
            try await context.checkContinuation()
            if let place = choice.place {
                // The menu lights up what the pointer comes to, and only takes a click on what is lit.
                RealPointer.move(to: place)
                try await Task.sleep(for: .milliseconds(80))
                try await RealPointer.click(at: place, times: 1)
            } else {
                // An app that goes on to do the work before it answers looks like one that never heard.
                let sent = AXUIElementPerformAction(choice.element, kAXPressAction as CFString)
                guard sent == .success || sent == .cannotComplete else { throw ScreenError.targetMismatch }
            }
            AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(bundleID ?? ""), summary: "chose “\(choice.title.prefix(60))”", change: .irreversible), run: runID)
            worker.observations.acted(runID: runID)
            PerfMark.write("steps.menu_choice", runID: runID)
            // Until the menu has gone the app hasn't done what was chosen, and the window still shows every choice.
            if let frame, await choice.closes(at: CGPoint(x: frame.midX, y: frame.midY), pid: pid, within: .milliseconds(600)) { worker.observations.acted(runID: runID) }
        }
        SharedLook.forget()
        return "Chose \(choice.title)."
    }
}

func targetResources(_ bundleID: String?) -> Set<BackgroundTaskResource> {
    bundleID.map { [.application($0.lowercased())] } ?? []
}
