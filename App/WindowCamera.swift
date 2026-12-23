import CoreGraphics
import PerryCore
import ScreenCaptureKit

/// Photographs one window and the popovers and suggestions that hang from it, never the desktop behind it nor another window.
/// Asks for no permission it does not already hold.
struct WindowCamera: @unchecked Sendable {
    static let sizeTolerance = 1.5

    let target: ScreenWindowTarget
    private let filter: SCContentFilter?
    private let configuration: SCStreamConfiguration
    /// Chosen once, because a screenshot and a frame of the feed can differ a little, which would look like a change.
    private let feed: WindowFeed?
    /// Whether what hangs from the window is in the picture. That picture comes a little later, so it is taken only when something does.
    let hasPieces: Bool

    /// The window's metadata is checked again here because the target came from an earlier listing.
    static func open(_ target: ScreenWindowTarget, titleMustMatch: Bool = true) async throws -> WindowCamera? {
        guard !Task.isCancelled, CGWindowID(exactly: target.windowID) != nil,
              CGPreflightScreenCaptureAccess(), target.isOnScreen, target.isOnCurrentSpace,
              isShareable(target) else { return nil }
        let hasPieces = !titleMustMatch && FloatingPiece.hangs(over: target)
        if !titleMustMatch, let feed = WindowFeed.live(for: target), feed.hasPieces || !hasPieces {
            guard !TrustGuard().isWindowBlocked(WindowContext(appBundleID: target.bundleID, title: target.title)) else { throw ScreenDriverError.protectedTarget }
            return WindowCamera(target: target, filter: nil, configuration: SCStreamConfiguration(), feed: feed, hasPieces: feed.hasPieces)
        }
        guard let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true),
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
        let display = !hasPieces ? nil : content.displays.first { $0.frame.contains(window.frame) }
        let filter = display.map { SCContentFilter(display: $0, including: [window]) } ?? SCContentFilter(desktopIndependentWindow: window)
        let scale = Double(filter.pointPixelScale)
        let shape = WindowFeed.Shape(
            size: window.frame.size, width: Int((window.frame.width * scale).rounded()), height: Int((window.frame.height * scale).rounded()),
            source: display.map { window.frame.offsetBy(dx: -$0.frame.minX, dy: -$0.frame.minY) }, origin: window.frame.origin)
        guard shape.width > 0, shape.height > 0 else { return nil }
        if !titleMustMatch { WindowFeed.begin(target, filter: filter, shape: shape) }
        return WindowCamera(target: target, filter: filter, configuration: shape.configuration, feed: nil, hasPieces: display != nil)
    }

    /// False once the window has moved or changed size, after which this camera sees nothing.
    var isCurrent: Bool { Self.isShareable(target) }

    private static func fed(_ target: ScreenWindowTarget) async throws -> WindowCamera? {
        for _ in 0..<20 where WindowFeed.live(for: target) == nil { try await Task.sleep(for: .milliseconds(8)) }
        guard let camera = try await open(target, titleMustMatch: false), camera.feed != nil else { return nil }
        return camera
    }

    /// Full size unless a smaller width is given, which the window server scales far faster than a copy could be.
    func shot(width: Int? = nil) async -> CGImage? {
        if let feed { return Self.isShareable(target) ? feed.newest?.image : nil }
        guard let filter else { return nil }
        let settings: SCStreamConfiguration
        if let width, width < configuration.width {
            settings = SCStreamConfiguration()
            (settings.width, settings.height) = (width, max(1, configuration.height * width / configuration.width))
            (settings.sourceRect, settings.showsCursor, settings.ignoreShadowsSingleWindow, settings.ignoreShadowsDisplay) = (configuration.sourceRect, false, true, true)
        } else {
            settings = configuration
        }
        guard let image = try? await SCScreenshotManager.captureImage(contentFilter: filter, configuration: settings),
              !Task.isCancelled, image.width == settings.width, image.height == settings.height,
              Self.isShareable(target) else { return nil }
        return image
    }

    func pixels() async -> WindowEyes.Pixels? {
        if let feed { return Self.isShareable(target) ? feed.newestPixels : nil }
        return await shot(width: WindowEyes.Pixels.columns).flatMap(WindowEyes.Pixels.init)
    }

    /// The window once it has stopped changing, or as it is when that takes too long.
    func stillShot(quiet: Duration = .milliseconds(50), within limit: Duration = .milliseconds(480)) async -> (image: CGImage, taken: ContinuousClock.Instant)? {
        let deadline = ContinuousClock.now + limit
        guard var image = await shot() else { return nil }
        // Two screenshots take as long as a feed does to start, and after that each look is free.
        if feed == nil, let live = try? await Self.fed(target) { return await live.stillShot(quiet: quiet, within: limit) ?? (image, .now) }
        guard let feed else {
            var last = WindowEyes.Pixels(image)
            while ContinuousClock.now < deadline {
                guard (try? await Task.sleep(for: .milliseconds(40))) != nil, let next = await shot() else { break }
                let now = WindowEyes.Pixels(next), isStill = isStill(from: last, to: now)
                (image, last) = (next, now)
                if isStill { break }
            }
            return (image, .now)
        }
        // macOS can go on sending frames in which nothing is new.
        var last = await pixels(), since = ContinuousClock.now
        while ContinuousClock.now < deadline, feed.lastDrawn.map({ $0.duration(to: .now) < quiet }) ?? true {
            guard (try? await Task.sleep(for: .milliseconds(6))) != nil else { break }
            guard since.duration(to: .now) >= .milliseconds(25) else { continue }
            guard let now = await pixels() else { break }
            if isStill(from: last, to: now) { break }
            (last, since) = (now, .now)
        }
        return (await shot() ?? image, .now)
    }

    /// The cursor in a document fades in and out for as long as it is there.
    private func isStill(from old: WindowEyes.Pixels?, to new: WindowEyes.Pixels?) -> Bool {
        guard let old, let new else { return false }
        return !WindowEyes.Watch.isChange(from: old, to: new, width: target.width, height: target.height)
    }

    /// Windows that opt out of sharing are never read natively.
    private static func isShareable(_ target: ScreenWindowTarget) -> Bool {
        guard let id = CGWindowID(exactly: target.windowID),
              let rows = WindowList.copy(.optionIncludingWindow, id),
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
