import AppKit
import ApplicationServices
import PerryGuide

struct LocalTalkObserver: GuideObserving {
    let hint: ScreenTargetHint
    let pointerAXPoint: CGPoint
    let targetStore: ScreenGuideTargetStore
    let changes = AXAppChangeMonitor()

    enum Failure: Error, Sendable {
        case accessibilityNotTrusted
        case noTargetWindow
    }

    /// The request waits for this. What is near the pointer only helps with "this one", and a busy app gives it up.
    private static let nearbyLimit: Duration = .milliseconds(400)
    private static let pictureLimit: Duration = .milliseconds(1200)
    private static let maxSiblingDescribes = 30
    private static let maxHitChildDescribes = 10
    private static let screenshotMaxPoints = 1600
    private static let jpegQuality: CGFloat = 0.75

    func observe() async throws -> GuideObservation {
        try await Self.addingPicture(to: observeElements())
    }

    func awaitUIChange(within: Duration) async -> Bool {
        guard let pid = await targetStore.current()?.processID ?? hint.processID else { return false }
        return await changes.waitForChange(pid: pid, within: within)
    }

    func observeElements() async throws -> GuideObservation {
        guard AXIsProcessTrusted() else { throw Failure.accessibilityNotTrusted }
        let hint = self.hint
        let anchor = pointerAXPoint
        guard let window = await Self.resolve(hint, anchor) else { throw Failure.noTargetWindow }
        let elements = await within(Self.nearbyLimit) { await Self.nearby(window, anchor) }
        if elements == nil { PerfMark.mark("talk.capture_app_busy") }
        await targetStore.set(window.hint)
        return GuideObservation(
            snapshot: AXSnapshot(appBundleID: window.bundleID, windowTitle: window.title, elements: elements ?? []),
            processID: window.pid,
            windowID: window.windowID,
            windowBounds: AXElementFrame(
                x: Double(window.bounds.minX), y: Double(window.bounds.minY),
                width: Double(window.bounds.width), height: Double(window.bounds.height)
            ),
            observationID: "local-\(window.windowID)-\(Int(Date().timeIntervalSince1970 * 1000))"
        )
    }

    @concurrent private static func resolve(_ hint: ScreenTargetHint, _ anchor: CGPoint) async -> ResolvedWindow? {
        resolveWindow(hint: hint, anchor: anchor)
    }

    /// Nil when the app doesn't answer.
    @concurrent private static func nearby(_ window: ResolvedWindow, _ anchor: CGPoint) async -> [AXElement]? {
        guard Keys.isAnswering(window.pid) else { return nil }
        return elementIndex(pid: window.pid, bounds: window.bounds, anchor: anchor) + MenuBarReader.elements(pid: window.pid)
    }

    struct ResolvedWindow: Sendable {
        let pid: pid_t
        let windowID: Int64
        let title: String
        let bounds: CGRect
        let bundleID: String

        var hint: ScreenTargetHint {
            ScreenTargetHint(bundleID: bundleID, processID: pid, windowID: windowID, windowTitle: title)
        }
    }

    private static func resolveWindow(hint: ScreenTargetHint, anchor: CGPoint) -> ResolvedWindow? {
        let ownPID = ProcessInfo.processInfo.processIdentifier
        if let windowID = hint.windowID,
           let info = WindowList.copy([.optionIncludingWindow], CGWindowID(windowID))?.first,
           (info[kCGWindowIsOnscreen as String] as? Bool) == true, (info[kCGWindowOwnerPID as String] as? Int32) != ownPID {
            return resolved(info)
        }
        let onScreen = WindowList.copy([.optionOnScreenOnly]) ?? []
        func layer0Window(matching predicate: ([String: Any]) -> Bool) -> [String: Any]? {
            onScreen.first {
                ($0[kCGWindowLayer as String] as? Int) == 0
                    && ($0[kCGWindowOwnerPID as String] as? Int32) != ownPID
                    && !EnvironmentProbe.isAdornment($0)
                    && predicate($0)
            }
        }
        if let info = layer0Window(matching: { info in
            guard let dict = info[kCGWindowBounds as String] as? [String: Any],
                  let frame = CGRect(dictionaryRepresentation: dict as CFDictionary) else { return false }
            return frame.contains(anchor)
        }) ?? hint.processID.flatMap({ pid in
            layer0Window { ($0[kCGWindowOwnerPID as String] as? Int32) == pid }
        }) ?? NSWorkspace.shared.frontmostApplication.flatMap({ app in
            app.processIdentifier == ownPID ? nil : layer0Window { ($0[kCGWindowOwnerPID as String] as? Int32) == app.processIdentifier }
        }) {
            return resolved(info)
        }
        return nil
    }

    private static func resolved(_ info: [String: Any]) -> ResolvedWindow? {
        guard let pid = info[kCGWindowOwnerPID as String] as? Int32,
              let number = info[kCGWindowNumber as String] as? Int,
              let dict = info[kCGWindowBounds as String] as? [String: Any],
              let bounds = CGRect(dictionaryRepresentation: dict as CFDictionary) else { return nil }
        return ResolvedWindow(
            pid: pid,
            windowID: Int64(number),
            title: (info[kCGWindowName as String] as? String) ?? "",
            bounds: WindowFlight.end(of: Int64(number), pid: pid) ?? bounds,
            bundleID: NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? ""
        )
    }

    private static func elementIndex(pid: pid_t, bounds: CGRect, anchor: CGPoint) -> [AXElement] {
        let app = AXUIElementCreateApplication(pid)

        let hit = AXQuery.hit(app, at: anchor) ?? matchingAXWindow(app: app, bounds: bounds) ?? app

        var described: [AXElement] = []
        var seen: [AXUIElement] = []
        func include(_ element: AXUIElement) {
            guard !seen.contains(where: { CFEqual($0, element) }) else { return }
            seen.append(element)
            if let axElement = describe(element, index: described.count) {
                described.append(axElement)
            }
        }

        include(hit)
        let parent = AXQuery.element(hit, kAXParentAttribute)
        var neighbourhoodSource = parent ?? hit
        if let parent {
            include(parent)
            if AXQuery.string(parent, kAXRoleAttribute) == "AXApplication" {
                neighbourhoodSource = hit
            }
        }
        for sibling in AXQuery.elements(neighbourhoodSource, kAXChildrenAttribute).prefix(maxSiblingDescribes) {
            include(sibling)
        }
        if neighbourhoodSource !== hit {
            for child in AXQuery.elements(hit, kAXChildrenAttribute).prefix(maxHitChildDescribes) {
                include(child)
            }
        }
        return described
    }

    private static func describe(_ element: AXUIElement, index: Int) -> AXElement? {
        guard let list = AXQuery.batch(element, [
            kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute, kAXDescriptionAttribute, kAXPositionAttribute, kAXSizeAttribute,
        ]),
              let rawRole = list[0] as? String,
              let position = AXQuery.point(list[4]),
              let size = AXQuery.size(list[5]) else { return nil }
        let role = axGuideRole(rawRole)
        return AXElement(
            stableID: "local-\(index)",
            role: role,
            label: (list[2] as? String).flatMap { $0.isEmpty ? nil : $0 }
                ?? (list[3] as? String).flatMap { $0.isEmpty ? nil : $0 },
            frame: AXElementFrame(
                x: Double(position.x), y: Double(position.y),
                width: Double(size.width), height: Double(size.height)
            ),
            isActionable: axGuideRoleIsActionable(role),
            value: nil,
            rawRole: rawRole,
            subrole: list[1] as? String,
            sensitivity: AXQuery.isSecure(role: rawRole, subrole: list[1] as? String) ? .secure : .unknown
        )
    }

    private static func matchingAXWindow(app: AXUIElement, bounds: CGRect) -> AXUIElement? {
        for window in AXQuery.elements(app, kAXWindowsAttribute) {
            guard let position = AXQuery.point(window, kAXPositionAttribute),
                  let size = AXQuery.size(window, kAXSizeAttribute),
                  abs(position.x - bounds.minX) < 4,
                  abs(position.y - bounds.minY) < 4,
                  abs(size.width - bounds.width) < 4,
                  abs(size.height - bounds.height) < 4 else { continue }
            return window
        }
        return nil
    }

    @concurrent static func addingPicture(to observation: GuideObservation) async -> GuideObservation {
        guard observation.screenshotData == nil, let pid = observation.processID, let id = observation.windowID,
              let bounds = observation.windowBounds, !Task.isCancelled, CGPreflightScreenCaptureAccess(),
              (try? GuideTargetValidator.requireUnprotected(observation)) != nil else { return observation }
        let window = ScreenWindowTarget(
            bundleID: observation.snapshot.appBundleID, processID: pid, windowID: id, title: observation.snapshot.windowTitle,
            x: bounds.x, y: bounds.y, width: bounds.width, height: bounds.height
        )
        PerfMark.mark("talk.picture_begin")
        let data: Data? = await within(pictureLimit) {
            if !WindowCamera.isShareable(window) { await WindowFlight.landed() }
            guard let camera = try? await WindowCamera.open(window),
                  let image = await camera.shot(width: Int(Double(screenshotMaxPoints) * bounds.width / max(1, bounds.width, bounds.height))),
                  !Task.isCancelled else { return nil }
            return ModelImage.jpeg(WindowEyes.resized(image, longEdge: screenshotMaxPoints), quality: jpegQuality)
        }
        guard let data, !Task.isCancelled, WindowCamera.isShareable(window) else {
            PerfMark.mark("talk.capture_no_screenshot")
            return observation
        }
        PerfMark.mark("talk.picture_ready")
        return GuideObservation(snapshot: observation.snapshot, processID: pid, windowID: id, windowBounds: bounds,
                                screenshotData: data, screenshotMIMEType: "image/jpeg", observationID: observation.observationID)
    }
}

func axGuideRole(_ rawRole: String) -> AXElement.Role {
    switch rawRole {
    case "AXButton", "button": return .button
    case "AXTextField", "AXSecureTextField", "AXTextArea", "textField": return .textField
    case "AXSlider", "slider": return .slider
    case "AXCheckBox", "checkBox": return .checkBox
    case "AXMenu", "menu": return .menu
    case "AXMenuItem", "menuItem": return .menuItem
    case "AXTabGroup", "tabGroup": return .tabGroup
    case "AXStaticText", "staticText": return .staticText
    case "AXImage", "image": return .image
    default: return .other
    }
}

func axGuideRoleIsActionable(_ role: AXElement.Role) -> Bool {
    switch role {
    case .button, .textField, .slider, .checkBox, .menu, .menuItem:
        return true
    default:
        return false
    }
}
