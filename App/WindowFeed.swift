import AppKit
import AVFAudio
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
        var target: ScreenWindowTarget
        var windowID: Int64 { target.windowID }
        var processID: pid_t { target.processID }
        var validFrom: UInt64 = 0
        var requestedAt = ContinuousClock.now
        var delivery: (runID: UUID, sent: UInt64)?
        /// Counts what it was pointed at. Until macOS has followed, frames can still be of the last window.
        var aim = 0, isTurning = false, isBusy = false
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

    private let lock = NSLock()
    private let frames = SurfaceChanges()
    private var state: State
    private let listeners = NSHashTable<AXAppChangeMonitor>.weakObjects()

    /// Subscribe only to a stream already showing this exact window. A frame is a reason to reread, never proof.
    func observe(_ changes: AXAppChangeMonitor, for target: ScreenWindowTarget) {
        lock.withLock {
            guard !state.isOver, state.windowID == target.windowID, state.processID == target.processID else { return }
            state.usedAt = .now
            listeners.add(changes)
        }
    }

    private func notify(detach: Bool = false) {
        let waiting = lock.withLock {
            defer { if detach { listeners.removeAllObjects() } }
            return listeners.allObjects
        }
        frames.signal()
        WindowRevision.changed(pid: lock.withLock { state.processID })
        for listener in waiting { listener.noteSignal() }
    }

    private init(_ target: ScreenWindowTarget, _ shape: Shape, _ filter: SCContentFilter) {
        state = State(target: target, shape: shape, filter: filter)
    }

    /// The feed of this window at its present size, once it has shown something.
    static func live(for target: ScreenWindowTarget) -> WindowFeed? {
        guard let feed = current.withLock({ running }), feed.shows(target), feed.lock.withLock({ !feed.state.isOver && feed.state.frame != nil }) else { return nil }
        return feed
    }

    /// The first different window frame after dispatch is a latency witness, never a tool receipt.
    static func watchDelivery(in target: ScreenWindowTarget, runID: UUID) {
        guard PerfMark.isRecording else { return }
        guard let feed = current.withLock({ running }), feed.lock.withLock({
            guard feed.state.target == target, !feed.state.isOver, feed.state.frame != nil else { return false }
            feed.state.delivery = (runID, mach_absolute_time())
            return true
        }) else { PerfMark.write("plan.no_frame_source", runID: runID); return }
        PerfMark.write("plan.frame_armed", runID: runID)
    }

    static func waitForFrame(of target: ScreenWindowTarget, within limit: Duration) async {
        guard let feed = current.withLock({ running }) else { return }
        let mark = feed.frames.revision
        let remaining = feed.lock.withLock { () -> Duration in
            guard feed.state.target == target, !feed.state.isOver, feed.state.frame == nil else { return .zero }
            return limit - feed.state.requestedAt.duration(to: .now)
        }
        if remaining > .zero { await feed.frames.wait(after: mark, within: remaining) }
    }

    var frameRevision: Int { frames.revision }

    func waitForDraw(after mark: Int, within limit: Duration) async {
        await frames.wait(after: mark, within: limit)
    }

    var hasPieces: Bool { lock.withLock { state.shape.source != nil } }

    static func lastDrawn(_ pid: pid_t) -> ContinuousClock.Instant? {
        guard let feed = current.withLock({ running }) else { return nil }
        return feed.lock.withLock {
            guard feed.state.processID == pid else { return nil }
            feed.state.usedAt = .now
            return feed.state.frame?.arrived
        }
    }

    /// Starts on a window as soon as it is in front, so that its frames are here by the time somebody wants one.
    static func follow(_ front: ScreenTargetHint) {
        guard let id = front.windowID, current.withLock({
            guard running.map({ feed in feed.lock.withLock { feed.state.windowID } }) != id, followed != id else { return false }
            followed = id
            return true
        }) else { return }
        Task.detached(priority: .userInitiated) {
            await WindowFlight.landed()
            if let window = VerifiedAXSession.frontTarget(front) { _ = try? await WindowCamera.open(window) }
            current.withLock { if followed == id { followed = nil } }
        }
    }

    /// Start or retarget the one foreground stream without holding the caller.
    static func begin(_ target: ScreenWindowTarget, filter: SCContentFilter, shape: Shape) {
        let feed = WindowFeed(target, shape, filter)
        let isNew = current.withLock {
            // A capture takes half a second to start, and a third of that to turn to another window.
            if let running, running.turn(to: target, shape, filter) { return false }
            running = feed
            return true
        }
        guard isNew else { return }
        PerfMark.mark("feed.begin")
        Task.detached(priority: .userInitiated) { await feed.run() }
    }

    private func shows(_ target: ScreenWindowTarget) -> Bool {
        let (shape, actual) = lock.withLock { (state.shape, state.target) }
        return actual == target && (shape.source == nil || !hasStranger(over: target, besides: shape.others))
    }

    private func hasStranger(over target: ScreenWindowTarget, besides others: Set<pid_t>) -> Bool {
        let frame = CGRect(x: target.x, y: target.y, width: target.width, height: target.height)
        return CGWindowID(exactly: target.windowID).flatMap { WindowList.copy([.optionOnScreenAboveWindow, .excludeDesktopElements], $0) }?.contains { row in
            guard let owner = row[kCGWindowOwnerPID as String] as? pid_t, owner != target.processID, !others.contains(owner),
                  let bounds = (row[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) }) else { return false }
            return bounds.intersects(frame) && NSRunningApplication(processIdentifier: owner) != nil
        } ?? false
    }

    /// A window that is opening changes size on the way, and a second capture would take as long to start as the first. False when this one is over.
    private func turn(to target: ScreenWindowTarget, _ shape: Shape, _ filter: SCContentFilter) -> Bool {
        let (isOver, stream) = lock.withLock { () -> (Bool, SCStream?) in
            guard !state.isOver, state.target != target || state.shape != shape else { return (state.isOver, nil) }
            PerfMark.mark(state.windowID != target.windowID ? "feed.turned" : shape.source == nil ? "feed.resized" : "feed.pieces")
            (state.target, state.shape, state.filter) = (target, shape, filter)
            (state.frame, state.image, state.small, state.isTurning, state.usedAt) = (nil, nil, nil, true, .now)
            state.delivery = nil
            state.requestedAt = .now
            state.aim += 1
            return (false, state.isBusy ? nil : state.stream)
        }
        if lock.withLock({ state.isTurning }) { notify(detach: true) }
        if let stream { Task.detached(priority: .userInitiated) { await self.catchUp(stream) } }
        return !isOver
    }

    private func catchUp(_ stream: SCStream) async {
        guard lock.withLock({
            defer { state.isBusy = true }
            return !state.isBusy
        }) else { return }
        while true {
            let (aim, shape, filter) = lock.withLock { (state.aim, state.shape, state.filter) }
            do {
                try await stream.updateContentFilter(filter)
                try await stream.updateConfiguration(shape.configuration)
            } catch { return end() }
            let isDone = lock.withLock {
                guard state.aim == aim else { return false }
                // Frames queued before the retarget can be exactly the size of the new window.
                state.validFrom = mach_absolute_time()
                (state.isTurning, state.isBusy) = (false, false)
                return true
            }
            if isDone { return }
        }
    }

    private func run() async {
        let (shape, filter, aim) = lock.withLock { (state.shape, state.filter, state.aim) }
        let stream = SCStream(filter: filter, configuration: shape.configuration, delegate: self)
        do {
            try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: DispatchQueue(label: "perry.window.feed", qos: .userInteractive))
            try await stream.startCapture()
        } catch {
            PerfMark.mark("feed.start_failed")
            end()
            return
        }
        let (isOver, hasMoved) = lock.withLock {
            state.stream = stream
            return (state.isOver, state.aim != aim)
        }
        if isOver { try? await stream.stopCapture() } else if hasMoved { await catchUp(stream) }
        while let active = lock.withLock({ !state.isOver && state.usedAt.duration(to: .now) < Self.idleLimit ? (state.processID, state.windowID) : nil }) {
            guard CGPreflightScreenCaptureAccess(), VerifiedAXSession.isFrontWindow(pid: active.0, windowID: active.1) else { break }
            try? await Task.sleep(for: .seconds(1))
        }
        end()
    }

    private func end() {
        let stream = lock.withLock { () -> SCStream? in
            defer { state = State(target: state.target, isOver: true, shape: state.shape, filter: state.filter) }
            return state.stream
        }
        notify(detach: true)
        Self.current.withLock { if Self.running === self { Self.running = nil } }
        guard let stream else { return }
        Task.detached { try? await stream.stopCapture() }
    }

    var lastDrawn: ContinuousClock.Instant? { lock.withLock { state.frame?.arrived } }

    /// The window as it was last drawn, and when that was.
    func image(for target: ScreenWindowTarget) -> CGImage? {
        let (frame, image) = lock.withLock {
            guard state.target == target else { return (nil as Frame?, nil as CGImage?) }
            state.usedAt = .now
            return (state.frame, state.image)
        }
        guard image == nil, let frame, let made = Self.copy(frame.pixels) else { return image }
        return lock.withLock {
            guard state.target == target, state.frame?.arrived == frame.arrived else { return nil }
            state.image = made
            return made
        }
    }

    /// The same, small and grey, for telling whether anything changed.
    func pixels(for target: ScreenWindowTarget) -> WindowEyes.Pixels? {
        let (frame, small) = lock.withLock {
            guard state.target == target else { return (nil as Frame?, nil as WindowEyes.Pixels?) }
            state.usedAt = .now
            return (state.frame, state.small)
        }
        guard small == nil, let frame, let made = WindowEyes.Pixels(frame.pixels) else { return small }
        return lock.withLock {
            guard state.target == target, state.frame?.arrived == frame.arrived else { return nil }
            state.small = made
            return made
        }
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
            let displayed = attachments.first?[.displayTime] as? UInt64 ?? 0
            var witness: UUID?
            let isFirst: Bool? = lock.withLock {
                guard !state.isOver, !state.isTurning,
                      displayed >= state.validFrom,
                      CVPixelBufferGetWidth(pixels) == state.shape.width, CVPixelBufferGetHeight(pixels) == state.shape.height else { return nil }
                if let pending = state.delivery, displayed >= pending.sent {
                    witness = pending.runID
                    state.delivery = nil
                }
                defer { (state.frame, state.image, state.small) = (Frame(pixels: pixels, arrived: .now), nil, nil) }
                return state.frame == nil
            }
            guard let isFirst else { return }
            if let witness {
                let stamp = UInt64(AVAudioTime.seconds(forHostTime: displayed) * 1e9)
                PerfMark.display("plan.frame", runID: witness, presentationNS: stamp)
                PerfMark.write("plan.frame_received", runID: witness)
            }
            notify()
            if isFirst { PerfMark.mark("feed.live") }
        case .blank, .suspended:
            lock.withLock { (state.frame, state.image, state.small) = (nil, nil, nil) }
            notify()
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
