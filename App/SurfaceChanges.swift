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
