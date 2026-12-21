import AppKit
import ApplicationServices
import Foundation

/// Reads a window's current owner, title and frame without the driver, or nil when it cannot.
enum CuaLiveWindowProbe {
    typealias Read = @Sendable (ScreenWindowTarget) async -> ScreenWindowTarget?

    static let messagingTimeout: Float = 0.05

    static let read: Read = { target in
        await Task.detached(priority: .userInitiated) { CuaLiveWindowProbe.current(target) }.value
    }

    static func current(_ target: ScreenWindowTarget) -> ScreenWindowTarget? {
        guard let running = NSRunningApplication(processIdentifier: target.processID),
              running.bundleIdentifier?.caseInsensitiveCompare(target.bundleID) == .orderedSame,
              !running.isTerminated, !running.isHidden,
              let rows = CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(truncatingIfNeeded: target.windowID))
                as? [[String: Any]],
              let row = rows.first(where: { ($0[kCGWindowNumber as String] as? Int64) == target.windowID }),
              row[kCGWindowOwnerPID as String] as? pid_t == target.processID,
              row[kCGWindowIsOnscreen as String] as? Bool == true,
              let bounds = row[kCGWindowBounds as String] as? NSDictionary,
              let frame = CGRect(dictionaryRepresentation: bounds), !frame.isEmpty else { return nil }
        let app = AXUIElementCreateApplication(target.processID)
        AXUIElementSetMessagingTimeout(app, messagingTimeout)
        guard let window = AXQuery.elements(app, kAXWindowsAttribute).first(where: { AXQuery.windowID($0) == target.windowID }),
              let title = AXQuery.string(window, kAXTitleAttribute) else { return nil }
        return ScreenWindowTarget(
            bundleID: target.bundleID, processID: target.processID, windowID: target.windowID,
            connectionGeneration: target.connectionGeneration, sessionID: target.sessionID, title: title,
            x: frame.minX, y: frame.minY, width: frame.width, height: frame.height,
            zIndex: target.zIndex, isOnScreen: true, isOnCurrentSpace: true
        )
    }

    static func agrees(_ fresh: ScreenWindowTarget, _ target: ScreenWindowTarget) -> Bool {
        fresh.bundleID.caseInsensitiveCompare(target.bundleID) == .orderedSame
            && fresh.processID == target.processID && fresh.windowID == target.windowID
            && fresh.title == target.title && fresh.isOnScreen && target.isOnScreen
            && abs(fresh.x - target.x) <= FocusedWindowFacts.frameTolerance
            && abs(fresh.y - target.y) <= FocusedWindowFacts.frameTolerance
            && abs(fresh.width - target.width) <= FocusedWindowFacts.frameTolerance
            && abs(fresh.height - target.height) <= FocusedWindowFacts.frameTolerance
    }
}
