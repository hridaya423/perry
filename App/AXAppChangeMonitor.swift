import ApplicationServices
import Foundation

final class AXAppChangeMonitor: @unchecked Sendable {
    /// What a notification is handed. It can arrive while the monitor is being freed on another thread.
    private final class Address: @unchecked Sendable {
        private(set) weak var monitor: AXAppChangeMonitor?
        init(_ monitor: AXAppChangeMonitor) { self.monitor = monitor }
    }

    private struct State {
        var observer: AXObserver?
        var address: Address?
        var observedPID: pid_t?
        var lastChange: ContinuousClock.Instant?
        var notificationNames: [String] = []
        var pending = 0
        var delivered = 0
        var waiter: CheckedContinuation<Bool, Never>?
        var timeout: Task<Void, Never>?
    }

    private let lock = NSLock()
    private var state = State()

    static let notifications: [String] = [
        kAXCreatedNotification,
        kAXUIElementDestroyedNotification,
        kAXFocusedUIElementChangedNotification,
        kAXValueChangedNotification,
        kAXTitleChangedNotification,
        kAXWindowCreatedNotification,
    ]

    deinit { tearDownObserver() }

    func waitForChange(pid: pid_t, within: Duration) async -> Bool {
        guard within > .zero, ensureObserver(pid: pid) else { return false }
        return await park(within: within) { state in
            guard state.pending > state.delivered else { return false }
            state.delivered = state.pending
            return true
        }
    }

    var changeCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return state.pending
    }

    /// Starts watching `pid` and returns the change count to settle against, or nil when the app can't be observed.
    /// Give each caller its own monitor and `release()` it when done: a monitor has one waiter and one watched app,
    /// so sharing one between runs would let one run's wait end another's.
    /// `notifications` narrows what is subscribed, which is one cross-process call per name.
    func arm(pid: pid_t, notifications: [String] = AXAppChangeMonitor.notifications) -> Int? {
        guard ensureObserver(pid: pid, messagingTimeout: 0.25, names: notifications) else { return nil }
        return changeCount
    }

    /// Returns true as soon as the count is past `mark`, including a change that landed before this call.
    /// False means the time ran out or the wait was cancelled.
    func wait(after mark: Int, within: Duration) async -> Bool {
        await park(within: within) { $0.pending > mark }
    }

    func release() {
        tearDownObserver()
    }

    /// Waits for a change after `since`, then for `quiet` with no further change, never longer than `limit`.
    /// Returns false when nothing changed within `firstChange`, or when the wait was cancelled.
    func settle(since: Int, firstChange: Duration, quiet: Duration, limit: Duration) async -> Bool {
        let clock = ContinuousClock()
        let deadline = clock.now.advanced(by: limit)
        let first = min(since, changeCount)
        guard await park(within: min(firstChange, limit), ready: { $0.pending > first }) else { return false }
        while !Task.isCancelled {
            let (seen, last) = lock.withLock { (state.pending, state.lastChange) }
            let until = min(deadline, (last ?? clock.now).advanced(by: quiet))
            let remaining = clock.now.duration(to: until)
            guard remaining > .zero else { break }
            let signaled = await park(within: remaining, ready: { $0.pending > seen })
            if !signaled && changeCount == seen { break }
        }
        return !Task.isCancelled
    }

    private func park(within: Duration, ready: @escaping (inout State) -> Bool) async -> Bool {
        guard within > .zero else { return false }
        return await withTaskCancellationHandler {
            await withCheckedContinuation { (cont: CheckedContinuation<Bool, Never>) in
                lock.lock()
                if Task.isCancelled {
                    lock.unlock()
                    cont.resume(returning: false)
                    return
                }
                if ready(&state) {
                    lock.unlock()
                    cont.resume(returning: true)
                    return
                }
                state.waiter?.resume(returning: false)
                state.timeout?.cancel()
                state.waiter = cont
                lock.unlock()
                let timeout = Task { [weak self] in
                    try? await Task.sleep(for: within)
                    guard !Task.isCancelled else { return }
                    self?.resumeWaiter(signaled: false)
                }
                lock.lock()
                if state.waiter == nil {
                    lock.unlock()
                    timeout.cancel()
                } else {
                    state.timeout = timeout
                    lock.unlock()
                }
            }
        } onCancel: { [weak self] in
            self?.resumeWaiter(signaled: false)
        }
    }

    func noteSignal() {
        lock.lock()
        state.lastChange = .now
        state.pending += 1
        let waiter = state.waiter
        if waiter != nil {
            state.waiter = nil
            state.delivered = state.pending
            state.timeout?.cancel()
            state.timeout = nil
        }
        lock.unlock()
        waiter?.resume(returning: true)
    }

    private func resumeWaiter(signaled: Bool) {
        lock.lock()
        let waiter = state.waiter
        state.waiter = nil
        state.timeout?.cancel()
        state.timeout = nil
        if waiter != nil, signaled {
            state.delivered = state.pending
        }
        lock.unlock()
        waiter?.resume(returning: signaled)
    }

    private func ensureObserver(
        pid: pid_t, messagingTimeout: Float = 0, names: [String] = AXAppChangeMonitor.notifications
    ) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if state.observedPID == pid, state.observer != nil, state.notificationNames == names { return true }
        tearDownObserverLocked()
        guard AXIsProcessTrusted() else { return false }
        var observer: AXObserver?
        let address = Address(self), refcon = Unmanaged.passUnretained(address).toOpaque()
        guard AXObserverCreate(pid, { _, _, _, refcon in
            guard let refcon else { return }
            Unmanaged<Address>.fromOpaque(refcon).takeUnretainedValue().monitor?.noteSignal()
        }, &observer) == .success, let observer else { return false }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, messagingTimeout)
        for name in names where AXObserverAddNotification(observer, app, name as CFString, refcon) == .cannotComplete {
            // The app is busy, and each name still to come would wait just as long.
            DispatchQueue.main.async { withExtendedLifetime(address) {} }
            return false
        }
        let runLoop = CFRunLoopGetMain()
        CFRunLoopAddSource(runLoop, AXObserverGetRunLoopSource(observer), .defaultMode)
        CFRunLoopWakeUp(runLoop)
        state.observer = observer
        state.address = address
        state.observedPID = pid
        state.notificationNames = names
        state.lastChange = nil
        state.pending = 0
        state.delivered = 0
        return true
    }

    private func tearDownObserverLocked() {
        guard let observer = state.observer else { return }
        let app = state.observedPID.map { AXUIElementCreateApplication($0) }
        if let app {
            AXUIElementSetMessagingTimeout(app, 0.25)
            for name in state.notificationNames where AXObserverRemoveNotification(observer, app, name as CFString) == .cannotComplete { break }
        }
        CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .defaultMode)
        // A notification already being delivered on the main thread still uses the address.
        let address = state.address
        DispatchQueue.main.async { withExtendedLifetime(address) {} }
        state.observer = nil
        state.address = nil
        state.observedPID = nil
    }

    private func tearDownObserver() {
        lock.lock()
        tearDownObserverLocked()
        lock.unlock()
    }
}
