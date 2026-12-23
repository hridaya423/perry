import AppKit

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
            event.postToPid(window.processID)
            if event.type == .leftMouseDown { didPress() }
            // Never left held down, even if the task is cancelled here.
            try? await Task.sleep(for: step)
        }
        return true
    }

    /// Apps take a short move for a shaky click, so it begins with a small one. It ends with the pointer at rest, where a flick would throw things.
    static func path(from start: CGPoint, to end: CGPoint) -> [(CGEventType, CGPoint)] {
        let distance = hypot(end.x - start.x, end.y - start.y), moves = min(24, max(6, Int(distance / 25)))
        func at(_ part: Double) -> CGPoint { CGPoint(x: start.x + (end.x - start.x) * part, y: start.y + (end.y - start.y) * part) }
        let along = (1...moves).map { (CGEventType.leftMouseDragged, at(Double($0) / Double(moves))) }
        return [(.mouseMoved, start), (.leftMouseDown, start), (.leftMouseDragged, at(min(0.5, 5 / max(distance, 1))))] + along + [(.leftMouseDragged, end), (.leftMouseUp, end)]
    }

    static func sendWithPointer(from start: CGPoint, to end: CGPoint, held: CGEventFlags) async {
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

    @concurrent static func click(at point: CGPoint, times: Int) async {
        await borrowed { post in
            post(.mouseMoved, point, 0, [])
            try? await Task.sleep(for: .milliseconds(30))
            for count in 1...Int64(times) {
                post(.leftMouseDown, point, count, [])
                try? await Task.sleep(for: .milliseconds(20))
                post(.leftMouseUp, point, count, [])
                try? await Task.sleep(for: .milliseconds(20))
            }
        }
    }

    /// Never left held down, even if the task is cancelled here: nothing in `body` stops early.
    static func borrowed(_ body: (Post) async -> Void) async {
        let home = CGEvent(source: nil)?.location
        // The user's hand would otherwise pull it away on the way.
        CGAssociateMouseAndMouseCursorPosition(0)
        await body { post($0, at: $1, count: $2, held: $3) }
        CGAssociateMouseAndMouseCursorPosition(1)
        if let home { CGWarpMouseCursorPosition(home) }
    }

    private static func post(_ kind: CGEventType, at point: CGPoint, count: Int64 = 0, held: CGEventFlags = []) {
        guard let event = CGEvent(mouseEventSource: CGEventSource(stateID: .hidSystemState), mouseType: kind, mouseCursorPosition: point, mouseButton: .left) else { return }
        event.setIntegerValueField(.mouseEventClickState, value: count)
        event.flags = held
        event.post(tap: .cghidEventTap)
    }
}
