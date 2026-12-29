import AppKit
import os
import PerryCore
import ScreenCaptureKit

/// Photographs one window and whatever its app has put in front of it, never the desktop behind it nor another app.
/// Asks for no permission it does not already hold.
struct WindowCamera: @unchecked Sendable {
    static let sizeTolerance = 1.5

    private struct Opening: Sendable {
        let target: ScreenWindowTarget
        let task: Task<WindowCamera?, Error>
    }
    private static let pending = OSAllocatedUnfairLock<[Opening]>(initialState: [])

    let target: ScreenWindowTarget
    private let filter: SCContentFilter?
    private let configuration: SCStreamConfiguration
    /// Chosen once, because a screenshot and a frame of the feed can differ a little, which would look like a change.
    private let feed: WindowFeed?
    /// Whether what its app has put in front of the window is in the picture.
    let hasPieces: Bool

    /// The window's metadata is checked again here because the target came from an earlier listing. There is one live feed, for the window
    /// being worked in, so a window behind it is photographed without it.
    static func open(_ target: ScreenWindowTarget, joinsFeed: Bool = true, ifReady: Bool = false) async throws -> WindowCamera? {
        guard !Task.isCancelled, CGWindowID(exactly: target.windowID) != nil,
              CGPreflightScreenCaptureAccess(), target.isOnScreen,
              isShareable(target) else { return nil }
        if joinsFeed, let feed = WindowFeed.live(for: target), feed.hasPieces || !FloatingPiece.hangs(over: target) {
            guard !TrustGuard().isWindowBlocked(WindowContext(appBundleID: target.bundleID, title: target.title)) else { throw ScreenError.protectedTarget }
            return WindowCamera(target: target, filter: nil, configuration: SCStreamConfiguration(), feed: feed, hasPieces: feed.hasPieces)
        }
        guard !ifReady else { return nil }
        guard joinsFeed else { return try await start(target, joinsFeed: false) }
        let task = pending.withLock { openings in
            if let opening = openings.first(where: { $0.target == target }) { return opening.task }
            let task = Task { try await start(target, joinsFeed: true) }
            openings.append(Opening(target: target, task: task))
            return task
        }
        defer { pending.withLock { $0.removeAll { $0.task == task } } }
        let camera = try await task.value
        try Task.checkCancellation()
        return camera
    }

    private static func start(_ target: ScreenWindowTarget, joinsFeed: Bool) async throws -> WindowCamera? {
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
            throw ScreenError.protectedTarget
        }
        try Task.checkCancellation()
        let (filter, shape) = view(of: window, in: content, alone: !joinsFeed)
        guard shape.width > 0, shape.height > 0 else { return nil }
        if joinsFeed, VerifiedAXSession.isFrontWindow(pid: target.processID, windowID: target.windowID) {
            WindowFeed.begin(target, filter: filter, shape: shape)
            await WindowFeed.waitForFrame(of: target, within: .milliseconds(160))
            try Task.checkCancellation()
            if let feed = WindowFeed.live(for: target), feed.hasPieces || !FloatingPiece.hangs(over: target) {
                return WindowCamera(target: target, filter: nil, configuration: shape.configuration, feed: feed, hasPieces: feed.hasPieces)
            }
            PerfMark.mark("feed.still_fallback")
        }
        return WindowCamera(target: target, filter: filter, configuration: shape.configuration, feed: nil, hasPieces: shape.source != nil)
    }

    /// The display without any other app, cut to the window. A capture of the window itself misses its sheets and panels, and macOS marks a
    /// window being captured that way with a pill over its close button, which looks like something to click. `alone` for one that is behind others.
    static func view(of window: SCWindow, in content: SCShareableContent, alone: Bool = false) -> (filter: SCContentFilter, shape: WindowFeed.Shape) {
        let display = alone ? nil : content.displays.first { $0.frame.contains(window.frame) }, owner = window.owningApplication?.processID
        let others = content.applications.filter { $0.processID != owner }
        let filter = display.map { SCContentFilter(display: $0, excludingApplications: others, exceptingWindows: []) } ?? SCContentFilter(desktopIndependentWindow: window)
        let scale = Double(filter.pointPixelScale)
        return (filter, WindowFeed.Shape(
            size: window.frame.size, width: Int((window.frame.width * scale).rounded()), height: Int((window.frame.height * scale).rounded()),
            source: display.map { window.frame.offsetBy(dx: -$0.frame.minX, dy: -$0.frame.minY) }, origin: window.frame.origin,
            others: display == nil ? [] : Set(others.map(\.processID))))
    }

    /// The window with the panels and popovers that stick out past its edges, and where on screen that is. Nil when nothing does.
    static func wide(_ target: ScreenWindowTarget) async -> (image: CGImage, frame: CGRect)? {
        guard let reach = FloatingPiece.reach(of: target), CGPreflightScreenCaptureAccess(), isShareable(target),
              let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true),
              let window = content.windows.first(where: { $0.windowID == CGWindowID(truncatingIfNeeded: target.windowID) }),
              let display = content.displays.first(where: { $0.frame.contains(window.frame) }) else { return nil }
        let frame = reach.intersection(display.frame).integral, (filter, shape) = view(of: window, in: content), scale = Double(filter.pointPixelScale)
        guard shape.source != nil else { return nil }
        let settings = shape.configuration
        (settings.sourceRect, settings.width, settings.height) = (frame.offsetBy(dx: -display.frame.minX, dy: -display.frame.minY), Int(frame.width * scale), Int(frame.height * scale))
        return (try? await SCScreenshotManager.captureImage(contentFilter: filter, configuration: settings)).map { ($0, frame) }
    }

    /// False once the window has moved or changed size, after which this camera sees nothing.
    var isCurrent: Bool { Self.isShareable(target) }

    private static func fed(_ target: ScreenWindowTarget) async throws -> WindowCamera? {
        await WindowFeed.waitForFrame(of: target, within: .milliseconds(160))
        try Task.checkCancellation()
        return try await open(target, ifReady: true)
    }

    /// Full size unless a smaller width is given, which the window server scales far faster than a copy could be.
    func shot(width: Int? = nil) async -> CGImage? {
        if let feed { return live(feed) ? feed.image(for: target) : nil }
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

    var frameRevision: Int? { feed?.frameRevision }

    func waitForDraw(after mark: Int?, within limit: Duration) async throws {
        if let feed, let mark {
            await feed.waitForDraw(after: mark, within: limit)
            try Task.checkCancellation()
        } else {
            try await Task.sleep(for: min(limit, .milliseconds(8)), tolerance: .zero)
        }
    }

    private func live(_ feed: WindowFeed) -> Bool {
        !Task.isCancelled && Self.isShareable(target) && WindowFeed.live(for: target) === feed
            && (feed.hasPieces || !FloatingPiece.hangs(over: target))
    }

    func pixels() async -> WindowEyes.Pixels? {
        if let feed { return live(feed) ? feed.pixels(for: target) : nil }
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
            let mark = feed.frameRevision
            let elapsed = feed.lastDrawn?.duration(to: .now) ?? .zero
            await feed.waitForDraw(after: mark, within: min(deadline - .now, quiet - elapsed))
            guard !Task.isCancelled else { return nil }
            guard since.duration(to: .now) >= .milliseconds(25) else { continue }
            guard let now = await pixels() else { break }
            if isStill(from: last, to: now) { break }
            (last, since) = (now, .now)
        }
        guard let current = await shot() else { return nil }
        return (current, .now)
    }

    /// The cursor in a document fades in and out for as long as it is there.
    private func isStill(from old: WindowEyes.Pixels?, to new: WindowEyes.Pixels?) -> Bool {
        guard let old, let new else { return false }
        return !WindowEyes.Watch.isChange(from: old, to: new, width: target.width, height: target.height)
    }

    /// Windows that opt out of sharing are never read natively.
    static func isShareable(_ target: ScreenWindowTarget) -> Bool {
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
        let title = row[kCGWindowName as String] as? String ?? ""
        return sharing != Int(CGWindowSharingType.none.rawValue) && CGPreflightScreenCaptureAccess()
            && (target.title.isEmpty || title.isEmpty || target.title == title)
            && NSRunningApplication(processIdentifier: target.processID)?.bundleIdentifier == target.bundleID
            && !TrustGuard().isWindowBlocked(WindowContext(appBundleID: target.bundleID, title: title.isEmpty ? target.title : title))
    }
}
