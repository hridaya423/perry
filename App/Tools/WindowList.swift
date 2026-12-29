import AppKit
import os

/// The system's list of windows.
///
/// macOS makes `CGWindowListCopyWindowInfo` wait for this app's own unfinished drawing while holding a lock that
/// drawing needs. Called from another thread in the middle of a redraw, the two block each other until a 500 ms
/// timeout. While the main thread sleeps no redraw is unfinished, and on the main thread the call falls between them.
enum WindowList {
    static func copy(_ options: CGWindowListOption, _ window: CGWindowID = kCGNullWindowID) -> [[String: Any]]? {
        if let saved = cached(options, window, at: .now) { return saved.windows }
        guard !Thread.isMainThread, !MainThread.isAsleep else { return read(options, window) }
        let answer = Answer()
        DispatchQueue.main.async(qos: .userInteractive, flags: .enforceQoS) {
            guard answer.isWanted else { return }
            answer.give(read(options, window))
        }
        return answer.wait() ?? read(options, window)
    }

    private struct Taken: @unchecked Sendable {
        let windows: [[String: Any]]?, options: CGWindowListOption, window: CGWindowID, at: ContinuousClock.Instant
    }

    private static let recent = OSAllocatedUnfairLock<[Taken]>(initialState: [])
    /// One step asks some 40 times, often several at once, and each answer takes about 2 ms. No window opens and draws in less than this.
    private static let life: Duration = .milliseconds(4)

    private static func cached(_ options: CGWindowListOption, _ window: CGWindowID, at time: ContinuousClock.Instant) -> Taken? {
        recent.withLock { $0.first { $0.options == options && $0.window == window && $0.at.duration(to: time) < life } }
    }

    private static func read(_ options: CGWindowListOption, _ window: CGWindowID) -> [[String: Any]]? {
        let asked = ContinuousClock.now
        if let taken = cached(options, window, at: asked) { return taken.windows }
        let windows = CGWindowListCopyWindowInfo(options, window) as? [[String: Any]]
        recent.withLock { $0 = $0.filter { $0.at.duration(to: asked) < life } + [Taken(windows: windows, options: options, window: window, at: asked)] }
        return windows
    }

    private enum MainThread {
        private static let asleep = OSAllocatedUnfairLock(initialState: false)
        private static let watching: Void = DispatchQueue.main.async {
            for (activity, order, sleeps) in [(CFRunLoopActivity.beforeWaiting, CFIndex.max, true), (.afterWaiting, .min, false)] {
                let observer = CFRunLoopObserverCreateWithHandler(nil, activity.rawValue, true, order) { _, _ in
                    asleep.withLock { $0 = sleeps }
                }
                CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
            }
        }

        static var isAsleep: Bool {
            _ = watching
            return asleep.withLock { $0 }
        }
    }

    private final class Answer: @unchecked Sendable {
        private let lock = NSLock(), done = DispatchSemaphore(value: 0)
        private var abandoned = false
        private var windows: [[String: Any]]?

        var isWanted: Bool { lock.withLock { !abandoned } }

        func give(_ found: [[String: Any]]?) {
            lock.withLock { windows = found }
            done.signal()
        }

        /// Nil when the main thread is held up, perhaps by the caller itself.
        func wait() -> [[String: Any]]?? {
            let arrived = done.wait(timeout: .now() + .milliseconds(60)) == .success
            return lock.withLock {
                abandoned = true
                return arrived ? .some(windows) : nil
            }
        }
    }
}
