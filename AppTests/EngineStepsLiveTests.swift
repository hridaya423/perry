import AppKit
import os
import PerryBrain
import ScreenCaptureKit
import XCTest
@testable import Perry

/// Runs steps through Perry's engine with no model, so every millisecond printed is Perry's own or the app's.
/// PERRY_STEPS is a file: "app <bundle id>" brings an app to the front, and "do <step> | <step>" is one `ui.do` call.
@MainActor
final class EngineStepsLiveTests: XCTestCase {
    func testLiveSteps() async throws {
        guard let path = ProcessInfo.processInfo.environment["PERRY_STEPS"] else { throw XCTSkip("Set PERRY_STEPS to run.") }
        let service = ScreenWorkerService(configuration: nil), observations = AgentObservationStore(), runID = UUID()
        let tool = NamedStepsTool(worker: ToolWorkerContext(workers: service, lease: ForegroundWorkerLease(), observations: observations))
        observations.begin("", seesPictures: true, runID: runID)
        for line in try String(contentsOfFile: path, encoding: .utf8).split(separator: "\n") {
            let (kind, rest) = (line.prefix { $0 != " " }, line.drop { $0 != " " }.dropFirst())
            if kind == "app" {
                let url = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: String(rest))), configuration = NSWorkspace.OpenConfiguration()
                configuration.activates = true
                configuration.arguments = ["-ApplePersistenceIgnoreState", "YES"]
                _ = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration)
                try await Task.sleep(for: .milliseconds(1500))
                continue
            }
            if kind == "quit" { try await Self.quit(String(rest)) }
            if kind == "bounds" { await Self.bounds() }
            if kind == "cursor" { Self.cursor() }
            if kind == "windows" { await Self.windows() }
            if kind == "shot" { try await Self.shot(String(rest)) }
            if kind == "wait" { try await Task.sleep(for: .milliseconds(Int(rest) ?? 500)) }
            if kind == "frames" { try await FrameProbe().run() }
            if kind == "ax" { print("EYES AX \(Self.focus())") }
            if kind == "tree" { print("EYES TREE \(rest)\n\(Self.tree(around: String(rest)))") }
            if kind == "hit" { Self.hit(String(rest)) }
            if kind == "pasteboard" { print("EYES DRAGS \(NSPasteboard(name: .drag).changeCount) pointer \(CGEvent(source: nil)?.location ?? .zero)") }
            if kind == "try" { try await Self.attempt(String(rest)) }
            if kind == "select" { await Self.select(String(rest)) }
            if kind == "raw" { await Self.raw() }
            if kind == "look" {
                let look = try XCTUnwrap(ScreenTools(workers: service, lease: nil, observations: observations).executors.first), start = ContinuousClock.now
                let seen = try await look.run(ToolCall(id: UUID().uuidString, name: "screen.observe", arguments: .object([:])), context: ToolContext(surface: .agent, runID: runID))
                print("EYES \(Int(start.duration(to: .now) / .milliseconds(1))) ms LOOK | \(seen.content.count) parts => \(seen.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: " ").prefix(500).replacing("\n", with: " / "))")
            }
            guard kind == "do" else { continue }
            let steps = rest.components(separatedBy: " | ").map(JSONValue.string), start = ContinuousClock.now
            let early = OSAllocatedUnfairLock<(ToolResult, ContinuousClock.Instant)?>(initialState: nil)
            var context = ToolContext(surface: .agent, runID: runID)
            context.preview = { result in early.withLock { $0 = (result, .now) } }
            let result = try await tool.run(ToolCall(id: UUID().uuidString, name: NamedStepsTool.name, arguments: .object(["steps": .array(steps)])), context: context)
            if let (shown, at) = early.withLock({ $0 }) { print("EYES AHEAD \(Int(at.duration(to: .now) / .milliseconds(1))) ms \(shown == result ? "used" : "thrown away")") }
            let took = Int(start.duration(to: .now) / .milliseconds(1))
            let text = result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: " ")
            print("EYES \(took) ms\(result.isError ? " ERROR" : "") | \(rest) => \(text.prefix(900).replacing("\n", with: " / "))")
        }
        try? await service.shutdown()
    }

    private static func quit(_ bundle: String) async throws {
        for app in NSRunningApplication.runningApplications(withBundleIdentifier: bundle) { app.terminate() }
        for round in 0..<40 {
            let left = NSRunningApplication.runningApplications(withBundleIdentifier: bundle)
            if left.isEmpty { return }
            // A document nobody saved keeps the app open to ask about it.
            if round == 15 { for app in left { app.forceTerminate() } }
            try await Task.sleep(for: .milliseconds(100))
        }
    }

    /// What decides whether Perry types into the place that has the cursor.
    private static func cursor() {
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier else { return }
        let app = AXUIElementCreateApplication(pid)
        guard let window = AXQuery.frontWindow(app), let field = AXQuery.element(app, kAXFocusedUIElementAttribute) else { return print("EYES CURSOR none") }
        var editable = DarwinBoolean(false)
        let error = AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute as CFString, &editable)
        print("EYES CURSOR window \(AXQuery.batch(window, [kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute, kAXDocumentAttribute, kAXMinimizedAttribute, "AXModal"]).map { "\($0)" } ?? "none") children \(AXQuery.elements(window, kAXChildrenAttribute).map { AXQuery.string($0, kAXRoleAttribute) ?? "?" }) target “\(VerifiedAXSession.frontTarget(EnvironmentProbe.frontmostTarget())?.title ?? "none")” field \(AXQuery.batch(field, [kAXRoleAttribute, kAXSubroleAttribute, kAXWindowAttribute, kAXSelectedTextRangeAttribute, kAXEnabledAttribute, kAXIdentifierAttribute, kAXValueAttribute]).map { "\($0)" } ?? "none") settable \(error.rawValue) \(editable) sheet \(CursorText.isInSheet(field, window))".replacing("\n", with: " "))
    }

    /// Every ordinary window of the front app from the top down, and what accessibility says is in it.
    private static func windows() async {
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier else { return }
        let app = AXUIElementCreateApplication(pid), known = AXQuery.elements(app, kAXWindowsAttribute)
        func told(_ element: AXUIElement, _ depth: Int) -> String {
            let children = AXQuery.elements(element, kAXChildrenAttribute)
            return "\(AXQuery.string(element, kAXRoleAttribute) ?? "?")/\(AXQuery.string(element, kAXSubroleAttribute) ?? "")#\(AXQuery.string(element, kAXIdentifierAttribute) ?? "")“\(AXQuery.string(element, kAXTitleAttribute) ?? "")”" + (depth == 0 || children.isEmpty ? "" : "(" + children.prefix(6).map { told($0, depth - 1) }.joined(separator: ", ") + ")")
        }
        for row in (WindowList.copy([.optionOnScreenOnly]) ?? []).filter({ $0[kCGWindowOwnerPID as String] as? pid_t == pid }).prefix(5) {
            let id = row[kCGWindowNumber as String] as? Int64 ?? 0
            print("EYES WINDOW \(id) layer \(row[kCGWindowLayer as String] ?? "") alpha \(row[kCGWindowAlpha as String] ?? "") “\(row[kCGWindowName as String] ?? "-")” \((row[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) } ?? .zero) adornment \(EnvironmentProbe.isAdornment(row)) ax \(known.first { AXQuery.windowID($0) == id }.map { told($0, 3) } ?? "none")")
        }
    }

    /// Saves the picture Perry would send of the front window.
    private static func shot(_ path: String) async throws {
        let target = try XCTUnwrap(VerifiedAXSession.frontTarget(EnvironmentProbe.frontmostTarget())), start = ContinuousClock.now
        let camera = try await WindowCamera.open(target, titleMustMatch: false), image = await camera?.shot()
        print("EYES SHOT \(Int(start.duration(to: .now) / .milliseconds(1))) ms \(image.map { "\($0.width) by \($0.height)" } ?? "none")")
        guard let image, let data = NSBitmapImageRep(cgImage: image).representation(using: .jpeg, properties: [.compressionFactor: 0.7]) else { return }
        try data.write(to: URL(filePath: path))
    }

    /// The size of the front window according to everybody who knows it, twice a second for four seconds.
    private static func bounds() async {
        for _ in 0..<8 {
            let hint = EnvironmentProbe.frontmostTarget(), id = hint.windowID ?? 0
            let row = await Task.detached { WindowList.copy(.optionIncludingWindow, CGWindowID(id))?.first?[kCGWindowBounds as String] as? NSDictionary }.value
            let screen = (try? await SCShareableContent.current)?.windows.first { $0.windowID == CGWindowID(id) }
            let window = hint.processID.flatMap { AXQuery.frontWindow(AXUIElementCreateApplication($0)) }
            print("EYES BOUNDS \(id) list \(row.flatMap { CGRect(dictionaryRepresentation: $0) } ?? .zero) capture \(screen?.frame ?? .zero) app \(window.flatMap(AXQuery.frame) ?? .zero)")
            try? await Task.sleep(for: .milliseconds(500))
        }
    }

    /// What macOS says is at a point of the screen, and which process owns it.
    private static func hit(_ point: String) {
        let at = point.split(separator: ",").compactMap { Float($0) }
        guard at.count >= 2, let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier else { return }
        for (name, root) in [("app", AXUIElementCreateApplication(pid)), ("screen", AXUIElementCreateSystemWide())] {
            var hit: AXUIElement?
            let error = AXUIElementCopyElementAtPosition(root, at[0], at[1], &hit)
            var owner: pid_t = 0, actions: CFArray?
            if let hit { AXUIElementGetPid(hit, &owner); AXUIElementCopyActionNames(hit, &actions) }
            print("EYES HIT \(name) \(error.rawValue) \(hit.flatMap { AXQuery.string($0, kAXRoleAttribute) } ?? "nothing") “\(hit.flatMap { AXQuery.string($0, kAXTitleAttribute) } ?? "")” pid \(owner) of \(pid) \(actions as? [String] ?? [])")
            if at.count == 3, name == "app", let hit { print("EYES HIT press \(AXUIElementPerformAction(hit, kAXPressAction as CFString).rawValue)") }
        }
    }

    /// "way x,y": one way of pressing a place on screen.
    private static func attempt(_ rest: String) async throws {
        let parts = rest.split(separator: " "), at = parts[1].split(separator: ",").compactMap { Double($0) }, point = CGPoint(x: at[0], y: at[1])
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier else { return }
        var hit: AXUIElement?
        AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(point.x), Float(point.y), &hit)
        var chain: [String] = [], next = hit, row: AXUIElement?
        while let element = next, chain.count < 9 {
            var actions: CFArray?, settable: DarwinBoolean = false
            AXUIElementCopyActionNames(element, &actions)
            AXUIElementIsAttributeSettable(element, kAXSelectedAttribute as CFString, &settable)
            let role = AXQuery.string(element, kAXRoleAttribute) ?? "?"
            if role == kAXRowRole { row = element }
            chain.append("\(role)\(actions as? [String] ?? [])\(settable.boolValue ? "+selected" : "")")
            next = AXQuery.element(element, kAXParentAttribute)
        }
        print("EYES CHAIN \(chain.joined(separator: " < "))")
        func click(_ post: (CGEvent) -> Void) {
            for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
                guard let event = CGEvent(mouseEventSource: CGEventSource(stateID: .privateState), mouseType: kind, mouseCursorPosition: point, mouseButton: .left) else { return }
                event.setIntegerValueField(.mouseEventClickState, value: 1)
                post(event)
            }
        }
        switch parts[0] {
        case "axopen": print("EYES TRY \(hit.map { AXUIElementPerformAction($0, "AXOpen" as CFString).rawValue } ?? -1)")
        case "selected": print("EYES TRY \(row.map { AXUIElementSetAttributeValue($0, kAXSelectedAttribute as CFString, kCFBooleanTrue).rawValue } ?? -1)")
        case "rows":
            if let row, let outline = AXQuery.element(row, kAXParentAttribute) { print("EYES TRY \(AXUIElementSetAttributeValue(outline, kAXSelectedRowsAttribute as CFString, [row] as CFArray).rawValue)") }
        case "focusrows":
            if let row, let outline = AXQuery.element(row, kAXParentAttribute) {
                print("EYES TRY focus \(AXUIElementSetAttributeValue(outline, kAXFocusedAttribute as CFString, kCFBooleanTrue).rawValue) rows \(AXUIElementSetAttributeValue(outline, kAXSelectedRowsAttribute as CFString, [row] as CFArray).rawValue)")
            }
        case "pid": click { $0.postToPid(pid) }
        case "session":
            let was = CGEvent(source: nil)?.location ?? .zero
            click { $0.post(tap: .cgSessionEventTap) }
            CGWarpMouseCursorPosition(was)
        default: break
        }
        try await Task.sleep(for: .milliseconds(700))
    }

    /// Every way there is to select something in a panel, and whether its Open button noticed.
    private static func select(_ name: String) async {
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier, let window = AXQuery.frontWindow(AXUIElementCreateApplication(pid)) else { return }
        var found: AXUIElement?, open: AXUIElement?, queue = [window], index = 0
        while index < queue.count, index < 1500 {
            let element = queue[index], title = AXQuery.string(element, kAXTitleAttribute), role = AXQuery.string(element, kAXRoleAttribute)
            index += 1
            if title == name, role == kAXImageRole { found = element }
            if title == "Open", role == kAXButtonRole { open = element }
            queue += AXQuery.elements(element, kAXChildrenAttribute)
        }
        guard let found, let open else { return print("EYES SELECT not found") }
        func settable(_ element: AXUIElement, _ name: String) -> Bool {
            var answer: DarwinBoolean = false
            return AXUIElementIsAttributeSettable(element, name as CFString, &answer) == .success && answer.boolValue
        }
        func report(_ what: String, _ error: AXError) async {
            try? await Task.sleep(for: .milliseconds(250))
            print("EYES SELECT \(what): \(error.rawValue), Open \(AXQuery.bool(open, kAXEnabledAttribute))")
        }
        var item = found, chain: [AXUIElement] = []
        while let parent = AXQuery.element(item, kAXParentAttribute), chain.count < 6 { chain.append(parent); item = parent }
        for (level, element) in ([found] + chain).enumerated() {
            let role = AXQuery.string(element, kAXRoleAttribute) ?? "?"
            print("EYES SELECT level \(level) \(role) selected \(settable(element, kAXSelectedAttribute)) focused \(settable(element, kAXFocusedAttribute)) children \(settable(element, kAXSelectedChildrenAttribute))")
            if settable(element, kAXSelectedAttribute), level < 2 { await report("\(role) AXSelected", AXUIElementSetAttributeValue(element, kAXSelectedAttribute as CFString, kCFBooleanTrue)) }
            if settable(element, kAXFocusedAttribute), level < 2 { await report("\(role) AXFocused", AXUIElementSetAttributeValue(element, kAXFocusedAttribute as CFString, kCFBooleanTrue)) }
            if settable(element, kAXSelectedChildrenAttribute) {
                for (at, child) in ([found] + chain.prefix(level)).enumerated() { await report("\(role) children = level \(at)", AXUIElementSetAttributeValue(element, kAXSelectedChildrenAttribute as CFString, [child] as CFArray)) }
            }
        }
    }

    /// What the quick read finds, before anything decides whether it is enough.
    private static func raw() async {
        let hint = EnvironmentProbe.frontmostTarget(), start = ContinuousClock.now
        let view = await VerifiedAXSession.open(hint, runID: UUID(), budget: .seconds(3)), took = Int(start.duration(to: .now) / .milliseconds(1))
        guard case .controls(let controls, _, let window, _) = view else { return print("EYES RAW \(took) ms \(view)".prefix(300)) }
        print("EYES RAW \(took) ms, \(controls.count) found, blind \(QuickPick.isBlind(controls, in: window)), remembered blind \(WindowEyes.isBlind(hint.bundleID))")
        for control in controls.prefix(60) { print("EYES   \(control.role) “\(control.label.prefix(80))” \(control.value ?? "") \(control.enabled) \(control.frame)") }
    }

    /// Everything between the window and the elements with this name, and what they can do.
    private static func tree(around name: String) -> String {
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier, let window = AXQuery.frontWindow(AXUIElementCreateApplication(pid)) else { return "no window" }
        var lines: [String] = [], visited = 0
        func names(_ element: AXUIElement) -> [String] { [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].compactMap { AXQuery.string(element, $0) } }
        func owner(_ element: AXUIElement) -> pid_t {
            var pid: pid_t = 0
            AXUIElementGetPid(element, &pid)
            return pid
        }
        func walk(_ element: AXUIElement, _ path: [String]) {
            visited += 1
            guard visited < 1500, path.count < 25, lines.count < 12 else { return }
            let role = AXQuery.string(element, kAXRoleAttribute) ?? "?", subrole = AXQuery.string(element, kAXSubroleAttribute) ?? ""
            let children = AXQuery.elements(element, kAXChildrenAttribute), visible = AXQuery.elements(element, kAXVisibleChildrenAttribute)
            let path = path + ["\(role)\(subrole.isEmpty ? "" : "/" + subrole)[\(children.count)/\(visible.count)]"]
            if names(element).contains(name) {
                var actions: CFArray?
                AXUIElementCopyActionNames(element, &actions)
                lines.append("EYES   \(path.joined(separator: " > ")) \(names(element)) \(AXQuery.frame(of: element) ?? .zero) \(actions as? [String] ?? []) enabled \(AXQuery.bool(element, kAXEnabledAttribute)) pid \(owner(element)) of \(pid)")
            }
            for child in children { walk(child, path) }
        }
        walk(window, [])
        return lines.joined(separator: "\n")
    }

    /// What macOS says has the focus, for windows Perry can't read.
    private static func focus() -> String {
        guard let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier else { return "no app" }
        let app = AXUIElementCreateApplication(pid), hint = EnvironmentProbe.frontmostTarget()
        func told(_ element: AXUIElement?) -> String {
            guard let element else { return "none" }
            let role = AXQuery.string(element, kAXRoleAttribute) ?? "?", title = AXQuery.string(element, kAXTitleAttribute) ?? ""
            var owner: pid_t = 0
            AXUIElementGetPid(element, &owner)
            return "\(role) “\(title)” of \(owner) window \(AXQuery.windowID(element).map(String.init) ?? "-")"
        }
        let windows = AXQuery.elements(app, kAXWindowsAttribute).map(told).joined(separator: "; ")
        let focused = AXQuery.element(app, kAXFocusedUIElementAttribute)
        return "hint \(hint.windowID ?? 0) “\(hint.windowTitle ?? "")” | focused window \(told(AXQuery.element(app, kAXFocusedWindowAttribute))) | main \(told(AXQuery.element(app, kAXMainWindowAttribute))) | element \(told(focused)) in \(told(focused.flatMap { AXQuery.element($0, kAXParentAttribute) })) | windows \(windows)"
    }
}

/// What macOS says about each picture of the front window as it draws it.
private final class FrameProbe: NSObject, SCStreamOutput, @unchecked Sendable {
    func run() async throws {
        let id = CGWindowID(await EnvironmentProbe.frontmostTarget().windowID ?? 0)
        guard let window = try await SCShareableContent.current.windows.first(where: { $0.windowID == id }) else { return }
        let configuration = SCStreamConfiguration()
        (configuration.width, configuration.height) = (Int(window.frame.width), Int(window.frame.height))
        configuration.ignoreShadowsSingleWindow = true
        let stream = SCStream(filter: SCContentFilter(desktopIndependentWindow: window), configuration: configuration, delegate: nil)
        try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: DispatchQueue(label: "probe"))
        try await stream.startCapture()
        try await Task.sleep(for: .milliseconds(700))
        try await stream.stopCapture()
        print("EYES FRAMES window \(window.frame)")
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard let info = (CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first, info[.contentRect] != nil else { return }
        func rect(_ key: SCStreamFrameInfo) -> String { (info[key] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) }.map { "\($0)" } ?? "none" }
        print("EYES FRAME content \(rect(.contentRect)) scale \(info[.contentScale] ?? "?") factor \(info[.scaleFactor] ?? "?") screen \(rect(.screenRect)) bounding \(rect(.boundingRect))")
    }
}
