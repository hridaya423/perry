import AppKit

enum AXQuery {
    /// macOS waits 6 seconds for each answer unless told otherwise, and every element but the one a limit was set on counts as
    /// "otherwise". Only the system-wide element sets the limit for all of them, so nothing else may set one on it.
    static func limitWaiting() { AXUIElementSetMessagingTimeout(AXUIElementCreateSystemWide(), 0.25) }

    /// What is on the screen here, in any app. A question to the whole system about something Perry itself draws is answered by Perry, which is
    /// waiting for that answer, so there the app under it is asked.
    static func anything(at point: CGPoint, orIn pid: pid_t?) -> AXUIElement? {
        let isUnderOurs = (WindowList.copy([.optionOnScreenOnly]) ?? []).contains {
            $0[kCGWindowOwnerPID as String] as? pid_t == ProcessInfo.processInfo.processIdentifier && ($0[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) }?.contains(point) == true
        }
        guard let element = isUnderOurs ? pid.map(AXUIElementCreateApplication) : AXUIElementCreateSystemWide() else { return nil }
        return hit(element, at: point)
    }

    static func hit(_ app: AXUIElement, at point: CGPoint) -> AXUIElement? { answer(app, at: point).hit }

    static func answer(_ app: AXUIElement, at point: CGPoint) -> (hit: AXUIElement?, error: AXError) {
        guard maySafelyAsk(app) else { return (nil, .notImplemented) }
        var hit: AXUIElement?
        let error = AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit)
        return (error == .success ? hit : nil, error)
    }

    // Stage Manager may report thumbnail geometry. Match WindowServer identity, never a guessed rectangle.
    private typealias GetWindow = @convention(c) (AXUIElement, UnsafeMutablePointer<CGWindowID>) -> AXError
    private static let getWindow = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_AXUIElementGetWindow")
        .map { unsafeBitCast($0, to: GetWindow.self) }

    static func windowID(_ window: AXUIElement) -> Int64? {
        var id: CGWindowID = 0
        guard let getWindow, getWindow(window, &id) == .success, id != 0 else { return nil }
        return Int64(id)
    }

    /// While a name is edited in place, as in Finder, the box for it has the focus and floats outside every window, so no window says it has it.
    static func frontWindow(_ app: AXUIElement) -> AXUIElement? {
        element(app, kAXFocusedWindowAttribute) ?? element(app, kAXMainWindowAttribute)
    }

    /// macOS answers for Perry's own windows on the thread that asks, and there SwiftUI can lock up for good on any thread but the main one.
    static func maySafelyAsk(_ element: AXUIElement) -> Bool {
        var pid: pid_t = 0
        return Thread.isMainThread || AXUIElementGetPid(element, &pid) != .success || pid != getpid()
    }

    static func batch(_ element: AXUIElement, _ names: [String]) -> [Any]? {
        guard maySafelyAsk(element) else { return nil }
        var result: CFArray?
        guard AXUIElementCopyMultipleAttributeValues(element, names as CFArray, [], &result) == .success,
              let values = result as? [Any], values.count == names.count else { return nil }
        return values
    }

    /// What a box or a document says. A new note has no value at all until something is written in it.
    static func words(_ field: AXUIElement) -> String? {
        guard let values = batch(field, [kAXValueAttribute, kAXNumberOfCharactersAttribute]) else { return nil }
        return values[0] as? String ?? (values[1] as? Int == 0 ? "" : nil)
    }

    static func element(_ value: Any) -> AXUIElement? {
        let ref = value as CFTypeRef
        guard CFGetTypeID(ref) == AXUIElementGetTypeID() else { return nil }
        return (ref as! AXUIElement)
    }

    static func raw(_ element: AXUIElement, _ attribute: String) -> CFTypeRef? {
        guard maySafelyAsk(element) else { return nil }
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success else { return nil }
        return value
    }

    static func element(_ element: AXUIElement, _ attribute: String) -> AXUIElement? {
        guard let value = raw(element, attribute) else { return nil }
        return Self.element(value)
    }

    static func elements(_ element: AXUIElement, _ attribute: String) -> [AXUIElement] {
        raw(element, attribute) as? [AXUIElement] ?? []
    }

    static func string(_ element: AXUIElement, _ attribute: String) -> String? {
        raw(element, attribute) as? String
    }

    static func bool(_ element: AXUIElement, _ attribute: String) -> Bool {
        raw(element, attribute) as? Bool == true
    }

    static func point(_ value: Any) -> CGPoint? {
        guard CFGetTypeID(value as CFTypeRef) == AXValueGetTypeID() else { return nil }
        var point = CGPoint.zero
        return AXValueGetValue(value as! AXValue, .cgPoint, &point) ? point : nil
    }

    static func size(_ value: Any) -> CGSize? {
        guard CFGetTypeID(value as CFTypeRef) == AXValueGetTypeID() else { return nil }
        var size = CGSize.zero
        return AXValueGetValue(value as! AXValue, .cgSize, &size) ? size : nil
    }

    static func point(_ element: AXUIElement, _ attribute: String) -> CGPoint? { raw(element, attribute).flatMap { point($0) } }
    static func size(_ element: AXUIElement, _ attribute: String) -> CGSize? { raw(element, attribute).flatMap { size($0) } }

    static func frame(of element: AXUIElement) -> CGRect? {
        guard let origin = point(element, kAXPositionAttribute), let size = size(element, kAXSizeAttribute) else { return nil }
        return CGRect(origin: origin, size: size)
    }

    static func isSecure(role: String?, subrole: String?) -> Bool { [role, subrole].contains(kAXSecureTextFieldSubrole) }

    /// Apps built on Chromium describe their windows only once something has asked them to.
    static func warm(_ pid: pid_t? = nil) {
        guard let pid = pid ?? NSWorkspace.shared.frontmostApplication?.processIdentifier, pid != ProcessInfo.processInfo.processIdentifier else { return }
        Task.detached(priority: .utility) {
            AXUIElementSetAttributeValue(AXUIElementCreateApplication(pid), "AXManualAccessibility" as CFString, kCFBooleanTrue)
        }
    }
}
