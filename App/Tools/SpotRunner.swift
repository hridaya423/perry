import AppKit
import PerryBrain
import PerryCore
import PerryGuide

/// Clicks and scrolls at places in the last picture, once the window is proven to look there as it did.
struct SpotRunner {
    static let blind = "places in numbers"

    static let most = 20, unchanged = "nothing visible changed"

    let worker: ToolWorkerContext
    var onActuation: (@Sendable (CGPoint, String?) -> Void)?

    private typealias Stopped = NamedStepsTool.Stopped
    private static let gone = "the window changed. The steps after that were not sent."

    /// What was done, step by step. When a step can't be done it stops there, and says so together with what was done before it.
    /// `beforeKeys` when keys come next. They wait their turn behind the clicks in the app, so what the last click did needn't be seen first.
    func run(_ given: [Spot], isFresh: Bool, beforeKeys: Bool = false, context: ToolContext) async throws -> [String] {
        let observations = worker.observations, runID = context.runID
        if observations.errand(runID: runID).aim != nil, let blind = given.first(where: { $0.point != nil && $0.what == nil && $0.action != .scroll && $0.action != .hover }), Leave.objects(Self.blind, runID: runID) {
            throw Stopped(reason: "your numbers are often beside the thing you mean, so “\(blind.told)” wasn't sent. Say what you see there, and Perry finds it: \(blind.action.rawValue) the <what it is and where>, as in click the red square at the bottom left. If the place is all there is to go by, repeat the step.", needsPicture: false)
        }
        if let screen = observations.errand(runID: runID).wholeScreen, case let given = await aimed(given, on: screen, runID: runID), given.allSatisfy({ $0.point != nil }) {
            var receipts: [String] = []
            for var spot in given {
                var note = ""
                // The numbers were meant for the window, and the picture they are read against is the whole screen.
                if let meant = spot.what, let place = spot.point, case let onScreen = screen.point(place), let window = VerifiedAXSession.frontTarget(EnvironmentProbe.frontmostTarget()), !window.frame.contains(onScreen),
                   let control = await missed(meant, at: onScreen, in: window, runID: runID) {
                    PerfMark.write("steps.meant_another", runID: runID)
                    let there = screen.place(control.frame)
                    spot.point = CGPoint(x: there.midX, y: there.midY)
                    note = Self.elsewhere(control)
                }
                receipts.append(try await screen.run(spot, worker: worker, onActuation: onActuation, context: context) + note)
            }
            return receipts
        }
        // What a click changes is seen in pictures, and there are none until then.
        await WindowFlight.landed()
        let (spots, placedIn) = try await placed(aimed(given, runID: runID), context: context)
        let seen = placedIn == nil ? observations.snapshot(runID: runID) : nil, front = EnvironmentProbe.frontmostTarget()
        let usesPlaces = spots.contains { $0.point != nil }
        var found = placedIn
        if found == nil, usesPlaces { found = await window(of: seen) }
        guard let window = found ?? VerifiedAXSession.frontTarget(front), window.windowID == front.windowID,
              !usesPlaces || placedIn != nil || seen?.screenshotData != nil && seen?.window.map({ $0.windowID == window.windowID }) != false else {
            PerfMark.write("steps.stale.picture", runID: runID)
            throw Stopped(reason: "\(seen?.screenshotData == nil ? "there was no picture of this window yet" : "those places are from a picture of another window"). Take them from this one.", needsPicture: true)
        }
        let size = placedIn == nil && usesPlaces ? seen?.imageSize ?? window.frame.size : window.frame.size, picture = CGRect(origin: .zero, size: size), inside = CGRect(origin: .zero, size: window.frame.size)
        guard size.width > 0, size.height > 0 else { throw Stopped(reason: "there is no picture to take places from.", needsPicture: true) }
        var receipts: [String] = []
        func stop(_ reason: String, needsPicture: Bool = true) -> Stopped {
            Stopped(reason: reason, needsPicture: needsPicture, hasActed: !receipts.isEmpty, done: receipts)
        }
        for (index, spot) in spots.enumerated() {
            var point = spot.point?.moved(from: picture, to: inside) ?? CGPoint(x: window.width / 2, y: window.height / 2)
            let isBeforeKeys = beforeKeys && index == spots.count - 1
            if spot.action == .scroll {
                receipts.append(try await scroll(spot, at: point, in: window, stop: stop, context: context))
                continue
            }
            var onScreen = CGPoint(x: window.x + point.x, y: window.y + point.y)
            let isRight = spot.action == .rightclick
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
            var hit = isRight ? nil : MenuChoice.hit(onScreen, window.processID), what = ""
            if clicks == 1, held.isEmpty, let choice = MenuChoice(hit) {
                do { receipts.append(try await press(choice, of: window.processID, context: context)) } catch let stopped as Stopped { throw stop(stopped.reason) }
                continue
            }
            let place = spot.seen?.point ?? spot.point ?? point
            if let meant = spot.what, let control = await missed(meant, at: onScreen, in: window, runID: runID) {
                PerfMark.write("steps.meant_another", runID: runID)
                onScreen = CGPoint(x: control.frame.midX, y: control.frame.midY)
                point = CGPoint(x: onScreen.x - window.x, y: onScreen.y - window.y)
                hit = nil
                what = Self.elsewhere(control)
            }
            if !window.frame.contains(onScreen) {
                let isSeen = try await pressBeside(onScreen, in: window, clicks: clicks, held: held, button: isRight ? .right : .left, stop: stop, context: context)
                receipts.append(isSeen || isRight ? spot.receipt : "\(spot.receipt.dropLast()), and \(Self.unchanged).")
                continue
            }
            if what.isEmpty { what = Self.told(hit) }
            if spot.isDescribed, what.isEmpty, index == 0, observations.landsAgain(at: onScreen, runID: runID), let seen = observations.snapshot(runID: runID), let size = seen.imageSize, size.width > 0, size.height > 0 {
                _ = Leave.objects(Self.blind, runID: runID)
                let there = seen.imageRect(fromScreen: CGRect(origin: onScreen, size: .zero)).origin.moved(from: CGRect(origin: .zero, size: size), to: CGRect(x: 0, y: 0, width: 1000, height: 1000))
                what = " (That was at \(Int(there.x)),\(Int(there.y)) from 0 to 1000, the same place as last time. If it isn't what you mean, say where that is: \(spot.action.rawValue) x,y.)"
            }
            // A place taken from a picture can be a hair off, and the bare window there takes no click.
            if clicks == 1, held.isEmpty, !isRight, what.isEmpty, let hit, [kAXWindowRole, kAXSheetRole, kAXSplitGroupRole].contains(AXQuery.string(hit, kAXRoleAttribute) ?? ""),
               let beside = await beside(onScreen, in: window, runID: runID), beside.frame.insetBy(dx: -6, dy: -6).contains(onScreen) {
                PerfMark.write("steps.a_hair_off", runID: runID)
                onScreen = CGPoint(x: beside.frame.midX, y: beside.frame.midY)
                point = CGPoint(x: onScreen.x - window.x, y: onScreen.y - window.y)
                what = " (Perry pressed “\(beside.label.prefix(60))” right beside it.)"
            }
            let verb = isRight ? "Right-clicked" : ["Clicked", "Double-clicked", "Triple-clicked"][clicks - 1], receipt = "\(held.isEmpty ? "" : Keys.names(held) + "+")\(verb) \(spot.isDescribed ? spot.what ?? "" : "at \(Int(place.x)), \(Int(place.y))")"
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
                receipts.append(await watch?.sawChange() == true ? "\(receipt).\(what)" : "\(receipt), and \(Self.unchanged).\(!what.isEmpty ? what : await named(onScreen, at: place, in: spot.seen == nil && placedIn == nil ? size : nil, of: window, runID: runID))")
                continue
            }
            let cursor = CursorText.fieldFrame(window.processID)
            do {
                try await press(at: point, in: window, asSeenIn: index == 0 && isFresh && given[0].control == nil ? seen : nil, clicks: clicks, held: held, button: isRight ? .right : .left, within: .milliseconds(isBeforeKeys ? 60 : 300), context: context)
                receipts.append("\(receipt).\(what)")
            } catch let error as VerifiedPlanError where error.reason == .nothingChanged {
                if let now = CursorText.fieldFrame(window.processID), now != cursor {
                    receipts.append("\(receipt), and the cursor is in a box now.\(what)")
                    continue
                }
                if !isBeforeKeys, clicks == 1, held.isEmpty, !isRight, let button = await PanelItem.inToolbar(at: onScreen, runID: runID), button.press() {
                    PerfMark.write("steps.pressed_label", runID: runID)
                    SharedLook.forget()
                    receipts.append("\(receipt). A click there did nothing, so Perry pressed the button itself.\(what)")
                    continue
                }
                if !isBeforeKeys, clicks == 1, held.isEmpty, !isRight, what.isEmpty, let beside = await beside(onScreen, in: window, runID: runID),
                   await isPressed(beside, in: window, context: context) {
                    PerfMark.write("steps.pressed_beside", runID: runID)
                    receipts.append("\(receipt). Nothing was there, so Perry pressed “\(beside.label.prefix(60))” right beside it.")
                    continue
                }
                if !isBeforeKeys, held.isEmpty, !isRight { observations.missed(place, clicks: clicks, runID: runID) }
                receipts.append(isBeforeKeys || isRight ? "\(receipt).\(what)" : "\(receipt), and \(Self.unchanged).\(!what.isEmpty ? what : await named(onScreen, at: place, in: spot.seen == nil && placedIn == nil ? size : nil, of: window, runID: runID))")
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
    private func named(_ point: CGPoint, at place: CGPoint, in picture: CGSize?, of window: ScreenWindowTarget, runID: UUID) async -> String {
        guard case .controls(let controls, _, _, _) = await SharedLook.open(EnvironmentProbe.frontmostTarget(), runID: runID), let (control, distance) = Self.nearest(point, among: controls, in: window.frame) else { return "" }
        let name = "“\(control.label.prefix(60))”"
        if distance == 0 { return " (That is \(name).)" }
        PerfMark.write("steps.near_miss", runID: runID)
        return " (The nearest thing there is \(name)\(picture.map { size in CGPoint(x: control.frame.midX, y: control.frame.midY).moved(from: window.frame, to: CGRect(origin: .zero, size: size)) }.map { ", at \(Int($0.x)), \(Int($0.y))" } ?? "").)"
    }

    /// The one thing here that has the name the model gave a place, where that place is not on it.
    private func missed(_ name: String, at point: CGPoint, in window: ScreenWindowTarget, runID: UUID) async -> VerifiedControl? {
        guard case .controls(let controls, _, _, _) = await SharedLook.open(EnvironmentProbe.frontmostTarget(), runID: runID) else { return nil }
        return Self.missed(name, at: point, among: controls)
    }

    private static func elsewhere(_ control: VerifiedControl) -> String { " (“\(control.label.prefix(60))” is somewhere else, so Perry went there.)" }

    static func missed(_ name: String, at point: CGPoint, among controls: [VerifiedControl]) -> VerifiedControl? {
        let bare = name.replacing(#/(?i)^the\s+|\s+(?:button|icon|tab|link|menu|check ?box|tick ?box|switch|field|box|row|item|option)$/#, with: "")
        let named = [name, bare].lazy.map { wanted in controls.filter { PreparedText.key($0.label) == PreparedText.key(wanted) } }.first { !$0.isEmpty } ?? []
        // A file in a list is there as its row, its picture and its name, all beside each other.
        let things = named.filter { pressable.contains($0.role) || VerifiedPlan.isField($0.role) || rowRoles.contains($0.role) }
        guard let one = things.first(where: { $0.role != "AXRow" }) ?? things.first, one.enabled, named.count == 1 || named.allSatisfy({ abs($0.frame.midY - one.frame.midY) < 8 }) && things.contains(where: { rowRoles.contains($0.role) }),
              !named.contains(where: { $0.frame.insetBy(dx: -6, dy: -6).contains(point) }) else { return nil }
        return one
    }

    private static let rowRoles: Set<String> = ["AXRow", "AXCell", kAXImageRole]
    private static let pressable: Set<String> = [kAXButtonRole, kAXCheckBoxRole, kAXRadioButtonRole, kAXPopUpButtonRole, kAXMenuButtonRole, "AXLink"]

    /// The one thing a click that hit nothing can have been meant for. Nothing that would send, pay, remove or close.
    private func beside(_ point: CGPoint, in window: ScreenWindowTarget, runID: UUID) async -> VerifiedControl? {
        guard case .controls(let controls, _, _, _) = await SharedLook.open(EnvironmentProbe.frontmostTarget(), runID: runID) else { return nil }
        return Self.beside(point, among: controls, in: window.frame)
    }

    static func beside(_ point: CGPoint, among controls: [VerifiedControl], in window: CGRect) -> VerifiedControl? {
        guard let (control, distance) = nearest(point, among: controls, in: window), distance > 0, distance <= 24, pressable.contains(control.role), Leave.matter(of: control.label) == nil,
              control.label.firstMatch(of: #/(?i)^(?:close|quit|minimi[sz]e|zoom|full ?screen|cancel)\b/#) == nil,
              !controls.contains(where: { VerifiedPlan.isField($0.role) && $0.frame.contains(point) }) else { return nil }
        let next = nearest(point, among: controls.filter { $0.id != control.id && $0.frame != control.frame }, in: window)
        return next.map { $0.distance < distance + 16 } == true ? nil : control
    }

    private func isPressed(_ control: VerifiedControl, in window: ScreenWindowTarget, context: ToolContext) async -> Bool {
        let middle = CGPoint(x: control.frame.midX - window.x, y: control.frame.midY - window.y)
        return (try? await press(at: middle, in: window, within: .milliseconds(300), context: context)) != nil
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
        for event in VerifiedAXSession.clickEvents(at: point, in: window, window: window.frame, hoverFirst: true, clicks: 0) ?? [] { event.sendInput(to: window.processID) }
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
            for event in events { event.sendInput(to: window.processID) }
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
            for event in events { event.sendInput(to: window.processID) }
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

    // MARK: Aiming

    /// The same steps, each at the place its thing really has in the picture the model took it from.
    func aimed(_ spots: [Spot], runID: UUID) async -> [Spot] {
        let errand = worker.observations.errand(runID: runID)
        guard let aim = errand.aim, spots.contains(where: { $0.point != nil && $0.what != nil }), let seen = worker.observations.snapshot(runID: runID),
              let picture = seen.screenshotData, let size = seen.imageSize, size.width > 0 else { return spots }
        let whole = CGRect(origin: .zero, size: size)
        let texts = await Task.detached { () -> [WindowEyes.SeenText] in
            guard let source = CGImageSourceCreateWithData(picture as CFData, nil), let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return [] }
            let full = CGSize(width: image.width, height: image.height)
            return WindowEyes.readText(image, size: full).map { WindowEyes.SeenText(text: $0.text, box: $0.box.moved(from: CGRect(origin: .zero, size: full), to: whole)) }
        }.value
        return await withTaskGroup(of: (Int, CGPoint?).self) { group in
            for (index, spot) in spots.enumerated() {
                guard let what = spot.what, let point = spot.point else { continue }
                let said = texts.filter { PreparedText.key($0.text) == PreparedText.key(what) }.map(\.box)
                if said.contains(where: { $0.contains(point) }) { continue }
                if said.count == 1 {
                    PerfMark.write("aim.read", runID: runID)
                    group.addTask { (index, CGPoint(x: said[0].midX, y: said[0].midY)) }
                } else {
                    group.addTask { (index, await aim.place(of: what, for: errand.request, in: picture)?.moved(from: CGRect(x: 0, y: 0, width: 1000, height: 1000), to: whole)) }
                }
            }
            var spots = spots
            for await (index, place) in group { if let place { spots[index].point = CGPoint(x: place.x.rounded(), y: place.y.rounded()) } }
            return spots
        }
    }

    private func aimed(_ spots: [Spot], on screen: WholeScreen, runID: UUID) async -> [Spot] {
        let errand = worker.observations.errand(runID: runID)
        guard let aim = errand.aim, spots.contains(where: \.isDescribed), let look = try? await WholeScreen.look(at: screen, places: errand.places), let picture = await ModelImage.encoded(ModelImage.limitingLongEdge(look.image), quality: 0.8) else { return spots }
        var spots = spots
        for index in spots.indices where spots[index].isDescribed {
            guard let thing = spots[index].control, let place = await aim.place(of: thing, for: errand.request, in: picture) else { continue }
            spots[index].point = place.moved(from: CGRect(x: 0, y: 0, width: 1000, height: 1000), to: CGRect(origin: .zero, size: screen.size))
            (spots[index].what, spots[index].control) = (thing, nil)
        }
        return spots
    }

    /// On the screen, for a model that says what it means and not where that is.
    private func sighted(_ thing: String, in window: ScreenWindowTarget, runID: UUID) async -> CGPoint? {
        let errand = worker.observations.errand(runID: runID)
        guard let aim = errand.aim, let (image, frame) = if let wide = await WindowCamera.wide(window) { wide } else { await WindowEyes.glimpse(window).map { ($0.image, window.frame) } },
              let picture = await ModelImage.encoded(ModelImage.limitingLongEdge(image), quality: 0.8) else { return nil }
        return await aim.place(of: thing, for: errand.request, in: picture)?.moved(from: CGRect(x: 0, y: 0, width: 1000, height: 1000), to: frame)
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
        let things = names.reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }
        let front = EnvironmentProbe.frontmostTarget()
        var picture: (window: ScreenWindowTarget, size: CGSize)?
        if wideOf == nil, let size = seen?.imageSize, size.width > 0, let window = await window(of: seen), window.windowID == front.windowID { picture = (window, size) }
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
            var unnamed: [Int] = []
            for name in things {
                if let control = Self.place(of: name, in: controls, window: window) { found.append((control, control.frame)) }
                else if case let places = await Self.places(of: name, in: window), places.count == 1 { found.append((nil, places[0])) }
                else {
                    unnamed.append(found.count)
                    found.append((nil, .null))
                }
            }
            await withTaskGroup(of: (Int, CGPoint?).self) { group in
                for index in unnamed { group.addTask { (index, await sighted(things[index], in: window, runID: runID)) } }
                for await (index, place) in group { if let place { found[index].frame = CGRect(origin: place, size: .zero) } }
            }
            if let missing = found.firstIndex(where: \.frame.isNull) { throw Stopped(reason: "nothing here is called “\(things[missing])”. Take its place from the picture.", needsPicture: true) }
            guard attempt == 2 || found.allSatisfy({ $0.control.map { Self.isStill($0, pid: window.processID) } ?? true }) else { continue }
            PerfMark.write("steps.placed", runID: runID)
            let size = CGRect(origin: .zero, size: picture?.size ?? window.frame.size)
            var places = names.map { found[things.firstIndex(of: $0)!].frame }.makeIterator()
            return (spots.map { spot in
                func next() -> CGPoint? { places.next().map { CGPoint(x: $0.midX, y: $0.midY).moved(from: window.frame, to: size) }.map { CGPoint(x: $0.x.rounded(), y: $0.y.rounded()) } }
                var spot = spot
                if let control = spot.control { (spot.point, spot.what, spot.control) = (next(), control, nil) }
                if spot.endControl != nil { (spot.end, spot.endControl) = (next(), nil) }
                return spot
            }, picture == nil ? window : nil)
        }
        throw Stopped(reason: "Perry can't find “\(names[0])” in this window. Take its place from the picture.", needsPicture: true)
    }

    /// Where the picture of the window says this, for what the app itself has no name for. From the top down.
    static func places(of name: String, in window: ScreenWindowTarget) async -> [CGRect] {
        let texts: [WindowEyes.SeenText], origin: CGPoint
        if let (image, frame) = await WindowCamera.wide(window) {
            (texts, origin) = (await Task.detached { WindowEyes.readText(image, size: frame.size) }.value, frame.origin)
        } else {
            guard let read = await WindowEyes.glimpse(window)?.text.value else { return [] }
            (texts, origin) = (read, window.frame.origin)
        }
        // The name under a picture can take two lines: "Rounded" over "Rectangle" is not the Rectangle beside it.
        func follows(_ one: WindowEyes.SeenText, _ next: WindowEyes.SeenText) -> Bool {
            abs(one.box.midX - next.box.midX) <= 4 && (-2..<min(one.box.height, next.box.height) * 0.5).contains(next.box.minY - one.box.maxY) && abs(one.box.height - next.box.height) < 6
        }
        // Keep OCR order across neighboring columns so the first matching continuation still wins.
        var columns: [Int: [WindowEyes.SeenText]] = [:]
        func column(_ text: WindowEyes.SeenText) -> Int? {
            Int(exactly: (text.box.midX / 8).rounded(.down))
        }
        if texts.count >= 128 {
            for text in texts {
                guard let x = column(text) else { continue }
                for key in [x &- 1, x, x &+ 1] { columns[key, default: []].append(text) }
            }
        }
        func nearby(_ text: WindowEyes.SeenText) -> [WindowEyes.SeenText] {
            guard !columns.isEmpty, let x = column(text) else { return texts }
            return columns[x] ?? []
        }
        func saying(_ name: String) -> [CGRect] {
            let wanted = PreparedText.key(name), exact = texts.filter { PreparedText.key($0.text) == wanted }
            let alone = exact.filter { text in !nearby(text).contains { follows($0, text) || follows(text, $0) } }
            let wrapped = texts.compactMap { first in nearby(first).first { follows(first, $0) && PreparedText.key("\(first.text) \($0.text)") == wanted }.map { first.box.union($0.box) } }
            return (wrapped + (alone.isEmpty ? exact : alone).map(\.box)).map { $0.offsetBy(dx: origin.x, dy: origin.y) }
                .sorted { abs($0.midY - $1.midY) > 4 ? $0.midY < $1.midY : $0.minX < $1.minX }
        }
        var places = saying(name)
        if places.isEmpty, let (name, number) = numbered(name), case let all = saying(name), all.indices.contains(number - 1) { places = [all[number - 1]] }
        if places.count == 1 { PerfMark.mark("steps.read_place") }
        return places
    }

    /// "Edit #2" is the second Edit from the top.
    static func numbered(_ name: String) -> (name: String, number: Int)? {
        name.wholeMatch(of: #/(.+?)\s*#(\d{1,3})/#).flatMap { match in Int(match.2).map { (String(match.1), $0) } }
    }

    /// "Add to wish list: Cast Iron Skillet" and "Select Library books due" do something to the thing that was named, and aren't it.
    static func doesSomething(_ control: VerifiedControl, to name: String) -> Bool {
        guard ["AXButton", "AXCheckBox", "AXMenuButton", "AXPopUpButton"].contains(control.role), let place = PreparedText.key(control.label).range(of: PreparedText.key(name)) else { return false }
        let before = PreparedText.key(control.label)[..<place.lowerBound].split(separator: " ")
        return before.contains { !$0.contains(where: \.isNumber) && !["the", "a", "an", "my", "your", "open", "show", "view", "toggle", "make", "go", "to"].contains($0) }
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
            if !alike.isEmpty { return Set(alike.map(\.label)).count == 1 ? alike : [] }
            // "Deep link handling" for the card called "APP-10: Deep link handling".
            let wanted = PreparedText.key(name)
            guard wanted.split(separator: " ").count > 1 else { return [] }
            let longer = controls.filter { $0.enabled && $0.role != "AXStaticText" && " \(PreparedText.key($0.label)) ".contains(" \(wanted) ") && !doesSomething($0, to: wanted) }
            // A message goes by its first words, and the box that selects it by "Select" and those words.
            let begun = longer.filter { PreparedText.key($0.label).hasPrefix(wanted) }
            // Beside a message's own link stand the box that selects it, the star and the bin, each with its words in their names.
            let links = longer.filter { $0.role == "AXLink" }
            return [longer, begun, links].first { Set($0.map(\.label)).count == 1 } ?? []
        }
        let all = named(name), reachable = all.filter { $0.enabled && $0.role != "AXStaticText" }
        let sorted = fromTheTop(reachable.count >= number ? reachable : all)
        return sorted.indices.contains(number - 1) ? [sorted[number - 1]] : []
    }

    /// What a name that nothing has may have meant, to be told beside "there is no such control".
    static func near(_ name: String, in controls: [VerifiedControl]) -> [String] {
        let wanted = Set(PreparedText.key(name).split { !$0.isLetter && !$0.isNumber }.filter { $0.count > 2 })
        guard !wanted.isEmpty else { return [] }
        var seen: Set<String> = []
        let shared = controls.filter { $0.enabled && $0.role != "AXStaticText" && $0.label.count < 200 && seen.insert($0.label).inserted }
            .map { control in (control.label, wanted.intersection(PreparedText.key(control.label).split { !$0.isLetter && !$0.isNumber }).count) }
        guard let most = shared.map(\.1).max(), most * 2 >= wanted.count, most > 0 else { return [] }
        return shared.filter { $0.1 == most }.prefix(4).map(\.0)
    }

    /// Tells things of one name apart by what stands beside each of them.
    static func told(_ same: [VerifiedControl], among controls: [VerifiedControl]) -> String {
        let kinds = ["AXCheckBox": "tick box", "AXRadioButton": "option", "AXLink": "link", "AXPopUpButton": "menu", "AXMenuButton": "menu"], ids = Set(same.map(\.id)), name = PreparedText.key(same.first?.label ?? "")
        let others = controls.filter { !ids.contains($0.id) && $0.label.contains(where: \.isLetter) && PreparedText.key($0.label) != name && $0.frame.width > 1 }
        return fromTheTop(same).prefix(8).enumerated().map { index, one in
            func far(_ other: VerifiedControl) -> CGFloat { abs(other.frame.midX - one.frame.midX) }
            let beside = others.filter { abs($0.frame.midY - one.frame.midY) <= max(6, one.frame.height / 2) }.min { far($0) < far($1) }
            let above = others.filter { $0.frame.maxY <= one.frame.minY + 2 && one.frame.minY - $0.frame.maxY < 60 && $0.frame.minX < one.frame.maxX && $0.frame.maxX > one.frame.minX }.max { $0.frame.maxY < $1.frame.maxY }
            let place = beside.map { " beside “\($0.label.prefix(50))”" } ?? above.map { " under “\($0.label.prefix(50))”" } ?? " at \(Int(one.frame.midX)), \(Int(one.frame.midY)) on the screen"
            return "#\(index + 1): \(kinds[one.role] ?? "button")\(place)"
        }.joined(separator: " | ")
    }

    static func fromTheTop(_ controls: [VerifiedControl]) -> [VerifiedControl] {
        controls.sorted { abs($0.frame.midY - $1.frame.midY) > 4 ? $0.frame.midY < $1.frame.midY : $0.frame.minX < $1.frame.minX }
    }

    /// Which of its namesakes each thing on a page is, as `called` counts them.
    static func numbers(of page: [VerifiedControl], among everything: [VerifiedControl]) -> [String: Int] {
        let shown = Set(page.map(\.id))
        return Dictionary(grouping: everything.filter { $0.enabled && $0.role != "AXStaticText" && !$0.label.isEmpty }) { PreparedText.key($0.label) }.values.reduce(into: [:]) { numbers, same in
            guard same.count > 1 else { return }
            // A picture and the words beside it, which are the same link.
            if same.count == 2, same.allSatisfy({ $0.role == "AXLink" }), same[0].frame.insetBy(dx: -24, dy: -24).intersects(same[1].frame) { return }
            // Without a number the name means the one in the menu that is open.
            let inMenu = same.filter { $0.role == "AXMenuItem" }
            for (index, one) in fromTheTop(same).enumerated() where shown.contains(one.id) && !(inMenu.count == 1 && one.role == "AXMenuItem") { numbers[one.id] = index + 1 }
        }
    }

    /// "Edit #2" for the second Edit from the top, and plain "Edit" for the only one.
    static func numbered(_ name: String, _ one: VerifiedControl, in controls: [VerifiedControl]) -> String {
        let all = called(name, in: controls).filter { $0.enabled && $0.role != "AXStaticText" }
        return numbered(name, one, ordered: fromTheTop(all))
    }

    static func numbered(_ name: String, _ one: VerifiedControl, ordered: [VerifiedControl]) -> String {
        guard ordered.count > 1, numbered(name) == nil, let index = ordered.firstIndex(of: one) else { return name }
        return "\(name) #\(index + 1)"
    }

    private static func place(of name: String, in controls: [VerifiedControl], window: ScreenWindowTarget) -> VerifiedControl? {
        let called = called(name, in: controls)
        // The same name often shows again in the title and in a pane about the thing itself, to the right of it.
        // A switch and the words beside it are called the same, and only the switch does anything.
        func order(_ control: VerifiedControl) -> (Int, CGFloat) { (control.role == "AXImage" ? 0 : control.enabled && (pressable.contains(control.role) || VerifiedPlan.isBox(control.role)) ? 1 : control.role == "AXStaticText" ? 2 : 3, control.frame.minX) }
        let inside = called.filter { $0.frame.midY > window.y + 60 }
        return (inside.isEmpty ? called : inside).min { order($0) < order($1) }
    }

    /// False when another item is where this one was.
    private static func isStill(_ control: VerifiedControl, pid: pid_t) -> Bool {
        guard control.role == kAXImageRole else { return true }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        guard let hit = AXQuery.hit(app, at: CGPoint(x: control.frame.midX, y: control.frame.midY)), AXQuery.string(hit, kAXRoleAttribute) == kAXImageRole else { return true }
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
                let sent = InputDispatch.perform(choice.element, kAXPressAction as CFString)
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
