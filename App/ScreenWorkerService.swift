import Foundation
import PerryBrain
import PerryRuntimes

enum ScreenWorkerScope: Hashable, Sendable {
    case background, interactive, foreground, guide, dictation

    var capacity: Int { self == .background ? 3 : 1 }
}

enum ScreenWorkerError: Error, Equatable, LocalizedError {
    case admissionClosed
    case capacityReached
    case resourceBusy
    case retired
    case operationDidNotStop
    case maintenanceInsideWorker

    var errorDescription: String? {
        switch self {
        case .admissionClosed: "Perry is shutting down and can’t start screen control. Open Perry again to retry."
        case .capacityReached: "Perry is already running as many tasks as it can. Wait for one to finish, or stop one."
        case .resourceBusy: "Another task is using that app. Wait for it to finish, or stop it."
        case .retired: "Screen control for this task already ended. Start the task again."
        case .operationDidNotStop: "Screen control didn’t stop when asked. Quit and reopen Perry."
        case .maintenanceInsideWorker: "Perry can’t restart screen control while a task is using it. Stop the task, then try again."
        }
    }
}

struct ScreenWorkerHandle: Sendable {
    fileprivate let service: ScreenWorkerService
    fileprivate let allocation: UUID

    /// Without a hint, the window in front.
    func find(_ hint: ScreenTargetHint?) async throws -> ScreenWindowTarget {
        try await service.find(hint, allocation: allocation)
    }

    /// Without a target, the window it read last, or else the one in front.
    func capture(target: ScreenTargetHint? = nil, _ part: WindowReader.Part = .both) async throws -> ScreenCapturedWindow {
        do { return try await service.capture(target: target, part, allocation: allocation) } catch ScreenError.protectedTarget {
            guard let bundleID = target?.bundleID ?? EnvironmentProbe.frontmostTarget().bundleID, await Leave.letIn(bundleID) else { throw ScreenError.protectedTarget }
            return try await service.capture(target: target, part, allocation: allocation)
        }
    }

    /// Acts in the window it read last, by the controls it found there.
    func perform(_ action: ComputerAction) async throws {
        try await service.perform(action, allocation: allocation)
    }

    /// The same, only while that window is still the one a plan was made for.
    func perform(_ action: ComputerAction, in window: ExecutableAction.WindowIdentity) async throws {
        try await service.perform(action, in: window, allocation: allocation)
    }

    func insertText(_ text: String, target: ScreenTargetHint, focus: CursorText.Focus? = nil) async throws {
        try await service.insertText(text, target: target, focus: focus, allocation: allocation)
    }

    func claimResources(_ resources: Set<BackgroundTaskResource>, wait: Bool = false) async throws {
        try await service.reserve(resources, allocation: allocation, wait: wait)
    }
}

/// How a worker reaches windows. Tests put windows of their own here.
struct WindowAccess: Sendable {
    var find: @Sendable (ScreenTargetHint?) async throws -> ScreenWindowTarget
    var read: @Sendable (ScreenWindowTarget, WindowReader.Part) async throws -> WindowReader.Reading
    var act: @Sendable (ComputerAction, WindowHands) async throws -> Void

    static let live = WindowAccess(find: { try WindowReader.resolve($0) }, read: { try await WindowReader.read($0, $1) }, act: { try await $1.perform($0) })
}

private enum ScreenWorkerContext {
    @TaskLocal static var serviceID: UUID?
}

actor ScreenWorkerService {
    private enum Admission { case accepting, maintenance, blocked, closed }

    private struct Worker {
        let scope: ScreenWorkerScope
        let runID: UUID?
        var resources: Set<BackgroundTaskResource>
        /// The window it read last.
        var hands: WindowHands?
        var cancelOperation: @Sendable () -> Void = {}
        var operationFinished = false
        var waiter: CheckedContinuation<Void, Never>?
        var isRetiring = false
        var completion: Task<Void, Error>?
        var stopDeadline: ContinuousClock.Instant?
        var drainWaiters: [UUID: CheckedContinuation<Void, Never>] = [:]
    }

    private let serviceID = UUID()
    private let windows: WindowAccess
    private var admission = Admission.accepting
    private var workers: [UUID: Worker] = [:]
    private var queued: [UUID: CheckedContinuation<Void, Never>] = [:]
    private var maintenanceCompletion: Task<Void, Never>?

    init(windows: WindowAccess = .live) { self.windows = windows }

    func withWorker<Value: Sendable>(
        scope: ScreenWorkerScope,
        resources: Set<BackgroundTaskResource>,
        wait: Bool = false,
        runID: UUID? = nil,
        operation: @escaping @Sendable (ScreenWorkerHandle) async throws -> Value
    ) async throws -> Value {
        let allocation = UUID()
        let resources = Self.normalized(resources)
        try await acquire(wait: wait, resources: resources, runID: runID) {
            guard admission == .accepting else { throw ScreenWorkerError.admissionClosed }
            let occupied = workers.values.count { $0.scope == scope }
            if scope == .interactive || scope == .background {
                let shared = workers.values.count { $0.scope == .interactive || $0.scope == .background }
                guard shared < ScreenWorkerScope.background.capacity + ScreenWorkerScope.interactive.capacity,
                      scope == .interactive || occupied < scope.capacity else { throw ScreenWorkerError.capacityReached }
            } else if occupied >= scope.capacity { throw ScreenWorkerError.capacityReached }
            try requireAvailable(resources, excluding: allocation)
            workers[allocation] = Worker(scope: scope, runID: runID, resources: resources)
        }
        let handle = ScreenWorkerHandle(service: self, allocation: allocation)
        let serviceID = serviceID
        let task = Task {
            let result: Result<Value, Error>
            do {
                let value = try await ScreenWorkerContext.$serviceID.withValue(serviceID) {
                    try await ToolContext.current?.checkContinuation()
                    try ToolContext.requireDispatch()
                    return try await operation(handle)
                }
                try Task.checkCancellation()
                result = .success(value)
            } catch {
                result = .failure(error)
            }
            self.operationFinished(allocation)
            return try result.get()
        }
        workers[allocation]?.cancelOperation = { task.cancel() }
        return try await withTaskCancellationHandler {
            await waitForOperationOrRetirement(allocation)
            try await completeRetirement(allocation).value
            try Task.checkCancellation()
            return try await task.value
        } onCancel: {
            Task { await self.beginRetirement(allocation) }
        }
    }

    func withWorkersStopped<Value: Sendable>(
        operation: @escaping @Sendable () async throws -> Value
    ) async throws -> Value {
        try requireOutsideWorker()
        try Task.checkCancellation()
        guard admission == .accepting || admission == .blocked else { throw ScreenWorkerError.admissionClosed }
        admission = .maintenance
        wakeQueued()
        do {
            try await stopWorkers()
        } catch {
            if admission == .maintenance { admission = .blocked }
            throw error
        }
        defer {
            maintenanceCompletion = nil
            if admission == .maintenance { admission = .accepting }
        }
        try Task.checkCancellation()
        guard admission == .maintenance else { throw ScreenWorkerError.admissionClosed }
        let serviceID = serviceID
        let task = Task {
            try await ScreenWorkerContext.$serviceID.withValue(serviceID) {
                try Task.checkCancellation()
                return try await operation()
            }
        }
        maintenanceCompletion = Task { _ = await task.result }
        return try await withTaskCancellationHandler {
            let value = try await task.value
            try Task.checkCancellation()
            return value
        } onCancel: {
            task.cancel()
        }
    }

    func shutdown() async throws {
        try requireOutsideWorker()
        admission = .closed
        wakeQueued()
        try await stopWorkers()
        await maintenanceCompletion?.value
    }

    // Only admission is retryable. A busy error from an operation may follow a successful write.
    private func acquire(wait: Bool, resources: Set<BackgroundTaskResource>, runID: UUID?, _ check: () throws -> Void) async throws {
        let deadline = ContinuousClock.now + .seconds(90)
        var waiting = false
        defer {
            if waiting { PerfMark.write(ToolContext.mayDispatch ? "worker.wait_end" : "worker.cancelled", runID: runID) }
        }
        while true {
            try ToolContext.requireDispatch()
            do { return try check() }
            catch let error as ScreenWorkerError where wait && (error == .resourceBusy || error == .capacityReached) {
                guard ContinuousClock.now < deadline else { throw error }
                if !waiting, PerfMark.isRecording {
                    waiting = true
                    let resource = resources.first { requested in
                        workers.values.contains { worker in worker.resources.contains { Self.conflicts(requested, $0) } }
                    }
                    let reason: String
                    if error == .capacityReached { reason = "capacity" }
                    else if case .application = resource { reason = "application" }
                    else { reason = "workspace" }
                    PerfMark.write("worker.wait", runID: runID)
                    PerfMark.write("worker.wait.\(reason).active.\(workers.count).queued.\(queued.count)", runID: runID)
                }
                let token = UUID()
                let timeout = Task {
                    try await Task.sleep(until: deadline, clock: .continuous)
                    self.resume(token)
                }
                let wake: @Sendable () -> Void = { Task { await self.resume(token) } }
                let remove = ToolContext.current?.onRevocation(wake)
                defer {
                    remove?()
                    timeout.cancel()
                }
                await withTaskCancellationHandler {
                    await withCheckedContinuation { continuation in
                        if ToolContext.mayDispatch { queued[token] = continuation }
                        else { continuation.resume() }
                    }
                } onCancel: { wake() }
                try ToolContext.requireDispatch()
                guard ContinuousClock.now < deadline else { throw error }
            }
        }
    }

    private func resume(_ token: UUID) { queued.removeValue(forKey: token)?.resume() }

    private func wakeQueued() {
        let waiting = queued.values
        queued.removeAll()
        for waiter in waiting { waiter.resume() }
    }

    fileprivate func reserve(_ resources: Set<BackgroundTaskResource>, allocation: UUID, wait: Bool) async throws {
        let normalized = Self.normalized(resources)
        try await acquire(wait: wait, resources: normalized, runID: workers[allocation]?.runID) {
            try claim(normalized, allocation: allocation)
        }
    }

    private func claim(_ resources: Set<BackgroundTaskResource>, allocation: UUID) throws {
        try Task.checkCancellation()
        _ = try activeWorker(allocation)
        try requireAvailable(resources, excluding: allocation)
        workers[allocation]?.resources.formUnion(resources)
    }

    fileprivate func capture(target hint: ScreenTargetHint?, _ part: WindowReader.Part, allocation: UUID) async throws -> ScreenCapturedWindow {
        let worker = try activeWorker(allocation)
        PerfMark.mark("guide.resolve.begin")
        let requested = hint ?? worker.hands?.target.hint
        let target = try await windows.find(requested)
        PerfMark.mark("guide.resolve.end")
        let resources: Set<BackgroundTaskResource> = [.application(target.bundleID.lowercased())]
        do { try claim(resources, allocation: allocation) }
        catch ScreenWorkerError.resourceBusy {
            try await reserve(resources, allocation: allocation, wait: true)
            guard try await windows.find(requested) == target else { throw ScreenError.targetMismatch }
            _ = try activeWorker(allocation)
        }
        try Task.checkCancellation()
        PerfMark.mark("guide.state.begin")
        defer { PerfMark.mark("guide.state.end") }
        let reading = try await windows.read(target, part)
        _ = try activeWorker(allocation)
        workers[allocation]?.hands = WindowHands(target: target, controls: reading.controls)
        return reading.window
    }

    fileprivate func find(_ hint: ScreenTargetHint?, allocation: UUID) async throws -> ScreenWindowTarget {
        _ = try activeWorker(allocation)
        return try await windows.find(hint)
    }

    fileprivate func perform(_ action: ComputerAction, in window: ExecutableAction.WindowIdentity? = nil, allocation: UUID) async throws {
        try Task.checkCancellation()
        guard let hands = try activeWorker(allocation).hands else { throw ScreenError.targetNotFound }
        guard window.map({ $0.processID == hands.target.processID && Int64($0.windowID) == hands.target.windowID && $0.bundleID.caseInsensitiveCompare(hands.target.bundleID) == .orderedSame }) ?? true else {
            throw ScreenError.targetMismatch
        }
        try claim([.application(hands.target.bundleID.lowercased())], allocation: allocation)
        try await windows.act(action, hands)
    }

    fileprivate func insertText(_ text: String, target hint: ScreenTargetHint, focus: CursorText.Focus?, allocation: UUID) async throws {
        _ = try activeWorker(allocation)
        let target = try await windows.find(hint)
        try claim([.application(target.bundleID.lowercased())], allocation: allocation)
        try await windows.act(.type(text, into: nil), WindowHands(target: target, controls: [:], requiredFocus: focus))
    }

    private func activeWorker(_ allocation: UUID) throws -> Worker {
        guard let worker = workers[allocation], !worker.isRetiring else {
            throw ScreenWorkerError.retired
        }
        return worker
    }

    private func operationFinished(_ allocation: UUID) {
        workers[allocation]?.operationFinished = true
        if let drained = workers[allocation]?.drainWaiters {
            workers[allocation]?.drainWaiters = [:]
            for waiter in drained.values { waiter.resume() }
        }
        let waiter = workers[allocation]?.waiter
        workers[allocation]?.waiter = nil
        waiter?.resume()
    }

    private func waitForOperationOrRetirement(_ allocation: UUID) async {
        guard let worker = workers[allocation], !worker.operationFinished, !worker.isRetiring else { return }
        await withCheckedContinuation { workers[allocation]?.waiter = $0 }
    }

    private func beginRetirement(_ allocation: UUID) {
        guard let worker = workers[allocation], !worker.isRetiring else { return }
        workers[allocation]?.stopDeadline = .now.advanced(by: .milliseconds(500))
        workers[allocation]?.isRetiring = true
        worker.cancelOperation()
        workers[allocation]?.waiter = nil
        worker.waiter?.resume()
    }

    private func waitForStoppedOperation(_ allocation: UUID) async throws {
        while let worker = workers[allocation], !worker.operationFinished {
            guard let deadline = worker.stopDeadline, ContinuousClock.now < deadline else {
                throw ScreenWorkerError.operationDidNotStop
            }
            await awaitOperationFinished(allocation, until: deadline)
        }
    }

    /// Wakes when the operation reports it finished, or at the deadline, whichever comes first.
    private func awaitOperationFinished(_ allocation: UUID, until deadline: ContinuousClock.Instant) async {
        let token = UUID()
        let timer = Task {
            try? await Task.sleep(until: deadline, clock: .continuous)
            self.wakeDrainWaiter(allocation, token)
        }
        await withCheckedContinuation { (waiter: CheckedContinuation<Void, Never>) in
            guard let worker = workers[allocation], !worker.operationFinished else { return waiter.resume() }
            workers[allocation]?.drainWaiters[token] = waiter
        }
        timer.cancel()
    }

    private func wakeDrainWaiter(_ allocation: UUID, _ token: UUID) {
        workers[allocation]?.drainWaiters.removeValue(forKey: token)?.resume()
    }

    private func completeRetirement(_ allocation: UUID) -> Task<Void, Error> {
        if let worker = workers[allocation], let completion = worker.completion, !worker.operationFinished {
            return completion
        }
        beginRetirement(allocation)
        let completion = Task {
            defer {
                self.workers[allocation] = nil
                self.wakeQueued()
            }
            try await self.waitForStoppedOperation(allocation)
        }
        workers[allocation]?.completion = completion
        return completion
    }

    private func stopWorkers() async throws {
        let completions = workers.keys.map { completeRetirement($0) }
        var firstFailure: Error?
        for completion in completions {
            if case .failure(let error) = await completion.result, firstFailure == nil {
                firstFailure = error
            }
        }
        if let firstFailure { throw firstFailure }
    }

    private func requireOutsideWorker() throws {
        guard ScreenWorkerContext.serviceID != serviceID else {
            throw ScreenWorkerError.maintenanceInsideWorker
        }
    }

    private func requireAvailable(_ resources: Set<BackgroundTaskResource>, excluding allocation: UUID) throws {
        for (id, worker) in workers where id != allocation {
            for requested in resources {
                for occupied in worker.resources where Self.conflicts(requested, occupied) {
                    throw ScreenWorkerError.resourceBusy
                }
            }
        }
    }

    private static func normalized(_ resources: Set<BackgroundTaskResource>) -> Set<BackgroundTaskResource> {
        Set(resources.map { resource in
            switch resource {
            case .application(let id): return .application(id.lowercased())
            case .workspace(let path):
                return .workspace(URL(fileURLWithPath: path).standardizedFileURL.resolvingSymlinksInPath().path)
            }
        })
    }

    private static func conflicts(_ left: BackgroundTaskResource, _ right: BackgroundTaskResource) -> Bool {
        if case .workspace(let leftPath) = left, case .workspace(let rightPath) = right {
            let leftComponents = URL(fileURLWithPath: leftPath).pathComponents
            let rightComponents = URL(fileURLWithPath: rightPath).pathComponents
            return leftComponents.starts(with: rightComponents) || rightComponents.starts(with: leftComponents)
        }
        return left == right
    }
}
