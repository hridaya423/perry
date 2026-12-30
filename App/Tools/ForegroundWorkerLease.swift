import ApplicationServices
import CoreGraphics
import Foundation
import PerryBrain

final class ForegroundWorkerLease: @unchecked Sendable {
    private let lock = NSLock()
    private var handles: [UUID: ScreenWorkerHandle] = [:]

    func withRun<Value: Sendable>(
        _ runID: UUID,
        workers: ScreenWorkerService,
        interactive: Bool = true,
        operation: @escaping @Sendable () async throws -> Value
    ) async throws -> Value {
        if worker(for: runID) != nil { return try await operation() }
        return try await workers.withWorker(scope: interactive ? .interactive : .background, resources: [], wait: interactive, runID: runID) { worker in
            self.set(worker, for: runID)
            defer { self.set(nil, for: runID) }
            return try await operation()
        }
    }

    func worker(for runID: UUID) -> ScreenWorkerHandle? {
        lock.lock()
        defer { lock.unlock() }
        return handles[runID]
    }

    func set(_ handle: ScreenWorkerHandle?, for runID: UUID) {
        lock.lock()
        handles[runID] = handle
        lock.unlock()
    }
}

func withScreenWorker<Value: Sendable>(
    _ workers: ScreenWorkerService,
    lease: ForegroundWorkerLease?,
    runID: UUID,
    resources: Set<BackgroundTaskResource>,
    _ body: @escaping @Sendable (ScreenWorkerHandle) async throws -> Value
) async throws -> Value {
    try ToolContext.requireDispatch()
    let explained: @Sendable (ScreenWorkerHandle) async throws -> Value = { worker in
        do {
            return try await body(worker)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            throw ComputerUseAccessError.missing() ?? error
        }
    }
    if let lent = lease?.worker(for: runID) {
        try await lent.claimResources(resources, wait: true)
        try await ToolContext.current?.checkContinuation()
        try ToolContext.requireDispatch()
        return try await explained(lent)
    }
    return try await workers.withWorker(scope: .background, resources: resources, wait: true, runID: runID, operation: explained)
}

struct ComputerUseAccessError: LocalizedError {
    let missing: [String]

    static func missing() -> ComputerUseAccessError? {
        var missing: [String] = []
        if !AXIsProcessTrusted() { missing.append("Accessibility") }
        if !CGPreflightScreenCaptureAccess() { missing.append("Screen Recording") }
        return missing.isEmpty ? nil : ComputerUseAccessError(missing: missing)
    }

    var errorDescription: String? {
        "Perry can’t see or use other apps because \(missing.joined(separator: " and ")) is off for Perry. "
            + "Tell the user to turn it on in Settings > Privacy, then try again."
    }
}
