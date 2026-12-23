import AppKit
import os

/// Anything in an Open or Save panel. A process of macOS draws the files there, so a click sent to the app never reaches them.
struct PanelItem: @unchecked Sendable {
    private let element: AXUIElement

    init(_ element: AXUIElement) { self.element = element }

    /// macOS won't say what is at a point inside a panel, only that something split in two is there. The names in the window do.
    static func at(_ point: CGPoint, in window: ScreenWindowTarget, runID: UUID) async -> PanelItem? {
        let app = AXUIElementCreateApplication(window.processID)
        AXUIElementSetMessagingTimeout(app, 0.1)
        var hit: AXUIElement?
        guard AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit) == .success, let hit, AXQuery.string(hit, kAXRoleAttribute) == kAXSplitGroupRole || isPanel(hit),
              case .controls(let controls, let session, _, _) = await SharedLook.open(EnvironmentProbe.frontmostTarget(), runID: runID),
              let item = controls.first(where: { $0.role != kAXImageRole && VerifiedPlan.pressableRoles.contains($0.role) && $0.frame.contains(point) })
                ?? controls.first(where: { $0.role == kAXImageRole && $0.frame.insetBy(dx: -12, dy: -4).union($0.frame.height > 40 ? $0.frame.offsetBy(dx: 0, dy: 24) : $0.frame).contains(point) }) else { return nil }
        return await session.panelItem(item.id)
    }

    static func isPanel(_ window: AXUIElement) -> Bool { ["open-panel", "save-panel", "GoToWindow"].contains(AXQuery.string(window, kAXIdentifierAttribute) ?? "") }

    private static let known = OSAllocatedUnfairLock(initialState: [pid_t: Bool]())

    /// Part of macOS itself. Anything else inside another app's window is left alone.
    static func isTrusted(_ pid: pid_t) -> Bool {
        if let answer = known.withLock({ $0[pid] }) { return answer }
        var path = [CChar](repeating: 0, count: 4096)
        let isOurs = proc_pidpath(pid, &path, UInt32(path.count)) > 0 && String(cString: path).hasPrefix("/System/Library/")
        known.withLock { known in
            if known.count > 50 { known = [:] }
            known[pid] = isOurs
        }
        return isOurs
    }

    /// Selects it, opens it with two clicks, or opens its menu. False when it takes none of these and nothing was done.
    func press(clicks: Int = 1, button: CGMouseButton = .left) -> Bool {
        if button == .right { return perform(kAXShowMenuAction, element) }
        if clicks > 1 { return perform("AXOpen", element) || perform(kAXPressAction, element) }
        if perform(kAXPressAction, element) || select() { return true }
        // The list selects the thing that stands in it, which is often a group around the picture.
        var current = element, item: AXUIElement?
        for _ in 0..<6 {
            guard let holder = AXQuery.element(current, kAXParentAttribute) else { return false }
            if item == nil, AXQuery.string(holder, kAXRoleAttribute) == kAXListRole { item = current }
            var isSettable: DarwinBoolean = false
            if let item, AXUIElementIsAttributeSettable(holder, kAXSelectedChildrenAttribute as CFString, &isSettable) == .success, isSettable.boolValue {
                return AXUIElementSetAttributeValue(holder, kAXSelectedChildrenAttribute as CFString, [item] as CFArray) == .success
            }
            current = holder
        }
        return false
    }

    /// A row in a panel says that it was selected and does nothing. Its list does as it is told.
    func select() -> Bool {
        guard AXQuery.string(element, kAXRoleAttribute) == kAXRowRole, let list = AXQuery.element(element, kAXParentAttribute) else { return false }
        var isSettable: DarwinBoolean = false
        guard AXUIElementIsAttributeSettable(list, kAXSelectedRowsAttribute as CFString, &isSettable) == .success, isSettable.boolValue else { return false }
        return AXUIElementSetAttributeValue(list, kAXSelectedRowsAttribute as CFString, [element] as CFArray) == .success
    }

    private func perform(_ action: String, _ element: AXUIElement) -> Bool {
        var names: CFArray?
        guard AXUIElementCopyActionNames(element, &names) == .success, (names as? [String])?.contains(action) == true else { return false }
        let sent = AXUIElementPerformAction(element, action as CFString)
        // Opening a file closes the panel before it can answer.
        return sent == .success || sent == .cannotComplete
    }
}
