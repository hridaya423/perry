import Foundation
import os

/// Take the revision before reading. A change during the read wakes every reader
/// of that revision, even if they haven't started waiting yet.
final class SurfaceChanges: Sendable {
    private struct State {
        var revision = 0
        var waiters: [UUID: CheckedContinuation<Bool, Never>] = [:]
    }
    private let state = OSAllocatedUnfairLock(initialState: State())

    var revision: Int { state.withLock { $0.revision } }

    func signal() {
        let listeners = state.withLock { state in
            state.revision += 1
            defer { state.waiters = [:] }
            return state.waiters.values
        }
        for listener in listeners { listener.resume(returning: true) }
    }

    @discardableResult
    func wait(after mark: Int, within limit: Duration) async -> Bool {
        guard !Task.isCancelled, limit > .zero else { return false }
        let id = UUID()
        return await withTaskCancellationHandler {
            var timer: Task<Void, Error>?
            defer { timer?.cancel() }
            return await withCheckedContinuation { continuation in
                let subscribed = state.withLock { state in
                    guard state.revision == mark, !Task.isCancelled else { return false }
                    state.waiters[id] = continuation
                    return true
                }
                guard subscribed else { continuation.resume(returning: !Task.isCancelled); return }
                timer = Task {
                    try await Task.sleep(for: limit)
                    cancel(id)
                }
            }
        } onCancel: { self.cancel(id) }
    }

    private func cancel(_ id: UUID) {
        state.withLock { $0.waiters.removeValue(forKey: id) }?.resume(returning: false)
    }
}

/// A generation of one app's foreground window. AX notifications can omit the window ID, so any
/// mutation by that app invalidates its readers. The target still has to match when a reader acts.
struct WindowRevision: Sendable {
    private static let sources = OSAllocatedUnfairLock(uncheckedState: NSMapTable<NSNumber, SurfaceChanges>.strongToWeakObjects())
    private let changes: SurfaceChanges
    private let mark: Int

    init(pid: pid_t) {
        let source = Self.sources.withLockUnchecked { sources in
            let key = NSNumber(value: pid)
            if let existing = sources.object(forKey: key) { return existing }
            let source = SurfaceChanges()
            sources.setObject(source, forKey: key)
            return source
        }
        changes = source
        mark = source.revision
    }

    var isCurrent: Bool { changes.revision == mark }

    func wait(within limit: Duration) async {
        await changes.wait(after: mark, within: limit)
    }

    static func changed(pid: pid_t) {
        sources.withLockUnchecked { $0.object(forKey: NSNumber(value: pid)) }?.signal()
    }
}
