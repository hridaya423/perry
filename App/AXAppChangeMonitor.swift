import ApplicationServices
import Foundation

final class AXAppChangeMonitor: @unchecked Sendable {
    /// What a notification is handed. It can arrive while the monitor is being freed on another thread.
    private final class Address: @unchecked Sendable {
        private(set) weak var monitor: AXAppChangeMonitor?
        let pid: pid_t
        init(_ monitor: AXAppChangeMonitor, pid: pid_t) {
            self.monitor = monitor
            self.pid = pid
        }
    }

    private struct State {
        var observer: AXObserver?
        var address: Address?
        var observedPID: pid_t?
        var notificationNames: [String] = []
        var delivered = 0
    }

    private let changes = SurfaceChanges()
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

    static let windows = [kAXWindowCreatedNotification, kAXFocusedWindowChangedNotification, kAXMainWindowChangedNotification]
    static let lists = notifications + [kAXRowCountChangedNotification, kAXSelectedRowsChangedNotification, kAXLayoutChangedNotification]

    deinit { tearDownObserver() }

    func waitForChange(pid: pid_t, within: Duration) async -> Bool {
        guard within > .zero, ensureObserver(pid: pid) else { return false }
        let mark = lock.withLock { state.delivered }
        guard await changes.wait(after: mark, within: within) else { return false }
        lock.withLock { state.delivered = changes.revision }
        return true
    }

    var changeCount: Int { changes.revision }

    /// Each notification name costs one cross-process call.
    func arm(pid: pid_t, notifications: [String] = AXAppChangeMonitor.notifications, timeout: Float = 0.25) -> Int? {
        guard ensureObserver(pid: pid, messagingTimeout: timeout, names: notifications) else { return nil }
        return changeCount
    }

    func wait(after mark: Int, within: Duration) async -> Bool {
        await changes.wait(after: mark, within: within)
    }

    func release() {
        tearDownObserver()
    }

    func noteSignal() { changes.signal() }

    private func ensureObserver(
        pid: pid_t, messagingTimeout: Float = 0, names: [String] = AXAppChangeMonitor.notifications
    ) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if state.observedPID == pid, state.observer != nil, state.notificationNames == names { return true }
        tearDownObserverLocked()
        guard AXIsProcessTrusted() else { return false }
        var observer: AXObserver?
        let address = Address(self, pid: pid), refcon = Unmanaged.passUnretained(address).toOpaque()
        guard AXObserverCreate(pid, { _, _, _, refcon in
            guard let refcon else { return }
            let address = Unmanaged<Address>.fromOpaque(refcon).takeUnretainedValue()
            WindowRevision.changed(pid: address.pid)
            address.monitor?.noteSignal()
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
        state.delivered = changes.revision
        return true
    }

    private struct Past: @unchecked Sendable {
        let observer: AXObserver, address: Address?, pid: pid_t?, names: [String]

        func stopListening() {
            guard let app = pid.map(AXUIElementCreateApplication) else { return }
            AXUIElementSetMessagingTimeout(app, 0.25)
            for name in names where AXObserverRemoveNotification(observer, app, name as CFString) == .cannotComplete { break }
        }
    }

    private func tearDownObserverLocked() {
        guard let observer = state.observer else { return }
        CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .defaultMode)
        // A notification already being delivered on the main thread still uses the observer and the address.
        let past = Past(observer: observer, address: state.address, pid: state.observedPID, names: state.notificationNames)
        DispatchQueue.main.async { DispatchQueue.global(qos: .utility).async { past.stopListening() } }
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
