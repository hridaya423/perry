import AppKit
import Foundation
import PerryCore
import PerryGuide
import PerryRuntimes
import os

@MainActor
final class EnvironmentProbe {
    private let workers: ScreenWorkerService
    private let memoryStore: MemoryStore
    private let oauthCoordinator: OAuthCoordinator
    private let remoteIntegrationPermissions: RemoteIntegrationPermissionStore
    private let spatialSelection: () -> SpatialSelection?
    private let storageDirectory: () -> URL?
    private var invocationTarget: ScreenTargetHint?

    typealias PermissionSnapshotLoader = @MainActor () async -> PerryPermissionSnapshot
    typealias ScreenContextLoader = @MainActor (ScreenWorkerHandle, ScreenTargetHint?) async -> (context: ScreenContext, target: ScreenWindowTarget?)
    private let permissionSnapshotLoader: PermissionSnapshotLoader?
    private let screenContextLoader: ScreenContextLoader?

    init(
        workers: ScreenWorkerService,
        memoryStore: MemoryStore,
        oauthCoordinator: OAuthCoordinator,
        remoteIntegrationPermissions: RemoteIntegrationPermissionStore,
        spatialSelection: @escaping () -> SpatialSelection?,
        storageDirectory: @escaping () -> URL?,
        permissionSnapshotLoader: PermissionSnapshotLoader? = nil,
        screenContextLoader: ScreenContextLoader? = nil
    ) {
        self.workers = workers
        self.memoryStore = memoryStore
        self.oauthCoordinator = oauthCoordinator
        self.remoteIntegrationPermissions = remoteIntegrationPermissions
        self.spatialSelection = spatialSelection
        self.storageDirectory = storageDirectory
        self.permissionSnapshotLoader = permissionSnapshotLoader
        self.screenContextLoader = screenContextLoader
    }

    func permissionSnapshot() async -> PerryPermissionSnapshot {
        if let permissionSnapshotLoader {
            return await permissionSnapshotLoader()
        }
        return await PerryPermissionSnapshot.probe()
    }

    static func captureIsUsable(_ context: ScreenContext) -> Bool {
        guard let reference = context.screenshotReferenceID else { return false }
        return reference.hasPrefix("screen:") && !reference.hasPrefix("screen:failed:")
    }

    func resolveTaskWindow(
        worker: ScreenWorkerHandle,
        targetHint: ScreenTargetHint? = nil
    ) async -> (context: ScreenContext, target: ScreenWindowTarget?) {
        let resolvedHint = targetHint ?? currentTargetHint()
        if let screenContextLoader {
            return await screenContextLoader(worker, resolvedHint)
        }
        guard let target = try? await worker.find(resolvedHint) else {
            return (ScreenContext(frontAppBundleID: resolvedHint.bundleID, frontWindowTitle: resolvedHint.windowTitle), nil)
        }
        return (
            ScreenContext(
                frontAppBundleID: target.bundleID,
                frontWindowTitle: target.title,
                screenshotReferenceID: "screen:\(UUID().uuidString):window"
            ),
            target
        )
    }

    private func processID(for bundleID: String?) -> Int32? {
        guard let bundleID else { return NSWorkspace.shared.frontmostApplication?.processIdentifier }
        let applications = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID)
        return (applications.first(where: { $0.isActive }) ?? applications.first)?.processIdentifier
    }

    /// Runs as a key goes down, so it can't wait for an app that is slow to say which of its windows has the focus.
    func pinInvocationTarget(_ target: ScreenTargetHint? = nil) {
        let top = target ?? Self.topTarget()
        invocationTarget = top
        Task {
            let focused = await Self.inFront()
            if invocationTarget == top, focused.processID == top.processID { invocationTarget = focused }
        }
    }

    func clearInvocationTarget() {
        invocationTarget = nil
    }

    func pinInvocationTargetIfNeeded() {
        if invocationTarget == nil { pinInvocationTarget() }
    }

    func currentTargetHint() -> ScreenTargetHint {
        if let window = spatialSelection()?.window {
            return ScreenTargetHint(
                bundleID: window.appBundleID,
                processID: processID(for: window.appBundleID),
                windowTitle: window.title
            )
        }
        let target = invocationTarget ?? Self.topTarget()
        guard target.processID == ProcessInfo.processInfo.processIdentifier else { return target }
        return Self.availableTargets().first ?? target
    }

    func presentationTarget() -> ScreenTargetHint? {
        let foreground = Self.topTarget()
        let target = foreground.processID == ProcessInfo.processInfo.processIdentifier ? currentTargetHint() : foreground
        guard target.processID != ProcessInfo.processInfo.processIdentifier else { return nil }
        return target
    }

    nonisolated static func availableTargets() -> [ScreenTargetHint] {
        let windows = WindowList.copy([.optionOnScreenOnly]) ?? []
        let targets: [ScreenTargetHint] = windows.compactMap { window in
            guard (window[kCGWindowLayer as String] as? Int) == 0,
                  let pid = window[kCGWindowOwnerPID as String] as? Int32,
                  pid != ProcessInfo.processInfo.processIdentifier,
                  let app = NSRunningApplication(processIdentifier: pid),
                  app.activationPolicy == .regular,
                  let bundleID = app.bundleIdentifier,
                  let id = window[kCGWindowNumber as String] as? NSNumber,
                  let title = window[kCGWindowName as String] as? String,
                  !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, !isAdornment(window) else { return nil }
            return ScreenTargetHint(bundleID: bundleID, processID: pid, windowID: id.int64Value,
                windowTitle: title)
        }
        let represented = Set(targets.compactMap(\.processID))
        let applications = NSWorkspace.shared.runningApplications.compactMap { app -> ScreenTargetHint? in
            guard app.activationPolicy == .regular,
                  app.processIdentifier != ProcessInfo.processInfo.processIdentifier,
                  !represented.contains(app.processIdentifier),
                  let bundleID = app.bundleIdentifier else { return nil }
            return ScreenTargetHint(bundleID: bundleID, processID: app.processIdentifier)
        }
        return targets + applications
    }

    /// What floats over an app's window on the normal layer and is no window to work in: a 66 by 20 pill while the window is recorded
    /// or shared, and everything `FloatingPiece` knows.
    nonisolated static func isAdornment(_ window: [String: Any], isPiece: (pid_t, Int64) -> Bool = FloatingPiece.isWindow) -> Bool {
        guard let dict = window[kCGWindowBounds as String] as? NSDictionary,
              let bounds = CGRect(dictionaryRepresentation: dict as CFDictionary) else { return false }
        if bounds.width <= 100 && bounds.height <= 24 { return true }
        guard FloatingPiece.isUntitled(window),
              let pid = window[kCGWindowOwnerPID as String] as? pid_t, let id = window[kCGWindowNumber as String] as? Int64 else { return false }
        return isPiece(pid, id)
    }

    /// Where windows that can be worked in are drawn: ordinary ones, and above them palettes, welcome windows and questions that block the app.
    nonisolated static let layers = 0...Int(CGWindowLevelForKey(.modalPanelWindow))

    /// `frontmostTarget` away from the main thread, for callers on it: a busy app takes a while to answer.
    nonisolated static func inFront() async -> ScreenTargetHint { frontmostTarget() }

    /// The app in front and its top window, from the window list alone, without asking the app anything.
    nonisolated static func topTarget() -> ScreenTargetHint { target(asksApp: false) }

    /// Blocks for as long as the app takes to answer.
    nonisolated static func frontmostTarget() -> ScreenTargetHint { target(asksApp: true) }

    private nonisolated static func target(asksApp: Bool) -> ScreenTargetHint {
        let application = NSWorkspace.shared.frontmostApplication
        let windows = WindowList.copy([.optionOnScreenOnly])
        let own = windows?.filter {
            ($0[kCGWindowOwnerPID as String] as? Int32) == application?.processIdentifier && layers.contains($0[kCGWindowLayer as String] as? Int ?? -1)
                && !isAdornment($0, isPiece: asksApp ? FloatingPiece.isWindow : { _, _ in false })
        } ?? []
        // Menu commands and keys go to the focused window, which is not always the one on top.
        var window = own.first { ($0[kCGWindowLayer as String] as? Int) == 0 } ?? own.first
        if asksApp, own.count > 1, let pid = application?.processIdentifier, let focused = focusedWindow(pid).flatMap(AXQuery.windowID) {
            window = own.first { ($0[kCGWindowNumber as String] as? NSNumber)?.int64Value == focused } ?? window
        }
        return ScreenTargetHint(
            bundleID: application?.bundleIdentifier,
            processID: application?.processIdentifier,
            windowID: (window?[kCGWindowNumber as String] as? NSNumber)?.int64Value,
            windowTitle: window?[kCGWindowName as String] as? String
        )
    }

    /// Puts the window that takes keys and commands on top, so that what Perry reads and what it changes are the same window.
    nonisolated static func raiseFocusedWindow(_ target: ScreenTargetHint) {
        guard let pid = target.processID, let id = target.windowID, let windows = WindowList.copy([.optionOnScreenOnly]) else { return }
        let top = windows.first { ($0[kCGWindowOwnerPID as String] as? Int32) == pid && layers.contains($0[kCGWindowLayer as String] as? Int ?? -1) && !isAdornment($0) }
        guard (top?[kCGWindowNumber as String] as? NSNumber)?.int64Value != id, let window = focusedWindow(pid), AXQuery.windowID(window) == id else { return }
        AXUIElementPerformAction(window, kAXRaiseAction as CFString)
    }

    private nonisolated static func focusedWindow(_ pid: pid_t) -> AXUIElement? {
        guard pid != ProcessInfo.processInfo.processIdentifier else { return nil }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.05)
        return AXQuery.frontWindow(app)
    }

    func targetWindow(for context: ScreenContext) -> WindowContext? {
        if let bundleID = context.frontAppBundleID {
            return WindowContext(
                appBundleID: bundleID,
                title: context.frontWindowTitle ?? "Frontmost window"
            )
        }
        return spatialSelection()?.window
    }
}

/// Something that floats above a window and is a part of it: a popover, a spelling suggestion, or the button macOS 27 shows beside the text cursor.
/// macOS lists each as a window without a title, which looks like a dialog of the app being typed into.
enum FloatingPiece {
    private static let answers = OSAllocatedUnfairLock<[Int64: (isPiece: Bool, at: ContinuousClock.Instant)]>(initialState: [:])
    /// An app can take a moment to say what a window that has just opened is.
    private static let life: Duration = .milliseconds(500)

    /// "Window" is what AppKit calls one that its app gave no title.
    static func isUntitled(_ window: [String: Any]) -> Bool { ["", "Window"].contains(window[kCGWindowName as String] as? String ?? "") }

    /// The lists that hang over this window, such as the day and time Reminders offers for the words being typed. Each is a window of its own.
    static func lists(over target: ScreenWindowTarget) -> [(element: AXUIElement, id: CGWindowID, frame: CGRect)] {
        let hanging = Array(over(target))
        guard !hanging.isEmpty else { return [] }
        let app = AXUIElementCreateApplication(target.processID)
        AXUIElementSetMessagingTimeout(app, 0.05)
        let windows = AXQuery.elements(app, kAXWindowsAttribute)
        return hanging.compactMap { piece in windows.first { AXQuery.windowID($0) == Int64(piece.id) && isList($0) }.map { ($0, piece.id, piece.frame) } }
    }

    private static func isList(_ window: AXUIElement) -> Bool {
        let content = AXQuery.elements(window, kAXChildrenAttribute)
        guard content.count == 1 else { return false }
        return (content + AXQuery.elements(content[0], kAXChildrenAttribute)).contains { [kAXTableRole, kAXListRole, kAXOutlineRole].contains(AXQuery.string($0, kAXRoleAttribute)) }
    }

    /// What floats over this window, from the top down, and a picture of the window alone would leave out. A button beside the text cursor doesn't count.
    /// `withPanels` counts the app's floating panels too, which have a title and are windows of their own.
    private static func over(_ target: ScreenWindowTarget, withPanels: Bool = false) -> some Sequence<(id: CGWindowID, frame: CGRect)> {
        let frame = CGRect(x: target.x, y: target.y, width: target.width, height: target.height)
        return (CGWindowID(exactly: target.windowID).flatMap { WindowList.copy([.optionOnScreenAboveWindow, .excludeDesktopElements], $0) } ?? []).lazy.compactMap { window in
            guard window[kCGWindowOwnerPID as String] as? pid_t == target.processID, let layer = window[kCGWindowLayer as String] as? Int, layer < CGWindowLevelForKey(.popUpMenuWindow),
                  let id = window[kCGWindowNumber as String] as? Int64, (window[kCGWindowAlpha as String] as? Double ?? 1) > 0,
                  case let isPanel = withPanels && layer > 0 && EnvironmentProbe.layers.contains(layer), isPanel || isUntitled(window),
                  let bounds = (window[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) }),
                  bounds.width * bounds.height > 2_500, isPanel || bounds.intersects(frame), isPanel || isWindow(pid: target.processID, id: id) else { return nil }
            return (CGWindowID(id), bounds)
        }
    }

    static func hangs(over target: ScreenWindowTarget) -> Bool { over(target).contains { _ in true } }

    /// The window together with what of it sticks out past its edges. Nil when nothing does.
    static func reach(of target: ScreenWindowTarget) -> CGRect? {
        let whole = over(target, withPanels: true).reduce(target.frame) { $0.union($1.frame) }
        return target.frame.insetBy(dx: -12, dy: -12).contains(whole) ? nil : whole
    }

    /// A click on a popover that is addressed to the window under it only closes the popover.
    static func at(_ point: CGPoint, over target: ScreenWindowTarget) -> (id: CGWindowID, frame: CGRect)? { over(target, withPanels: true).first { $0.frame.contains(point) } }

    static func isWindow(pid: pid_t, id: Int64) -> Bool {
        guard pid != ProcessInfo.processInfo.processIdentifier else { return false }
        if let answer = answers.withLock({ $0[id] }), answer.at.duration(to: .now) < life { return answer.isPiece }
        let isPiece = ask(pid, id)
        answers.withLock {
            if $0.count > 50 { $0 = [:] }
            $0[id] = (isPiece, .now)
        }
        return isPiece
    }

    private static func ask(_ pid: pid_t, _ id: Int64) -> Bool {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.05)
        // A sheet is listed nowhere either, but it has the focus.
        guard let front = AXQuery.frontWindow(app).flatMap(AXQuery.windowID), front != id else { return false }
        let windows = AXQuery.elements(app, kAXWindowsAttribute)
        // An app names its dialogs as windows, and not its popovers and suggestions.
        guard let window = windows.first(where: { AXQuery.windowID($0) == id }) else { return !windows.isEmpty }
        // So are the box a file's name is edited in, and the suggestions under a search box, which never take the focus from the window.
        if ![kAXWindowRole, kAXSheetRole].contains(AXQuery.string(window, kAXRoleAttribute)) || AXQuery.string(window, kAXSubroleAttribute) == kAXUnknownSubrole { return true }
        if isList(window) { return true }
        let content = AXQuery.elements(window, kAXChildrenAttribute)
        return content.count == 1 && AXQuery.elements(content[0], kAXChildrenAttribute).contains { AXQuery.string($0, kAXIdentifierAttribute) == "siri" }
    }
}
