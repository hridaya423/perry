import AppKit
import PerryBrain

enum InputDispatch {
    @discardableResult static func set(_ element: AXUIElement, _ attribute: CFString, _ value: CFTypeRef) -> AXError {
        guard ToolContext.mayDispatch else { return .cannotComplete }
        return AXUIElementSetAttributeValue(element, attribute, value)
    }

    @discardableResult static func perform(_ element: AXUIElement, _ action: CFString) -> AXError {
        guard ToolContext.mayDispatch else { return .cannotComplete }
        return AXUIElementPerformAction(element, action)
    }
}

extension CGEvent {
    // A revoked gesture still owes the application its release.
    private var mayPost: Bool {
        switch type {
        case .keyUp, .leftMouseUp, .rightMouseUp, .otherMouseUp: true
        default: ToolContext.mayDispatch
        }
    }

    func sendInput(to pid: pid_t) {
        if mayPost { postToPid(pid) }
    }

    func sendInput(tap: CGEventTapLocation) {
        if mayPost { post(tap: tap) }
    }
}
