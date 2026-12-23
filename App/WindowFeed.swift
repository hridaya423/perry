import AppKit
import CoreMedia
import ScreenCaptureKit

/// The front window as macOS draws it. A screenshot takes about 40 ms, and the newest frame of a running capture is already here.
/// One runs at a time, and it stops by itself soon after Perry last looked.
final class WindowFeed: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    private struct Frame {
        let pixels: CVPixelBuffer
        let arrived: ContinuousClock.Instant
    }

    private struct State {
        var frame: Frame?
        var image: CGImage?
        var small: WindowEyes.Pixels?
        var usedAt = ContinuousClock.now
        var stream: SCStream?
        var isOver = false
        var shape: Shape
        var filter: SCContentFilter
    }

    struct Shape: Equatable {
        let size: CGSize
        let width: Int, height: Int
        /// Where on its display the window is, when what hangs from it is captured too.
        let source: CGRect?
        let origin: CGPoint
        /// The apps left out of it. One that has started since would be in the picture.
        var others: Set<pid_t> = []

        var configuration: SCStreamConfiguration {
            let configuration = SCStreamConfiguration()
            (configuration.width, configuration.height) = (width, height)
            configuration.pixelFormat = kCVPixelFormatType_32BGRA
            configuration.queueDepth = 4
            configuration.showsCursor = false
            configuration.ignoreShadowsSingleWindow = true
            configuration.ignoreShadowsDisplay = true
            if let source { configuration.sourceRect = source }
            configuration.minimumFrameInterval = CMTime(value: 1, timescale: 60)
            return configuration
        }
    }

    private static let current = NSLock()
    nonisolated(unsafe) private static var running: WindowFeed?
    nonisolated(unsafe) private static var followed: Int64?
    static let idleLimit: Duration = .seconds(5)

    private let windowID: Int64, processID: pid_t
    private let lock = NSLock()
    private var state: State

    private init(_ target: ScreenWindowTarget, _ shape: Shape, _ filter: SCContentFilter) {
        (windowID, processID, state) = (target.windowID, target.processID, State(shape: shape, filter: filter))
    }

    /// The feed of this window at its present size, once it has shown something.
    static func live(for target: ScreenWindowTarget) -> WindowFeed? {
        guard let feed = current.withLock({ running }), feed.shows(target), feed.lock.withLock({ !feed.state.isOver && feed.state.frame != nil }) else { return nil }
        return feed
    }

    var hasPieces: Bool { lock.withLock { state.shape.source != nil } }

    static func lastDrawn(_ pid: pid_t) -> ContinuousClock.Instant? {
        guard let feed = current.withLock({ running }), feed.processID == pid else { return nil }
        return feed.lock.withLock {
            feed.state.usedAt = .now
            return feed.state.frame?.arrived
        }
    }

    /// Starts on a window as soon as it is in front, so that its frames are here by the time somebody wants one.
    static func follow(_ front: ScreenTargetHint) {
        guard let id = front.windowID, current.withLock({
            guard running?.windowID != id, followed != id else { return false }
            followed = id
            return true
        }) else { return }
        Task.detached(priority: .userInitiated) {
            // An app opening a window is busy, and so is macOS, which has to stop for a moment to start a capture.
            try? await Task.sleep(for: .milliseconds(120))
            if let window = VerifiedAXSession.frontTarget(front) { _ = try? await WindowCamera.open(window) }
            current.withLock { if followed == id { followed = nil } }
        }
    }

    /// Returns at once. Nobody has to wait for a feed, because a screenshot does until it runs.
    static func begin(_ target: ScreenWindowTarget, filter: SCContentFilter, shape: Shape) {
        let feed = WindowFeed(target, shape, filter)
        let old: WindowFeed? = current.withLock {
            if let running, running.windowID == target.windowID, !running.lock.withLock({ running.state.isOver }) { return running }
            defer { running = feed }
            return running
        }
        if let old, old.windowID == target.windowID, current.withLock({ running === old }) { return old.take(shape, filter) }
        old?.end()
        PerfMark.mark("feed.begin")
        Task.detached(priority: .userInitiated) { await feed.run() }
    }

    private func shows(_ target: ScreenWindowTarget) -> Bool {
        let shape = lock.withLock { state.shape }, tolerance = WindowCamera.sizeTolerance
        return windowID == target.windowID && abs(shape.size.width - target.width) <= tolerance && abs(shape.size.height - target.height) <= tolerance
            && (shape.source == nil || (abs(shape.origin.x - target.x) <= tolerance && abs(shape.origin.y - target.y) <= tolerance && !hasStranger(over: target, besides: shape.others)))
    }

    private func hasStranger(over target: ScreenWindowTarget, besides others: Set<pid_t>) -> Bool {
        let frame = CGRect(x: target.x, y: target.y, width: target.width, height: target.height)
        return CGWindowID(exactly: target.windowID).flatMap { WindowList.copy([.optionOnScreenAboveWindow, .excludeDesktopElements], $0) }?.contains { row in
            guard let owner = row[kCGWindowOwnerPID as String] as? pid_t, owner != target.processID, !others.contains(owner),
                  let bounds = (row[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) }) else { return false }
            return bounds.intersects(frame) && NSRunningApplication(processIdentifier: owner) != nil
        } ?? false
    }

    /// A window that is opening changes size on the way, and a second capture would take as long to start as the first.
    private func take(_ shape: Shape, _ filter: SCContentFilter) {
        let stream: SCStream? = lock.withLock {
            guard !state.isOver, state.shape != shape else { return nil }
            (state.shape, state.filter, state.frame, state.image, state.small) = (shape, filter, nil, nil, nil)
            return state.stream
        }
        guard let stream else { return }
        PerfMark.mark(shape.source == nil ? "feed.resized" : "feed.pieces")
        Task.detached(priority: .userInitiated) { await Self.update(stream, shape, filter) }
    }

    private static func update(_ stream: SCStream, _ shape: Shape, _ filter: SCContentFilter) async {
        try? await stream.updateContentFilter(filter)
        try? await stream.updateConfiguration(shape.configuration)
    }

    private func run() async {
        let (shape, filter) = lock.withLock { (state.shape, state.filter) }
        let stream = SCStream(filter: filter, configuration: shape.configuration, delegate: self)
        do {
            try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: DispatchQueue(label: "perry.window.feed", qos: .userInteractive))
            try await stream.startCapture()
        } catch {
            end()
            return
        }
        let (isOver, now) = lock.withLock {
            state.stream = stream
            return (state.isOver, state)
        }
        if isOver { try? await stream.stopCapture() } else if now.shape != shape { await Self.update(stream, now.shape, now.filter) }
        while lock.withLock({ !state.isOver && state.usedAt.duration(to: .now) < Self.idleLimit }) { try? await Task.sleep(for: .seconds(1)) }
        end()
    }

    private func end() {
        let stream = lock.withLock { () -> SCStream? in
            defer { state = State(isOver: true, shape: state.shape, filter: state.filter) }
            return state.stream
        }
        Self.current.withLock { if Self.running === self { Self.running = nil } }
        guard let stream else { return }
        Task.detached { try? await stream.stopCapture() }
    }

    var lastDrawn: ContinuousClock.Instant? { lock.withLock { state.frame?.arrived } }

    /// The window as it was last drawn, and when that was.
    var newest: (image: CGImage, drawn: ContinuousClock.Instant)? {
        lock.withLock {
            guard let frame = state.frame else { return nil }
            state.usedAt = .now
            if state.image == nil { state.image = Self.copy(frame.pixels) }
            return state.image.map { ($0, frame.arrived) }
        }
    }

    /// The same, small and grey, for telling whether anything changed.
    var newestPixels: WindowEyes.Pixels? {
        let (frame, small) = lock.withLock {
            state.usedAt = .now
            return (state.frame, state.small)
        }
        guard small == nil, let frame, let made = WindowEyes.Pixels(frame.pixels) else { return small }
        lock.withLock { if state.frame?.arrived == frame.arrived { state.small = made } }
        return made
    }

    /// The buffer goes back to macOS, which has only a few.
    private static func copy(_ buffer: CVPixelBuffer) -> CGImage? {
        guard CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let row = CVPixelBufferGetBytesPerRow(buffer), width = CVPixelBufferGetWidth(buffer), height = CVPixelBufferGetHeight(buffer)
        let space = CVBufferCopyAttachments(buffer, .shouldPropagate).flatMap { CVImageBufferCreateColorSpaceFromAttachments($0)?.takeRetainedValue() } ?? CGColorSpace(name: CGColorSpace.sRGB)
        guard let space, let provider = CGDataProvider(data: Data(bytes: base, count: row * height) as CFData) else { return nil }
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: row, space: space,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) { end() }

    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, let attachments = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let status = (attachments.first?[.status] as? Int).flatMap(SCFrameStatus.init) else { return }
        switch status {
        case .complete:
            guard let pixels = CMSampleBufferGetImageBuffer(buffer) else { return }
            // Frames cut from a whole display keep coming while anything on it moves, whether or not this window does.
            if let last = lock.withLock({ state.frame?.pixels }), Self.isSame(last, pixels) { return }
            let isFirst = lock.withLock {
                guard !state.isOver, CVPixelBufferGetWidth(pixels) == state.shape.width, CVPixelBufferGetHeight(pixels) == state.shape.height else { return false }
                defer { (state.frame, state.image, state.small) = (Frame(pixels: pixels, arrived: .now), nil, nil) }
                return state.frame == nil
            }
            if isFirst { PerfMark.mark("feed.live") }
        case .blank, .suspended: lock.withLock { (state.frame, state.image, state.small) = (nil, nil, nil) }
        case .stopped: end()
        default: break
        }
    }

    private static func isSame(_ last: CVPixelBuffer, _ next: CVPixelBuffer) -> Bool {
        let width = CVPixelBufferGetWidth(next), height = CVPixelBufferGetHeight(next)
        guard CVPixelBufferGetWidth(last) == width, CVPixelBufferGetHeight(last) == height,
              CVPixelBufferLockBaseAddress(last, .readOnly) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(last, .readOnly) }
        guard CVPixelBufferLockBaseAddress(next, .readOnly) == kCVReturnSuccess else { return false }
        defer { CVPixelBufferUnlockBaseAddress(next, .readOnly) }
        guard let old = CVPixelBufferGetBaseAddress(last), let new = CVPixelBufferGetBaseAddress(next) else { return false }
        let oldRow = CVPixelBufferGetBytesPerRow(last), newRow = CVPixelBufferGetBytesPerRow(next)
        return (0..<height).allSatisfy { memcmp(old + $0 * oldRow, new + $0 * newRow, width * 4) == 0 }
    }
}
