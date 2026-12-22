import AppKit
import os

/// The system's list of windows.
///
/// macOS makes `CGWindowListCopyWindowInfo` wait for this app's own unfinished drawing while holding a lock that
/// drawing needs. Called from another thread in the middle of a redraw, the two block each other until a 500 ms
/// timeout. While the main thread sleeps no redraw is unfinished, and on the main thread the call falls between them.
enum WindowList {
    static func copy(_ options: CGWindowListOption, _ window: CGWindowID = kCGNullWindowID) -> [[String: Any]]? {
        guard !Thread.isMainThread, !MainThread.isAsleep else { return read(options, window) }
        let answer = Answer()
        DispatchQueue.main.async(qos: .userInteractive, flags: .enforceQoS) {
            guard answer.isWanted else { return }
            answer.give(read(options, window))
        }
        return answer.wait() ?? read(options, window)
    }

    private static func read(_ options: CGWindowListOption, _ window: CGWindowID) -> [[String: Any]]? {
        CGWindowListCopyWindowInfo(options, window) as? [[String: Any]]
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
