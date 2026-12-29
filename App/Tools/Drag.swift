import AppKit
import PerryCore

/// Presses at one place, moves to another and lets go. The events are addressed to the window, as with a click, so the user's pointer stays where it is.
enum Drag {
    private static let step: Duration = .milliseconds(8)

    /// False when nothing was sent.
    @concurrent static func send(from start: CGPoint, to end: CGPoint, in window: ScreenWindowTarget, held: CGEventFlags, didPress: @Sendable () -> Void) async -> Bool {
        guard PerryReactionSession.windowTargetingAvailable, let id = CGWindowID(exactly: window.windowID), CGPreflightPostEventAccess(),
              let source = CGEventSource(stateID: .privateState) else { return false }
        let there = FloatingPiece.at(start, over: window) ?? (id, CGRect(x: window.x, y: window.y, width: window.width, height: window.height))
        let address = PerryReactionWindow(processID: window.processID, windowID: there.id), group = Int64(DispatchTime.now().uptimeNanoseconds % 1_000_000_000)
        let events = path(from: start, to: end).compactMap { kind, point in
            PerryReactionSession.mouseEvent(kind, at: point, local: CGPoint(x: point.x - there.frame.minX, y: point.y - there.frame.minY),
                                            clickState: kind == .mouseMoved ? 0 : 1, group: group, target: address, source: source)
        }
        guard events.count == path(from: start, to: end).count else { return false }
        for event in events {
            if !held.isEmpty { event.flags = held }
            event.sendInput(to: window.processID)
            if event.type == .leftMouseDown { didPress() }
            // Never left held down, even if the task is cancelled here.
            try? await Task.sleep(for: step)
        }
        return true
    }

    /// Apps take a short move for a shaky click, and look for what is held where the pointer is once it has moved far enough, so it starts slowly.
    /// It ends with the pointer at rest, where a flick would throw things.
    static func path(from start: CGPoint, to end: CGPoint) -> [(CGEventType, CGPoint)] {
        let distance = hypot(end.x - start.x, end.y - start.y), first = [2.0, 5, 9, 14, 20, 30, 45].filter { $0 < distance }, slow = first.last ?? 0
        let moves = min(24, max(6, Int(distance / 25)))
        let along = (first + (1...moves).map { slow + (distance - slow) * Double($0) / Double(moves) }).map { gone in
            (CGEventType.leftMouseDragged, CGPoint(x: start.x + (end.x - start.x) * gone / max(distance, 1), y: start.y + (end.y - start.y) * gone / max(distance, 1)))
        }
        return [(.mouseMoved, start), (.leftMouseDown, start)] + along + [(.leftMouseDragged, end), (.leftMouseUp, end)]
    }

    static func sendWithPointer(from start: CGPoint, to end: CGPoint, held: CGEventFlags) async throws {
        try RealPointer.checkFree(start, end)
        await RealPointer.borrowed { post in
            for (kind, point) in path(from: start, to: end) {
                // Things that open when something is held over them, and lists that make room, take a moment.
                if kind == .leftMouseUp { try? await Task.sleep(for: .milliseconds(250)) }
                post(kind, point, 1, held)
                try? await Task.sleep(for: kind == .leftMouseDown ? .milliseconds(120) : .milliseconds(12))
            }
        }
    }
}

/// The user's own pointer, for the few things that go by nothing else. It goes back to where it was.
enum RealPointer {
    typealias Post = (CGEventType, CGPoint, Int64, CGEventFlags) -> Void

    static func move(to point: CGPoint) { post(.mouseMoved, at: point) }

    /// The real pointer presses whatever is on top. What macOS asks floats above every window, and only the user may answer it.
    static func checkFree(_ points: CGPoint...) throws {
        let guards = TrustGuard()
        for point in points where WholeScreen.owner(at: point).map(guards.isAppBlocked) == true {
            PerfMark.mark("pointer.covered")
            throw NamedStepsTool.Stopped(reason: "something that only the user may use covers \(Int(point.x)), \(Int(point.y)) on the screen, such as a question from macOS. Reach the same thing another way, such as the menu bar or a button of the window, or tell them.", needsPicture: true)
        }
    }

    /// Left where it is put, for what goes by where the pointer is.
    static func rest(at point: CGPoint) async {
        await WindowFlight.landed()
        move(to: point)
        try? await Task.sleep(for: .milliseconds(120))
    }

    @concurrent static func click(at point: CGPoint, times: Int, held: CGEventFlags = [], button: CGMouseButton = .left) async throws {
        try checkFree(point)
        await borrowed { post in
            post(.mouseMoved, point, 0, held)
            try? await Task.sleep(for: .milliseconds(30))
            for count in 1...Int64(times) {
                post(button == .right ? .rightMouseDown : .leftMouseDown, point, count, held)
                try? await Task.sleep(for: .milliseconds(20))
                post(button == .right ? .rightMouseUp : .leftMouseUp, point, count, held)
                try? await Task.sleep(for: .milliseconds(20))
            }
        }
    }

    static func scroll(at point: CGPoint, _ wheel: WindowEyes.Wheel) async {
        await borrowed { post in
            post(.mouseMoved, point, 0, [])
            try? await Task.sleep(for: .milliseconds(30))
            for _ in 0..<wheel.lines {
                CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 2, wheel1: wheel.step.y, wheel2: wheel.step.x, wheel3: 0)?.sendInput(tap: .cghidEventTap)
                try? await Task.sleep(for: .milliseconds(5))
            }
        }
    }

    /// Never left held down, even if the task is cancelled here: nothing in `body` stops early.
    static func borrowed(_ body: (Post) async -> Void) async {
        await WindowFlight.landed()
        let home = CGEvent(source: nil)?.location
        // The user's hand would otherwise pull it away on the way.
        CGAssociateMouseAndMouseCursorPosition(0)
        await body { post($0, at: $1, count: $2, held: $3) }
        CGAssociateMouseAndMouseCursorPosition(1)
        if let home { CGWarpMouseCursorPosition(home) }
    }

    private static func post(_ kind: CGEventType, at point: CGPoint, count: Int64 = 0, held: CGEventFlags = []) {
        guard let event = CGEvent(mouseEventSource: CGEventSource(stateID: .hidSystemState), mouseType: kind, mouseCursorPosition: point, mouseButton: [.rightMouseDown, .rightMouseUp].contains(kind) ? .right : .left) else { return }
        event.setIntegerValueField(.mouseEventClickState, value: count)
        event.flags = held
        event.sendInput(tap: .cghidEventTap)
    }
}

/// With Stage Manager, a window that comes to the front flies there for half a second. Its app takes keys, presses and addressed
/// clicks all the while. Only the real pointer has to wait until the window is where it says it is.
enum WindowFlight {
    /// Where the app says this window is, if it is the one in front.
    static func end(of windowID: Int64, pid: pid_t) -> CGRect? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.05)
        guard let window = AXQuery.frontWindow(app), AXQuery.windowID(window) == windowID else { return nil }
        return AXQuery.frame(of: window)
    }

    static func landed() async {
        let front = EnvironmentProbe.frontmostTarget()
        guard let id = front.windowID, let pid = front.processID, let end = end(of: id, pid: pid) else { return }
        var last: CGRect?, still = 0
        let deadline = ContinuousClock.now + .seconds(1)
        while ContinuousClock.now < deadline, !Task.isCancelled, let now = shown(id) {
            if abs(now.minX - end.minX) + abs(now.minY - end.minY) + abs(now.width - end.width) + abs(now.height - end.height) <= 4 { return }
            still = now == last ? still + 1 : 0
            // Some windows are never quite where their app says.
            if still == 5 { return }
            last = now
            try? await Task.sleep(for: .milliseconds(16))
        }
    }

    private static func shown(_ id: Int64) -> CGRect? {
        guard let id = CGWindowID(exactly: id), let window = WindowList.copy([.optionIncludingWindow], id)?.first,
              let bounds = window[kCGWindowBounds as String] as? NSDictionary else { return nil }
        return CGRect(dictionaryRepresentation: bounds)
    }
}
