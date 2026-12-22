import AppKit
import Foundation
import PerryGuide
import PerryRuntimes

enum ScreenWorkerScope: Hashable, Sendable {
    case background, foreground, guide, dictation, health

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

    func capture(target: ScreenTargetHint?, purpose: WindowCapturePurpose = .interactive) async throws -> ScreenCapturedWindow {
        try await service.capture(target: target, purpose: purpose, allocation: allocation)
    }

    func execute(_ action: ComputerAction) async throws -> StepResult {
        try await service.execute(action, allocation: allocation)
    }

    func insertText(_ text: String, target: ScreenTargetHint) async throws -> ScreenWindowTarget {
        try await service.insertText(text, target: target, allocation: allocation)
    }

    func probeTarget(_ target: ScreenTargetHint?) async throws -> ScreenWindowTarget {
        try await service.probeTarget(target, allocation: allocation)
    }

    /// Starts the driver process for this worker without capturing, listing windows or checking permissions.
    /// Safe to race a real operation and to cancel; failures are left for that operation to report.
    /// With a `target` that names a process and bundle, also starts the live driver for it so its launch overlaps
    /// the model wait. That driver captures nothing until `liveObserve` asks.
    func prewarmDriver(target: ScreenTargetHint? = nil) async {
        await service.prewarmDriver(target: target, allocation: allocation)
    }

    func claimResources(_ resources: Set<BackgroundTaskResource>) async throws {
        try await service.claim(resources, allocation: allocation)
    }

    func liveAvailability() async -> ScreenLiveAvailability {
        await service.liveAvailability(allocation: allocation)
    }

    func liveObserve(target: ScreenTargetHint?) async throws -> ScreenLiveObservation {
        try await service.liveObserve(target: target, allocation: allocation)
    }

    func liveAct(_ actions: [ScreenLiveAction], on view: ScreenLiveViewToken, settle: ScreenLiveSettle? = nil) async throws -> ScreenLiveTurn {
        try await service.liveAct(actions, on: view, settle: settle, allocation: allocation)
    }

    func liveStop() async {
        await service.liveStop(allocation: allocation)
    }

    func armReaction(_ plan: PerryReactionPlan) async throws -> PerryReactionSession {
        try await service.armReaction(plan, allocation: allocation)
    }

    func retire() async throws {
        try await service.retire(allocation)
    }
}

private enum ScreenWorkerContext {
    @TaskLocal static var serviceID: UUID?
}

actor ScreenWorkerService {
    private enum Admission { case accepting, maintenance, blocked, closed }

    private struct Worker {
        let scope: ScreenWorkerScope
        var discovery: Task<CuaDriverConfiguration?, Never>?
        var client: CuaDriverClient?
        var live: CuaLiveController?
        var resources: Set<BackgroundTaskResource>
        var cancelOperation: @Sendable () -> Void = {}
        var operationFinished = false
        var waiter: CheckedContinuation<Void, Never>?
        var retirement: Task<Void, Error>?
        var completion: Task<Void, Error>?
        var failure: Error?
        var stopDeadline: ContinuousClock.Instant?
        var droppedActions = 0
        var reaction = ReactionSlot.none
        var activeMutations = 0
        var liveMutated = false
        var drainWaiters: [UUID: CheckedContinuation<Void, Never>] = [:]
    }

    private enum ReactionSlot {
        case none
        case arming(UUID)
        case armed(PerryReactionSession)
    }

    private let serviceID = UUID()
    private let configurationSource: ConfigurationSource
    private let liveConfiguration: CuaLiveConfiguration
    private let liveLauncher: CuaLiveController.Launcher?
    private var admission = Admission.accepting
    private var workers: [UUID: Worker] = [:]
    private var maintenanceCompletion: Task<Void, Never>?
    private var healthCheck: Task<ScreenDriverHealth, Never>?

    private enum ConfigurationSource {
        case discover
        case resolved(CuaDriverConfiguration?)
    }

    init(liveConfiguration: CuaLiveConfiguration = .fromEnvironment()) {
        configurationSource = .discover
        self.liveConfiguration = liveConfiguration
        liveLauncher = nil
    }

    init(
        configuration: CuaDriverConfiguration?,
        liveConfiguration: CuaLiveConfiguration = .fromEnvironment(),
        liveLauncher: CuaLiveController.Launcher? = nil
    ) {
        configurationSource = .resolved(configuration)
        self.liveConfiguration = liveConfiguration
        self.liveLauncher = liveLauncher
    }

    private func makeLive(scope: ScreenWorkerScope, driver: CuaDriverConfiguration?) -> CuaLiveController? {
        guard scope == .foreground || scope == .background, liveConfiguration.mode == .auto else { return nil }
        if let liveLauncher {
            return CuaLiveController(configuration: liveConfiguration, driverURL: nil, launcher: liveLauncher)
        }
        guard let driver else { return nil }
        return CuaLiveController(
            configuration: liveConfiguration,
            driverURL: driver.executableURL,
            launcher: CuaLiveLauncher.make(driver: driver, supportDirectory: AppController.supportDirectory)
        )
    }

    func withWorker<Value: Sendable>(
        scope: ScreenWorkerScope,
        resources: Set<BackgroundTaskResource>,
        operation: @escaping @Sendable (ScreenWorkerHandle) async throws -> Value
    ) async throws -> Value {
        try Task.checkCancellation()
        guard admission == .accepting else { throw ScreenWorkerError.admissionClosed }
        guard workers.values.filter({ $0.scope == scope }).count < scope.capacity else {
            throw ScreenWorkerError.capacityReached
        }
        let allocation = UUID()
        let resources = Self.normalized(resources)
        try requireAvailable(resources, excluding: allocation)
        workers[allocation] = Worker(scope: scope, resources: resources)
        if scope == .foreground, case .discover = configurationSource {
            workers[allocation]?.discovery = Self.startDiscovery()
        }
        let handle = ScreenWorkerHandle(service: self, allocation: allocation)
        let serviceID = serviceID
        let task = Task {
            let result: Result<Value, Error>
            do {
                let value = try await ScreenWorkerContext.$serviceID.withValue(serviceID) {
                    try Task.checkCancellation()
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
            let failure = workers[allocation]?.failure
            try await completeRetirement(allocation).value
            try Task.checkCancellation()
            do { return try await task.value } catch is CancellationError {
                throw failure ?? CancellationError()
            }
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
        try await stopWorkers()
        await maintenanceCompletion?.value
    }

    func reloadConfiguration() async throws {
        try await withWorkersStopped {}
    }

    /// One check serves every caller that arrives while it runs. A second `.health` worker would be
    /// refused for capacity and reported as a driver failure.
    func health() async -> ScreenDriverHealth {
        if let healthCheck { return await healthCheck.value }
        let check = Task {
            let health = await self.performHealthCheck()
            self.healthCheck = nil
            return health
        }
        healthCheck = check
        return await check.value
    }

    private func performHealthCheck() async -> ScreenDriverHealth {
        do {
            return try await withWorker(scope: .health, resources: []) { handle in
                let client = try await self.client(for: handle.allocation)
                return await client.health()
            }
        } catch {
            return ScreenDriverHealth(ready: false, summary: "Screen control isn’t responding. Try again.")
        }
    }

    fileprivate func claim(_ resources: Set<BackgroundTaskResource>, allocation: UUID) throws {
        try Task.checkCancellation()
        _ = try activeWorker(allocation)
        let resources = Self.normalized(resources)
        try requireAvailable(resources, excluding: allocation)
        workers[allocation]?.resources.formUnion(resources)
    }

    private static let maxReadRetries = 3

    private func retryingRead<Value>(
        _ allocation: UUID,
        _ read: (CuaDriverClient) async throws -> Value
    ) async throws -> Value {
        var retriesLeft = Self.maxReadRetries
        while true {
            do {
                return try await read(client(for: allocation))
            } catch let error as ScreenDriverError where error.isRespawnableReadFailure && retriesLeft > 0 {
                retriesLeft -= 1
            } catch {
                // Retiring the worker cancels the whole task, and a look that failed has changed nothing.
                if error is CancellationError || error as? ScreenDriverError == .terminationUnconfirmed { beginRetirement(allocation, because: error) }
                throw error
            }
        }
    }

    fileprivate func capture(target hint: ScreenTargetHint?, purpose: WindowCapturePurpose, allocation: UUID) async throws -> ScreenCapturedWindow {
        try await retryingRead(allocation) { client in
            let sessionID = allocation.uuidString
            PerfMark.mark("guide.resolve.begin")
            let target = try await client.resolveTarget(hint, sessionID: sessionID)
            PerfMark.mark("guide.resolve.end")
            try self.claim([.application(target.bundleID)], allocation: allocation)
            PerfMark.mark("guide.state.begin")
            defer { PerfMark.mark("guide.state.end") }
            return try await client.capture(resolvedTarget: target, sessionID: sessionID, purpose: purpose)
        }
    }

    fileprivate func prewarmDriver(target: ScreenTargetHint?, allocation: UUID) async {
        guard admission == .accepting, !Task.isCancelled,
              let client = try? await client(for: allocation), !Task.isCancelled else { return }
        if let target, let worker = workers[allocation], worker.retirement == nil { await worker.live?.prewarm(for: target) }
        await client.prewarm()
    }

    fileprivate func probeTarget(_ hint: ScreenTargetHint?, allocation: UUID) async throws -> ScreenWindowTarget {
        try await retryingRead(allocation) { client in
            try await client.resolveTarget(hint, sessionID: allocation.uuidString)
        }
    }

    fileprivate func insertText(_ text: String, target hint: ScreenTargetHint, allocation: UUID) async throws -> ScreenWindowTarget {
        do {
            let client = try await client(for: allocation)
            try beginMutation(allocation)
            defer { endMutation(allocation) }
            let sessionID = allocation.uuidString
            let target = try await client.resolveTarget(hint, sessionID: sessionID, forInsertion: true)
            try claim([.application(target.bundleID)], allocation: allocation)
            return try await client.insertText(text, resolvedTarget: target, sessionID: sessionID)
        } catch let error as ScreenDriverError where error.isTargetFact {
            throw error
        } catch {
            beginRetirement(allocation, because: error)
            throw error
        }
    }

    fileprivate func execute(_ action: ComputerAction, allocation: UUID) async throws -> StepResult {
        do {
            try Task.checkCancellation()
            let client = try await client(for: allocation)
            try beginMutation(allocation)
            defer { endMutation(allocation) }
            guard let target = await client.target(for: allocation.uuidString) else {
                throw ScreenDriverError.targetNotFound
            }
            try claim([.application(target.bundleID)], allocation: allocation)
            let result = try await client.execute(action, sessionID: allocation.uuidString)
            workers[allocation]?.droppedActions = 0
            return result
        } catch let error as ScreenDriverError where error.isTargetFact {
            throw error
        } catch let error as ScreenDriverError where error.isRespawnableReadFailure
            && (workers[allocation]?.droppedActions ?? Self.maxReadRetries) < Self.maxReadRetries {
            workers[allocation]?.droppedActions += 1
            throw ScreenDriverError.actionUnanswered
        } catch {
            beginRetirement(allocation, because: error)
            throw error
        }
    }

    fileprivate func liveAvailability(allocation: UUID) async -> ScreenLiveAvailability {
        guard (try? await client(for: allocation)) != nil else {
            return .unavailable("screen control ended")
        }
        guard let live = workers[allocation]?.live else { return .disabled }
        return await live.availability()
    }

    fileprivate func liveObserve(target hint: ScreenTargetHint?, allocation: UUID) async throws -> ScreenLiveObservation {
        try Task.checkCancellation()
        _ = try await client(for: allocation)
        guard let live = workers[allocation]?.live else { throw ScreenLiveError.disabled }
        try live.gate.requireOpen()
        await live.prewarm(for: hint)
        if let recent = await live.recentTarget(matching: hint) {
            do {
                return try await live.observe(target: recent, reused: true)
            } catch ScreenLiveError.staleView {
                try live.gate.requireOpen()
            }
        }
        let target = try await retryingRead(allocation) { client in
            try await client.resolveLiveTarget(hint, sessionID: allocation.uuidString)
        }
        try claim([.application(target.bundleID)], allocation: allocation)
        return try await live.observe(target: target)
    }

    fileprivate func liveAct(_ actions: [ScreenLiveAction], on view: ScreenLiveViewToken, settle: ScreenLiveSettle?, allocation: UUID) async throws -> ScreenLiveTurn {
        try Task.checkCancellation()
        _ = try await client(for: allocation)
        guard let live = workers[allocation]?.live else { throw ScreenLiveError.disabled }
        try beginMutation(allocation)
        defer { endMutation(allocation) }
        workers[allocation]?.liveMutated = true
        return try await live.act(actions, on: view, settle: settle)
    }

    private func beginMutation(_ allocation: UUID) throws {
        guard let worker = workers[allocation], worker.retirement == nil else { throw ScreenWorkerError.retired }
        guard case .none = worker.reaction else { throw ScreenWorkerError.resourceBusy }
        workers[allocation]?.activeMutations += 1
    }

    private func endMutation(_ allocation: UUID) {
        workers[allocation]?.activeMutations -= 1
    }

    fileprivate func armReaction(_ plan: PerryReactionPlan, allocation: UUID) async throws -> PerryReactionSession {
        try Task.checkCancellation()
        let worker = try activeWorker(allocation)
        guard worker.activeMutations == 0, !worker.liveMutated else {
            throw ScreenWorkerError.resourceBusy
        }
        guard let bundleID = NSRunningApplication(processIdentifier: plan.window.processID)?.bundleIdentifier else {
            throw PerryReactionError.windowOwnerMismatch
        }
        let previous: PerryReactionSession?
        switch worker.reaction {
        case .arming: throw ScreenWorkerError.resourceBusy
        case .armed(let session) where !session.isEnded: throw ScreenWorkerError.resourceBusy
        case .armed(let session): previous = session
        case .none: previous = nil
        }
        try claim([.application(bundleID)], allocation: allocation)
        let token = UUID()
        workers[allocation]?.reaction = .arming(token)
        func release() {
            if case .arming(let current)? = workers[allocation]?.reaction, current == token {
                workers[allocation]?.reaction = .none
            }
        }
        let session: PerryReactionSession
        do {
            if let previous { _ = await previous.finish() }
            session = try await PerryReactionEngine().arm(plan, inert: true)
        } catch {
            release()
            throw error
        }
        guard case .arming(let current)? = workers[allocation]?.reaction, current == token,
              workers[allocation]?.retirement == nil, !Task.isCancelled else {
            session.revoke(.workerRetired)
            _ = await session.finish()
            release()
            throw ScreenWorkerError.retired
        }
        workers[allocation]?.reaction = .armed(session)
        guard session.enable() else {
            _ = await session.finish()
            throw ScreenWorkerError.retired
        }
        return session
    }

    fileprivate func liveStop(allocation: UUID) async {
        var session: PerryReactionSession?
        if case .armed(let armed)? = workers[allocation]?.reaction { session = armed }
        if case .arming? = workers[allocation]?.reaction { workers[allocation]?.reaction = .none }
        session?.revoke(.userStop)
        workers[allocation]?.liveMutated = false
        _ = await session?.finish()
        await workers[allocation]?.live?.stop()
    }

    fileprivate func retire(_ allocation: UUID) async throws {
        guard workers[allocation] != nil else { throw ScreenWorkerError.retired }
        try await beginRetirement(allocation).value
    }

    private func activeWorker(_ allocation: UUID) throws -> Worker {
        guard let worker = workers[allocation], worker.retirement == nil else {
            throw ScreenWorkerError.retired
        }
        return worker
    }

    private func client(for allocation: UUID) async throws -> CuaDriverClient {
        let worker = try activeWorker(allocation)
        if let client = worker.client { return client }
        let configuration: CuaDriverConfiguration?
        switch configurationSource {
        case .resolved(let resolved):
            configuration = resolved
        case .discover:
            let discovery = worker.discovery ?? Self.startDiscovery()
            workers[allocation]?.discovery = discovery
            configuration = await discovery.value
            let current = try activeWorker(allocation)
            if let client = current.client { return client }
            workers[allocation]?.discovery = nil
        }
        try Task.checkCancellation()
        let client = CuaDriverClient(configuration: configuration, allowsRestart: true, allowsForegroundInput: worker.scope == .foreground)
        workers[allocation]?.client = client
        workers[allocation]?.live = makeLive(scope: worker.scope, driver: configuration)
        return client
    }

    private static func startDiscovery() -> Task<CuaDriverConfiguration?, Never> {
        Task.detached(priority: .userInitiated) {
            CuaDriverConfiguration.discoverWithInstalledApps()
        }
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
        guard let worker = workers[allocation], !worker.operationFinished, worker.retirement == nil else { return }
        await withCheckedContinuation { workers[allocation]?.waiter = $0 }
    }

    @discardableResult
    private func beginRetirement(_ allocation: UUID, because failure: Error? = nil) -> Task<Void, Error> {
        guard let worker = workers[allocation] else { return Task {} }
        if let retirement = worker.retirement { return retirement }
        if !(failure is CancellationError) { workers[allocation]?.failure = failure }
        if case .armed(let session) = worker.reaction { session.revoke(.workerRetired) }
        worker.live?.gate.close()
        let armedReaction: PerryReactionSession?
        if case .armed(let session) = worker.reaction { armedReaction = session } else { armedReaction = nil }
        let retirement = Task {
            async let reactionFinished = armedReaction?.finish()
            async let liveStopped: Void? = worker.live?.stop()
            _ = await worker.discovery?.value
            do {
                try await worker.client?.retire()
            } catch {
                _ = await liveStopped
                _ = await reactionFinished
                throw error
            }
            _ = await liveStopped
            _ = await reactionFinished
        }
        workers[allocation]?.stopDeadline = .now.advanced(by: .milliseconds(500))
        workers[allocation]?.retirement = retirement
        worker.cancelOperation()
        workers[allocation]?.waiter = nil
        worker.waiter?.resume()
        return retirement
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
        let retirement = beginRetirement(allocation)
        let completion = Task {
            defer { self.workers[allocation] = nil }
            let retired = await retirement.result
            try await self.waitForStoppedOperation(allocation)
            if case .failure(let error) = retired, error as? ScreenDriverError != .terminationUnconfirmed {
                throw error
            }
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
            case .integration(let id): return .integration(id.lowercased())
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
