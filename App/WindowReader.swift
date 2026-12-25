import AppKit
import PerryCore
import PerryGuide

/// Finds a window, in front of the others or behind them, and reads what it holds without touching it.
enum WindowReader {
    enum Part: Sendable { case controls, picture, both }

    struct Control: @unchecked Sendable {
        let element: AXUIElement
        let label: String?
        let isSecure: Bool
    }

    struct Reading: Sendable {
        let window: ScreenCapturedWindow
        let controls: [String: Control]
    }

    // MARK: Finding

    /// Without a hint, the window in front.
    static func resolve(_ hint: ScreenTargetHint?) throws -> ScreenWindowTarget {
        guard let found = find(hint ?? EnvironmentProbe.frontmostTarget()) else { throw ScreenError.noTargetWindow }
        let title = found.title ?? window(found.id, of: found.pid).flatMap { AXQuery.string($0, kAXTitleAttribute) } ?? ""
        guard !TrustGuard().isWindowBlocked(WindowContext(appBundleID: found.bundleID, title: title)) else { throw ScreenError.protectedTarget }
        return ScreenWindowTarget(
            bundleID: found.bundleID, processID: found.pid, windowID: found.id, title: title,
            x: found.frame.minX, y: found.frame.minY, width: found.frame.width, height: found.frame.height, isOnScreen: found.isOnScreen
        )
    }

    private struct Listed {
        let id: Int64, pid: pid_t, bundleID: String, title: String?, frame: CGRect, isOnScreen: Bool

        init?(_ info: [String: Any], _ hint: ScreenTargetHint) {
            guard let id = info[kCGWindowNumber as String] as? Int64, let pid = info[kCGWindowOwnerPID as String] as? pid_t,
                  pid != ProcessInfo.processInfo.processIdentifier, hint.processID.map({ $0 == pid }) ?? true,
                  let frame = (info[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) }),
                  let bundleID = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier, bundleID != "com.apple.WindowManager",
                  hint.bundleID.map({ $0.caseInsensitiveCompare(bundleID) == .orderedSame }) ?? true else { return nil }
            (self.id, self.pid, self.bundleID, self.frame) = (id, pid, bundleID, frame)
            title = (info[kCGWindowName as String] as? String).flatMap { $0.isEmpty ? nil : $0 }
            isOnScreen = info[kCGWindowIsOnscreen as String] as? Bool == true
        }
    }

    private static func find(_ hint: ScreenTargetHint) -> Listed? {
        if let number = hint.windowID {
            guard let id = CGWindowID(exactly: number) else { return nil }
            return WindowList.copy(.optionIncludingWindow, id)?.lazy.compactMap { Listed($0, hint) }.first { $0.id == number }
        }
        guard hint.bundleID != nil || hint.processID != nil else { return nil }
        for scope in [CGWindowListOption.optionOnScreenOnly, .optionAll] {
            let own = (WindowList.copy([scope, .excludeDesktopElements]) ?? []).compactMap { info -> Listed? in
                guard EnvironmentProbe.layers.contains(info[kCGWindowLayer as String] as? Int ?? -1), let listed = Listed(info, hint),
                      listed.frame.width > 80, listed.frame.height > 60, !EnvironmentProbe.isAdornment(info) else { return nil }
                return listed
            }
            let found: Listed? = if let wanted = hint.windowTitle, !wanted.isEmpty {
                own.first { listed in
                    let title = listed.title ?? window(listed.id, of: listed.pid).flatMap { AXQuery.string($0, kAXTitleAttribute) }
                    return title?.caseInsensitiveCompare(wanted) == .orderedSame
                }
            } else if scope == .optionOnScreenOnly {
                own.first
            } else {
                // Windows that aren't shown come in no useful order.
                own.max { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
            }
            if let found { return found }
        }
        return nil
    }

    private static func window(_ id: Int64, of pid: pid_t) -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.25)
        if let front = AXQuery.frontWindow(app), AXQuery.windowID(front) == id { return front }
        return AXQuery.elements(app, kAXWindowsAttribute).first { AXQuery.windowID($0) == id }
    }

    // MARK: Reading

    @concurrent static func read(_ target: ScreenWindowTarget, _ part: Part) async throws -> Reading {
        try Task.checkCancellation()
        async let shot = part == .controls ? nil : picture(of: target)
        let tree = part == .picture ? Tree() : try Tree(of: target)
        let picture = try await shot
        guard part == .controls || picture != nil || !tree.elements.isEmpty else { throw ScreenError.noScreenshot }
        try Task.checkCancellation()
        return Reading(
            window: ScreenCapturedWindow(
                target: target, screenshotData: picture ?? Data(),
                accessibilitySnapshotModel: part == .picture ? nil : AXSnapshot(appBundleID: target.bundleID, windowTitle: target.title, elements: tree.elements),
                snapshotID: tree.id, values: tree.values, treeComplete: tree.isComplete
            ),
            controls: tree.controls
        )
    }

    /// Alone, so that reading a window behind others leaves the live view of the one in front running.
    private static func picture(of target: ScreenWindowTarget) async throws -> Data? {
        guard let image = try await WindowCamera.open(target, joinsFeed: false)?.shot() else { return nil }
        return await ModelImage.encoded(image, quality: 0.85)
    }

    /// Every control and text in the window, in the order the app lists them.
    private struct Tree {
        private static let mostElements = 2000, mostVisited = 12_000, limit: Duration = .seconds(5), mostText = 20_000
        private static let names = [
            kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute, kAXPositionAttribute, kAXSizeAttribute,
            kAXHiddenAttribute, kAXPlaceholderValueAttribute, kAXTitleUIElementAttribute, kAXVisibleRowsAttribute, kAXVisibleChildrenAttribute, kAXSelectedAttribute,
        ]
        /// These can hold a hundred thousand rows, and say which of them are in view.
        private static let endless: Set<String> = [kAXTableRole, kAXOutlineRole, kAXListRole]
        private static let childless: Set<String> = [kAXStaticTextRole, kAXCheckBoxRole, kAXRadioButtonRole, kAXSliderRole, kAXImageRole]

        let id = UUID().uuidString
        var elements: [AXElement] = [], values: [String: String] = [:], controls: [String: Control] = [:], isComplete = true
        /// The last row, until it has a name.
        private var row: Int?

        init() {}

        init(of target: ScreenWindowTarget) throws {
            guard let root = window(target.windowID, of: target.processID) else {
                guard Keys.isAnswering(target.processID) else { throw ScreenError.appBusy }
                isComplete = false
                return
            }
            let deadline = ContinuousClock.now + Self.limit, prefix = id.prefix(4).lowercased()
            var waiting = [root], visited = 0
            while let element = waiting.popLast() {
                visited += 1
                guard elements.count < Self.mostElements, visited < Self.mostVisited, ContinuousClock.now < deadline else {
                    isComplete = false
                    return
                }
                try Task.checkCancellation()
                guard let values = AXQuery.batch(element, Self.names), let role = values[0] as? String, values[7] as? Bool != true else { continue }
                if visited > 1 { add(element, role: role, values, id: "\(prefix)-\(elements.count)") }
                guard !Self.childless.contains(role) else { continue }
                let inView = values[10] as? [AXUIElement] ?? values[11] as? [AXUIElement]
                waiting += (inView ?? (Self.endless.contains(role) ? Array(AXQuery.elements(element, kAXChildrenAttribute).prefix(100)) : AXQuery.elements(element, kAXChildrenAttribute))).reversed()
            }
        }

        private mutating func add(_ element: AXUIElement, role: String, _ read: [Any], id: String) {
            guard let origin = AXQuery.point(read[5]), let size = AXQuery.size(read[6]), size.width > 0, size.height > 0 else { return }
            let subrole = read[1] as? String, isSecure = AXQuery.isSecure(role: role, subrole: subrole)
            let value = isSecure ? nil : ((read[4] as? String) ?? (read[4] as? NSNumber)?.stringValue).flatMap { $0.isEmpty ? nil : String($0.prefix(Self.mostText)) }
            func text(_ value: Any) -> String? { (value as? String).flatMap { $0.isEmpty ? nil : $0 } }
            let label = text(read[2]) ?? text(read[3]) ?? (role == kAXStaticTextRole ? value.map { String($0.prefix(300)) } : nil)
                ?? AXQuery.element(read[9]).flatMap { AXQuery.string($0, kAXValueAttribute) ?? AXQuery.string($0, kAXTitleAttribute) } ?? text(read[8])
            let kind = axGuideRole(role)
            elements.append(AXElement(
                stableID: id, role: kind, label: label, frame: AXElementFrame(x: origin.x, y: origin.y, width: size.width, height: size.height),
                isActionable: axGuideRoleIsActionable(kind), value: nil, rawRole: role, subrole: subrole, sensitivity: isSecure ? .secure : .unknown
            ))
            if let value { values[id] = value }
            controls[id] = Control(element: element, label: label, isSecure: isSecure)
            if role == kAXRowRole {
                if read[12] as? Bool == true { values[id] = "selected" }
                row = label == nil ? elements.count - 1 : nil
            } else if let row, let words = label ?? value {
                // A list seldom names its rows, and everyone else calls them after the first words in them.
                let unnamed = elements[row]
                if unnamed.frame.y <= origin.y + size.height / 2, origin.y + size.height / 2 < unnamed.frame.y + unnamed.frame.height, let held = controls[unnamed.stableID] {
                    let name = String(words.prefix(300))
                    elements[row].label = name
                    controls[unnamed.stableID] = Control(element: held.element, label: name, isSecure: false)
                }
                self.row = nil
            }
        }
    }
}
