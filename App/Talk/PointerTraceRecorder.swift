import AppKit
import PerryBrain
import QuartzCore

@MainActor
final class PointerTraceRecorder {
    typealias PointProvider = @MainActor () -> CGPoint
    typealias WindowProbe = @MainActor (CGPoint) -> Int?
    typealias FrameListProvider = @MainActor () -> [CGRect]

    private let point: PointProvider
    private let perryFrames: FrameListProvider
    private let windowUnder: WindowProbe
    private let interval: TimeInterval
    private let capacity: Int
    private let stationaryReprobeInterval: TimeInterval
    private let now: @MainActor () -> TimeInterval

    private var timer: Timer?
    private var startedAt: TimeInterval = 0

    /// Fixed-size ring: a new sample overwrites the oldest slot instead of shifting the array.
    private var ring: [TraceSample?]
    private var writeIndex = 0
    private var count = 0

    private var lastPoint: CGPoint?
    private var lastWindowID: Int?
    private var lastWindowProbeAt: TimeInterval = -.infinity

    init(
        point: @escaping PointProvider,
        perryFrames: @escaping FrameListProvider = { [] },
        windowUnder: @escaping WindowProbe = { _ in nil },
        interval: TimeInterval = 1.0 / 60,
        capacity: Int = 360,
        stationaryReprobeInterval: TimeInterval = 0.25,
        now: @escaping @MainActor () -> TimeInterval = { CACurrentMediaTime() }
    ) {
        self.point = point
        self.perryFrames = perryFrames
        self.windowUnder = windowUnder
        self.interval = interval
        self.capacity = max(1, capacity)
        self.stationaryReprobeInterval = max(0, stationaryReprobeInterval)
        self.now = now
        ring = Array(repeating: nil, count: self.capacity)
    }

    static func live() -> PointerTraceRecorder {
        PointerTraceRecorder(
            point: { Self.mouseLocationInAXSpace() },
            perryFrames: { Self.perryWindowFramesInAXSpace() },
            windowUnder: { Self.onScreenWindow(under: $0) }
        )
    }

    var samples: [TraceSample] {
        guard count > 0 else { return [] }
        let start = (writeIndex - count + capacity) % capacity
        return (0..<count).compactMap { ring[(start + $0) % capacity] }
    }

    func start() {
        timer?.invalidate()
        clearSamples()
        startedAt = now()
        timer = Timer.scheduledTimer(withTimeInterval: interval, repeats: true) { [weak self] _ in
            // The timer is scheduled on the main run loop, so this fires on the main thread;
            // a stray thread skips the sample instead of trapping.
            guard Thread.isMainThread else { return }
            MainActor.assumeIsolated { _ = self?.record() }
        }
    }

    @discardableResult
    func stop() -> [TraceSample] {
        timer?.invalidate()
        timer = nil
        return samples
    }

    @discardableResult
    func record() -> TraceSample {
        let timestamp = now()
        let p = point()
        let windowID = windowUnderPointer(p, at: timestamp)
        let sample = TraceSample(
            t: timestamp - startedAt,
            point: p,
            windowID: windowID,
            overPerry: perryFrames().contains { $0.contains(p) }
        )
        push(sample)
        return sample
    }

    /// A stationary pointer reuses the last window hit for a short interval, because probing
    /// walks the whole on-screen window list. Movement always probes, and a stationary pointer
    /// still revalidates so a window that appears underneath it is picked up.
    private func windowUnderPointer(_ p: CGPoint, at timestamp: TimeInterval) -> Int? {
        let moved = lastPoint.map { $0 != p } ?? true
        let stale = timestamp - lastWindowProbeAt >= stationaryReprobeInterval
        guard moved || stale else { return lastWindowID }
        lastPoint = p
        lastWindowProbeAt = timestamp
        lastWindowID = windowUnder(p)
        return lastWindowID
    }

    private func push(_ sample: TraceSample) {
        ring[writeIndex] = sample
        writeIndex = (writeIndex + 1) % capacity
        count = min(count + 1, capacity)
    }

    private func clearSamples() {
        ring = Array(repeating: nil, count: capacity)
        writeIndex = 0
        count = 0
        lastPoint = nil
        lastWindowID = nil
        lastWindowProbeAt = -.infinity
    }

    static func mouseLocationInAXSpace() -> CGPoint {
        let location = NSEvent.mouseLocation
        let maxY = NSScreen.screens.first?.frame.maxY ?? 0
        return CGPoint(x: location.x, y: maxY - location.y)
    }

    static func perryWindowFramesInAXSpace() -> [CGRect] {
        let maxY = NSScreen.screens.first?.frame.maxY ?? 0
        return perryInteractiveFrames(of: NSApp.windows, primaryMaxY: maxY)
    }

    static func perryInteractiveFrames(of windows: [NSWindow], primaryMaxY maxY: CGFloat) -> [CGRect] {
        windows
            .filter { $0.isVisible && !$0.ignoresMouseEvents && $0.alphaValue > 0.01 }
            .map { window in
                let frame = window.frame
                return CGRect(x: frame.minX, y: maxY - frame.maxY, width: frame.width, height: frame.height)
            }
    }

    static func onScreenWindow(under axPoint: CGPoint) -> Int? {
        guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] else {
            return nil
        }
        let ownPID = ProcessInfo.processInfo.processIdentifier
        for info in list {
            guard (info[kCGWindowLayer as String] as? Int) == 0,
                  (info[kCGWindowOwnerPID as String] as? Int32) != ownPID,
                  let bounds = info[kCGWindowBounds as String] as? [String: Any],
                  let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary),
                  frame.contains(axPoint),
                  let number = info[kCGWindowNumber as String] as? Int else {
                continue
            }
            return number
        }
        return nil
    }
}
