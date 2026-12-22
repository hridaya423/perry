import CoreGraphics
import PerryCore
import PerryGuide
import ScreenCaptureKit

/// Photographs one window, never the desktop behind it. Asks for no permission it does not already hold.
struct WindowCamera: @unchecked Sendable {
    static let sizeTolerance = 1.5

    let target: ScreenWindowTarget
    private let filter: SCContentFilter
    private let configuration: SCStreamConfiguration

    /// The window's metadata is checked again here because the target came from an earlier listing.
    static func open(_ target: ScreenWindowTarget, titleMustMatch: Bool = true) async throws -> WindowCamera? {
        guard !Task.isCancelled, CGWindowID(exactly: target.windowID) != nil,
              CGPreflightScreenCaptureAccess(), target.isOnScreen, target.isOnCurrentSpace,
              isShareable(target),
              let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true),
              let window = content.windows.first(where: { $0.windowID == CGWindowID(truncatingIfNeeded: target.windowID) }),
              window.isOnScreen,
              let app = window.owningApplication, app.processID == target.processID,
              app.bundleIdentifier.caseInsensitiveCompare(target.bundleID) == .orderedSame,
              abs(window.frame.minX - target.x) <= sizeTolerance,
              abs(window.frame.minY - target.y) <= sizeTolerance,
              abs(window.frame.width - target.width) <= sizeTolerance,
              abs(window.frame.height - target.height) <= sizeTolerance else { return nil }
        if let title = window.title,
           TrustGuard().isWindowBlocked(WindowContext(appBundleID: target.bundleID, title: title)) {
            throw ScreenDriverError.protectedTarget
        }
        try Task.checkCancellation()
        guard !titleMustMatch || window.title == target.title else { return nil }
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let scale = Double(filter.pointPixelScale)
        let configuration = SCStreamConfiguration()
        configuration.width = Int((window.frame.width * scale).rounded())
        configuration.height = Int((window.frame.height * scale).rounded())
        configuration.showsCursor = false
        configuration.ignoreShadowsSingleWindow = true
        guard configuration.width > 0, configuration.height > 0 else { return nil }
        return WindowCamera(target: target, filter: filter, configuration: configuration)
    }

    /// Full size unless a smaller width is given, which the window server scales far faster than a copy could be.
    func shot(width: Int? = nil) async -> CGImage? {
        let settings: SCStreamConfiguration
        if let width, width < configuration.width {
            settings = SCStreamConfiguration()
            settings.width = width
            settings.height = max(1, configuration.height * width / configuration.width)
            settings.showsCursor = false
            settings.ignoreShadowsSingleWindow = true
        } else {
            settings = configuration
        }
        guard let image = try? await SCScreenshotManager.captureImage(contentFilter: filter, configuration: settings),
              !Task.isCancelled, image.width == settings.width, image.height == settings.height,
              Self.isShareable(target) else { return nil }
        return image
    }

    /// Windows that opt out of sharing are never read natively.
    private static func isShareable(_ target: ScreenWindowTarget) -> Bool {
        guard let id = CGWindowID(exactly: target.windowID),
              let rows = CGWindowListCopyWindowInfo(.optionIncludingWindow, id) as? [[String: Any]],
              let row = rows.first(where: { $0[kCGWindowNumber as String] as? Int64 == target.windowID }),
              row[kCGWindowOwnerPID as String] as? Int32 == target.processID,
              row[kCGWindowIsOnscreen as String] as? Bool == true,
              let bounds = row[kCGWindowBounds as String] as? NSDictionary,
              let frame = CGRect(dictionaryRepresentation: bounds),
              abs(frame.minX - target.x) <= sizeTolerance, abs(frame.minY - target.y) <= sizeTolerance,
              abs(frame.width - target.width) <= sizeTolerance, abs(frame.height - target.height) <= sizeTolerance,
              let sharing = row[kCGWindowSharingState as String] as? Int else { return false }
        return sharing != Int(CGWindowSharingType.none.rawValue)
    }
}
