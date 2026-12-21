import ApplicationServices
import Foundation

/// Selects a list row through accessibility attributes instead of a pointer, and reads the selection back. Every
/// entry point blocks on the target app, so call it off the main actor.
enum PreparedAXSelection {
    private static let timeout: Float = 0.5
    private static let maxClimb = 6
    private static let maxNodes = 60
    private static let maxDepth = 4
    private static let rowRoles: Set<String> = ["AXRow", "AXOutlineRow"]
    private static let containerRoles: Set<String> = ["AXOutline", "AXTable", "AXList", "AXBrowser"]

    private struct Located {
        let row: AXUIElement
        let container: AXUIElement?
    }

    private enum Lookup {
        case found(Located)
        case unavailable(String)
        case contradicted(String)
    }

    @concurrent static func select(_ candidate: PreparedCandidate, query: String, current: @Sendable () -> Bool) async -> PreparedAXSelectResult {
        switch locate(candidate, query: query) {
        case .unavailable(let reason): return .unavailable(reason)
        case .contradicted(let reason): return .contradicted(reason)
        case .found(let located):
            switch write(located, current: current) {
            case .stale: return .contradicted("the window changed before selection")
            case .notDone: return .unavailable("this list does not take an accessibility selection")
            case .unknown: return .unconfirmed
            case .done: return state(of: located) == .selected ? .selected : .unconfirmed
            }
        }
    }

    @concurrent static func probe(_ candidate: PreparedCandidate, query: String) async -> PreparedSelectionState {
        guard case .found(let located) = locate(candidate, query: query) else { return .unknown }
        return state(of: located)
    }

    private enum Write {
        case done, notDone, unknown, stale
    }

    private static func write(_ located: Located, current: () -> Bool) -> Write {
        let error: AXError
        if let container = located.container, isSettable(container, kAXSelectedRowsAttribute) {
            guard current() else { return .stale }
            error = AXUIElementSetAttributeValue(container, kAXSelectedRowsAttribute as CFString, [located.row] as CFArray)
        } else if isSettable(located.row, kAXSelectedAttribute) {
            guard current() else { return .stale }
            error = AXUIElementSetAttributeValue(located.row, kAXSelectedAttribute as CFString, kCFBooleanTrue)
        } else {
            return .notDone
        }
        switch error {
        case .success: return .done
        default: return .unknown
        }
    }

    private static func state(of located: Located) -> PreparedSelectionState {
        guard let selected = AXQuery.raw(located.row, kAXSelectedAttribute) as? Bool else { return .unknown }
        guard selected else { return .notSelected }
        if let container = located.container, let rows = AXQuery.raw(container, kAXSelectedRowsAttribute) as? [AXUIElement] {
            return rows.count == 1 && CFEqual(rows[0], located.row) ? .selected : .notSelected
        }
        return .selected
    }

    /// Finds the row under the candidate's position and proves it is the named one: it must belong to the same
    /// process, contain the point, and hold text equal to the query.
    private static func locate(_ candidate: PreparedCandidate, query: String) -> Lookup {
        let pid = candidate.window.processID
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, timeout)
        let point = CGPoint(x: candidate.frame.midX, y: candidate.frame.midY)
        var hit: AXUIElement?
        guard AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit) == .success, let hit else {
            return .unavailable("the app did not answer an accessibility lookup")
        }
        var hitPID: pid_t = 0
        guard AXUIElementGetPid(hit, &hitPID) == .success, hitPID == pid else {
            return .contradicted("something else is on top of the result")
        }
        guard let focused = AXQuery.element(app, kAXFocusedWindowAttribute),
              let owner = AXQuery.element(hit, kAXWindowAttribute), CFEqual(focused, owner) else {
            return .contradicted("the result is outside the focused window")
        }
        var current: AXUIElement? = hit
        var row: AXUIElement?
        for _ in 0..<maxClimb {
            guard let element = current else { break }
            if rowRoles.contains(AXQuery.string(element, kAXRoleAttribute) ?? "") {
                row = element
                break
            }
            current = AXQuery.element(element, kAXParentAttribute)
        }
        guard let row, let frame = AXQuery.frame(of: row), frame.contains(point) else {
            return .unavailable("the result is not a row I can select by accessibility")
        }
        guard matches(row, wanted: PreparedText.key(query)) else {
            return .contradicted("the row at that spot is not named \u{201C}\(query)\u{201D}")
        }
        let parent = AXQuery.element(row, kAXParentAttribute)
        let container = parent.flatMap { containerRoles.contains(AXQuery.string($0, kAXRoleAttribute) ?? "") ? $0 : nil }
        return .found(Located(row: row, container: container))
    }

    private static func matches(_ root: AXUIElement, wanted: String) -> Bool {
        var queue: [(element: AXUIElement, depth: Int)] = [(root, 0)]
        var index = 0
        while index < queue.count && !Task.isCancelled {
            let next = queue[index]
            index += 1
            for attribute in [kAXValueAttribute, kAXTitleAttribute, kAXDescriptionAttribute] {
                if let text = AXQuery.string(next.element, attribute), PreparedText.key(text) == wanted { return true }
            }
            if next.depth < maxDepth, queue.count < maxNodes {
                let children = AXQuery.elements(next.element, kAXChildrenAttribute)
                queue += children.prefix(maxNodes - queue.count).map { ($0, next.depth + 1) }
            }
        }
        return false
    }

    private static func isSettable(_ element: AXUIElement, _ attribute: String) -> Bool {
        var settable: DarwinBoolean = false
        return AXUIElementIsAttributeSettable(element, attribute as CFString, &settable) == .success && settable.boolValue
    }
}
