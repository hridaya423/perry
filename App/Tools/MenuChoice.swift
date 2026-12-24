import AppKit
import PerryCore

/// A choice in a menu that is open. Menus float above the window, so a click sent to the window goes to what is underneath.
struct MenuChoice {
    let element: AXUIElement
    let title: String
    /// Where a control inside an item is, such as Finder's coloured tags. It answers only to the pointer.
    private(set) var place: CGPoint?

    init?(at point: CGPoint, pid: pid_t) { self.init(Self.hit(point, pid)) }

    init?(_ hit: AXUIElement?) {
        guard let hit, AXQuery.string(hit, kAXRoleAttribute) == kAXMenuItemRole else { return nil }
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

    /// The menu that a right click at this place opened.
    static func opened(at place: CGPoint, pid: pid_t?) async -> [MenuChoice]? {
        let deadline = ContinuousClock.now + .milliseconds(300)
        while ContinuousClock.now < deadline, !Task.isCancelled {
            let choices = choices(near: place, pid: pid)
            if !choices.isEmpty { return choices }
            try? await Task.sleep(for: .milliseconds(10))
        }
        return nil
    }

    var processID: pid_t? {
        var pid: pid_t = 0
        return AXUIElementGetPid(element, &pid) == .success ? pid : nil
    }

    /// Of whichever app is there when no app is given. The Dock and the desktop are never the app in front.
    static func choices(near point: CGPoint, pid: pid_t?) -> [MenuChoice] {
        for (x, y) in [(12.0, 12.0), (12.0, -12.0), (-12.0, 12.0), (0, 0)] {
            // An icon in the Dock holds the menu that floats above it.
            guard let hit = hit(CGPoint(x: point.x + x, y: point.y + y), pid),
                  let menu = ([hit, AXQuery.element(hit, kAXParentAttribute)].compactMap(\.self) + AXQuery.elements(hit, kAXChildrenAttribute)).first(where: { AXQuery.string($0, kAXRoleAttribute) == kAXMenuRole }) else { continue }
            let choices = AXQuery.elements(menu, kAXChildrenAttribute).flatMap { item in
                (AXQuery.string(item, kAXTitleAttribute).flatMap { $0.isEmpty ? nil : MenuChoice(item, title: $0) }.map { [$0] } ?? []) + inside(item)
            }
            if !choices.isEmpty { return choices }
        }
        return []
    }

    private static func inside(_ element: AXUIElement, depth: Int = 0) -> [MenuChoice] {
        guard depth < 3 else { return [] }
        return AXQuery.elements(element, kAXChildrenAttribute).prefix(24).flatMap { child -> [MenuChoice] in
            guard let role = AXQuery.string(child, kAXRoleAttribute), role != kAXMenuRole else { return [] }
            guard [kAXRadioButtonRole, kAXCheckBoxRole, kAXButtonRole].contains(role) else { return inside(child, depth: depth + 1) }
            guard let name = [kAXTitleAttribute, kAXDescriptionAttribute].lazy.compactMap({ AXQuery.string(child, $0) }).first(where: { !$0.isEmpty }), let frame = AXQuery.frame(of: child) else { return [] }
            var choice = MenuChoice(child, title: name)
            choice.place = CGPoint(x: frame.midX, y: frame.midY)
            return [choice]
        }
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

    static func hit(_ point: CGPoint, _ pid: pid_t?) -> AXUIElement? {
        guard let pid else { return AXQuery.anything(at: point, orIn: nil) }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        var hit: AXUIElement?
        return AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit) == .success ? hit : nil
    }
}
