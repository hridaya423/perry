import AppKit
import PerryCore

/// A choice in a menu that is open. Menus float above the window, so a click sent to the window goes to what is underneath.
struct MenuChoice {
    let element: AXUIElement
    let title: String

    init?(at point: CGPoint, pid: pid_t) {
        guard let hit = Self.hit(point, pid), AXQuery.string(hit, kAXRoleAttribute) == kAXMenuItemRole else { return nil }
        (element, title) = (hit, AXQuery.string(hit, kAXTitleAttribute) ?? "")
        guard !title.isEmpty else { return nil }
    }

    /// One of the choices in a menu opened at this place.
    init?(named name: String, among choices: [MenuChoice]) {
        let wanted = MenuCommand.key(name), exact = choices.filter { MenuCommand.key($0.title) == wanted }
        // Finder calls the item that opens its tags "Tags… Customise Folder…".
        let found = exact.isEmpty ? choices.filter { MenuCommand.key($0.title).hasPrefix(wanted + " ") } : exact
        guard let first = found.first, Set(found.map(\.title)).count == 1 else { return nil }
        self = first
    }

    private init(_ element: AXUIElement, title: String) { (self.element, self.title) = (element, title) }

    static func choices(near point: CGPoint, pid: pid_t) -> [MenuChoice] {
        for (x, y) in [(12.0, 12.0), (12.0, -12.0), (-12.0, 12.0)] {
            guard let hit = hit(CGPoint(x: point.x + x, y: point.y + y), pid),
                  let menu = AXQuery.string(hit, kAXRoleAttribute) == kAXMenuRole ? hit : AXQuery.element(hit, kAXParentAttribute),
                  AXQuery.string(menu, kAXRoleAttribute) == kAXMenuRole else { continue }
            let choices = AXQuery.elements(menu, kAXChildrenAttribute).compactMap { item in
                AXQuery.string(item, kAXTitleAttribute).flatMap { $0.isEmpty ? nil : MenuChoice(item, title: $0) }
            }
            if !choices.isEmpty { return choices }
        }
        return []
    }

    static func told(_ choices: [MenuChoice]) -> String { choices.prefix(120).map(\.title).joined(separator: " | ") + (choices.count > 120 ? " | and \(choices.count - 120) more" : "") }

    /// False when it is still open after `limit`. A choice that opens more choices stays open.
    func closes(at point: CGPoint, pid: pid_t, within limit: Duration) async -> Bool {
        guard AXQuery.elements(element, kAXChildrenAttribute).isEmpty else { return false }
        let app = AXUIElementCreateApplication(pid), deadline = ContinuousClock.now + limit
        AXUIElementSetMessagingTimeout(app, 0.1)
        while ContinuousClock.now < deadline, !Task.isCancelled {
            var hit: AXUIElement?
            let answer = AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit)
            if answer != .cannotComplete, hit.flatMap({ AXQuery.string($0, kAXRoleAttribute) }) != kAXMenuItemRole { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        PerfMark.mark("steps.menu_stayed")
        return false
    }

    private static func hit(_ point: CGPoint, _ pid: pid_t) -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        var hit: AXUIElement?
        return AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit) == .success ? hit : nil
    }
}
