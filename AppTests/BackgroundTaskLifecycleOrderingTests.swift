#if DEBUG
import AppKit
import Foundation
import XCTest
import SwiftUI
import PerryBrain
import PerryCore
import PerryGuide
import PerryRuntimes
@testable import Perry

@MainActor
final class BackgroundTaskLifecycleOrderingTests: XCTestCase {
    func testQuitChecksFailedAcceptedWritesBeforeDiscardingInput() async throws {
        let directory = try makeTemporaryDirectory()
        let controller = AppController.testing(directory: directory)
        controller.subsystems.homeController.threadStore = nil
        let input = controller.subsystems.homeController.acceptInput("Keep this unsaved request")
        var asked = false
        controller.debugUnsavedQuitDecision = {
            asked = true
            XCTAssertEqual(controller.subsystems.homeController.homeModel.unsavedInputs.map(\.request.text), [input.request.text])
            XCTAssertTrue(controller.debugMaintenanceOwnerHeld)
            return false
        }
        XCTAssertEqual(controller.applicationShouldTerminate(NSApplication.shared), .terminateLater)
        let reopened = await waitUntil { asked && !controller.debugMaintenanceOwnerHeld }
        XCTAssertTrue(reopened)
        XCTAssertTrue(controller.subsystems.backgroundTasks.acceptsControls)
        XCTAssertEqual(controller.subsystems.homeController.homeModel.unsavedInputs.first?.request.id, input.request.id)
        XCTAssertTrue(NSApp.windows.contains { $0.identifier == SessionPanelPresenter.panelIdentifier })
        controller.subsystems.notchPresence.stop()
        controller.subsystems.homeController.closeHome()
    }

    func testNotificationCannotApproveNewRevisionBehindStaleTaskList() async throws {
        let directory = try makeTemporaryDirectory()
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let workspace = directory.appendingPathComponent("workspace", isDirectory: true)
        try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: true)
        let taskID = TaskID("stale-notification")
        let actions = try ["first", "second"].map { name in
            try ExecutableAction(
                id: ActionID(name), summary: "Create \(name).txt", approvalRequirement: .action,
                operation: .transform(
                    workspace: workspace,
                    command: .createUTF8File(path: "\(name).txt", contents: name)
                ),
                postcondition: .fileContents(name)
            )
        }
        let plan = try ExecutionPlan(
            taskID: taskID, goal: "Create two files", actions: actions, requestedScopes: [.workspaceWrite]
        )
        let queued = try await coordinator.enqueue(executablePlan: plan)
        let controller = AppController.testing(directory: directory) { $0.taskCoordinator = coordinator }
        await controller.subsystems.backgroundTasks.reloadRecords()
        let visible = try XCTUnwrap(controller.subsystems.backgroundTasks.records.first)
        XCTAssertEqual(visible.revision, queued.revision)
        XCTAssertEqual(visible.workspaceActionToApprove?.id, actions[0].id)

        let prepared = try await coordinator.approveWorkspaceAction(
            id: taskID, expectedRevision: queued.revision
        )
        _ = try await coordinator.executeWorkspaceAction(
            id: taskID, expectedRevision: prepared.revision,
            runtime: WorkspaceFileRuntime(baseURL: workspace)
        )
        let newerRecord = await coordinator.record(id: taskID)
        let newer = try XCTUnwrap(newerRecord)
        XCTAssertNotEqual(newer.revision, visible.revision)
        XCTAssertEqual(newer.workspaceActionToApprove?.id, actions[1].id)

        controller.subsystems.backgroundTasks.approve(
            taskID,
            expectedActionID: actions[0].id.rawValue,
            expectedRevision: visible.revision
        )
        let settled = await waitUntil {
            controller.subsystems.backgroundTasks.message(for: taskID) == "That approval request is no longer current"
        }
        XCTAssertTrue(settled)
        let retained = await coordinator.record(id: taskID)
        XCTAssertEqual(retained, newer)
        XCTAssertFalse(controller.subsystems.backgroundTasks.isRunning(taskID))
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: workspace.appendingPathComponent("second.txt").path
        ))
        let metadata = await controller.subsystems.backgroundTasks.debugMetadata(taskID)
        XCTAssertNil(metadata)
    }

    func testCancellationReportsPartialWorkWithoutRunningPreparedSecondAction() async throws {
        let directory = try makeTemporaryDirectory()
        let workspace = directory.appendingPathComponent("two-files", isDirectory: true)
        try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: false)
        let actions = try ["first", "second"].map { name in
            try ExecutableAction(
                id: ActionID(name), summary: "Create \(name).txt", approvalRequirement: .action,
                operation: .transform(workspace: workspace, command: .createUTF8File(path: "\(name).txt", contents: name)),
                postcondition: .fileContents(name)
            )
        }
        let plan = try PerryRuntimes.ExecutionPlan(taskID: "cancel-partial-app-task", goal: "Create two files", actions: actions, requestedScopes: [.workspaceWrite])
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: plan)
        let firstApproval = try await coordinator.approveWorkspaceAction(id: plan.taskID, expectedRevision: queued.revision)
        let partial = try await coordinator.executeWorkspaceAction(id: plan.taskID, expectedRevision: firstApproval.revision, runtime: WorkspaceFileRuntime(baseURL: workspace))
        _ = try await coordinator.approveWorkspaceAction(id: plan.taskID, expectedRevision: partial.revision)
        try await BackgroundTaskContextStore(storageDirectory: directory).save(BackgroundTaskMetadata(workspacePath: workspace.path), for: plan.taskID)
        let moved = directory.appendingPathComponent("moved-workspace", isDirectory: true)
        try FileManager.default.moveItem(at: workspace, to: moved)

        let controller = AppController.testing(directory: directory)
        await controller.subsystems.backgroundTasks.reloadRecords()
        controller.subsystems.backgroundTasks.cancel(plan.taskID)
        let reported = await waitUntil {
            let record = await controller.subsystems.backgroundTasks.debugRecord(plan.taskID)
            let metadata = await controller.subsystems.backgroundTasks.debugMetadata(plan.taskID)
            return (record?.isTerminal ?? true) && metadata == nil && !controller.subsystems.backgroundTasks.isRunning(plan.taskID)
        }
        XCTAssertTrue(reported)
        XCTAssertFalse(FileManager.default.fileExists(atPath: workspace.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: moved.appendingPathComponent("second.txt").path))
        XCTAssertEqual(try String(contentsOf: moved.appendingPathComponent("first.txt"), encoding: .utf8), "first")
        let history = await TranscriptStore(directory: directory).snapshot()
        XCTAssertEqual(history.count, 1)
        XCTAssertEqual(history.first?.id, plan.planID)
        XCTAssertEqual(history.first?.outcome, .stopped)
        XCTAssertEqual(history.first?.steps, [actions[0].summary])
    }

    func testUnsupportedTaskStoreSurfacesRecoveryErrorWithoutChangingData() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-future-store-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        addTeardownBlock { try TestTempDirectory.remove(directory) }
        let fileURL = directory.appendingPathComponent("tasks.json")
        let future = Data(#"{"version":9001,"tasks":[]}"#.utf8)
        try future.write(to: fileURL)
        let controller = AppController.testing(directory: directory)
        await controller.subsystems.backgroundTasks.reloadRecords()
        XCTAssertTrue(controller.sessionStatus.contains("9001"))
        XCTAssertTrue(controller.sessionStatus.contains("compatible Perry version"))
        XCTAssertNotNil(controller.subsystems.backgroundTasks.persistenceError)
        XCTAssertEqual(try Data(contentsOf: fileURL), future)
        XCTAssertTrue(controller.subsystems.backgroundTasks.records.isEmpty)
    }

    func testPauseInvalidatesQueuedColdResumeBeforeWorkerAdmission() async throws {
        let directory = try makeTemporaryDirectory()
        addTeardownBlock {
            try self.removeFixture(directory)
        }
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let controller = AppController.testing(directory: directory) { $0.taskCoordinator = coordinator }
        let id = TaskID("pause-invalidates-launch")
        let plan = try executablePlan(taskID: id, workspace: directory)
        let queued = try await coordinator.enqueue(executablePlan: plan)
        _ = try await coordinator.approveWorkspaceAction(id: id, expectedRevision: queued.revision)
        try await controller.subsystems.backgroundTasks.debugSaveMetadata(
            BackgroundTaskMetadata(targetWindowTitle: "queued"), for: id
        )
        await controller.subsystems.backgroundTasks.reloadRecords()

        let launchGate = AsyncGate()
        let probe = FixtureProbe()
        controller.subsystems.backgroundTasks.debugSetLaunchBarrier {
            await probe.markEntered()
            await launchGate.wait()
        }
        addTeardownBlock {
            await MainActor.run {
                controller.subsystems.backgroundTasks.debugSetLaunchBarrier(nil)
            }
            await launchGate.release()
            _ = await self.waitUntil {
                !controller.subsystems.backgroundTasks.isRunning(id)
            }
        }

        controller.subsystems.backgroundTasks.resume(id)
        let launchEntered = await waitUntil {
            let snapshot = await probe.snapshot()
            return snapshot.entered
        }
        XCTAssertTrue(launchEntered)
        controller.subsystems.backgroundTasks.pause(id)
        let paused = await waitUntil {
            let current = await controller.subsystems.backgroundTasks.debugRecord(id)
            return current?.state == .paused && current?.intent == .pause
        }
        XCTAssertTrue(paused)

        await launchGate.release()
        let launchStopped = await waitUntil {
            !controller.subsystems.backgroundTasks.isRunning(id)
        }
        XCTAssertTrue(launchStopped)
        let finalRecord = await controller.subsystems.backgroundTasks.debugRecord(id)
        XCTAssertEqual(finalRecord?.state, .paused)
        XCTAssertEqual(finalRecord?.intent, .pause)
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: directory.appendingPathComponent("fixture.txt").path
        ))
    }

    func testPausedAgentTaskStaysPausedUntilResumed() async throws {
        let directory = try makeTemporaryDirectory()
        var starts = 0
        let agents = AgentCoordinator(provider: { _ in
            starts += 1
            try await Task.sleep(for: .seconds(60))
            throw CancellationError()
        }, host: PerryToolHost(executors: []), threads: ThreadStore(directory: directory.appendingPathComponent("Threads")),
           consent: ToolConsentStore(directory: nil))
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let tasks = BackgroundTaskController(
            workers: ScreenWorkerService(), coordinator: coordinator, runner: ResumableTaskRunner(coordinator: coordinator, notifier: SilentNotifier()),
            contextStore: BackgroundTaskContextStore(storageDirectory: directory), transcriptStore: TranscriptStore(directory: directory),
            notifier: SilentNotifier(), agentCoordinator: agents, storageDirectory: { directory }, hooks: .init()
        )
        let id = try await coordinator.enqueue(agentPlan: AgentTaskPlan(goal: "Sort the receipts", threadID: UUID())).id
        await tasks.recoverInterruptedAndStartQueued()
        let started = await waitUntil { starts == 1 }
        XCTAssertTrue(started)

        tasks.pause(id)
        let ended = await waitUntil { !tasks.isRunning(id) }
        XCTAssertTrue(ended)
        await tasks.recoverInterruptedAndStartQueued()
        try await Task.sleep(for: .milliseconds(50))
        let paused = await coordinator.record(id: id)
        XCTAssertEqual(paused?.state, .paused)
        XCTAssertEqual(starts, 1)

        tasks.resume(id)
        let resumed = await waitUntil { starts == 2 }
        XCTAssertTrue(resumed)
        let running = await coordinator.record(id: id)
        XCTAssertEqual(running?.state, .running)

        tasks.pause(id)
        tasks.resume(id)
        let resumedWhilePausing = await waitUntil { starts == 3 }
        XCTAssertTrue(resumedWhilePausing)
        tasks.pause(id)
        _ = await waitUntil { !tasks.isRunning(id) }
    }

    func testErasureOwnerRejectsConcurrentQuitWithoutReopeningControls() async throws {
        let directory = try makeTemporaryDirectory()
        addTeardownBlock {
            try self.removeFixture(directory)
        }
        let controller = AppController.testing(directory: directory)
        let gate = AsyncGate()
        let probe = FixtureProbe()
        controller.debugSetMaintenanceFixture(skipEraseConfirmation: true) {
            await probe.markEntered()
            await gate.wait()
            throw FixtureError.release
        }
        addTeardownBlock {
            await gate.release()
            _ = await self.waitUntil {
                !controller.debugMaintenanceOwnerHeld
                    && controller.subsystems.backgroundTasks.acceptsControls
            }
            await MainActor.run {
                controller.debugSetMaintenanceFixture(skipEraseConfirmation: false, barrier: nil)
            }
        }

        controller.debugInvokeWipeDataAction()
        let eraseEntered = await waitUntil {
            let snapshot = await probe.snapshot()
            return snapshot.entered
        }
        XCTAssertTrue(eraseEntered)
        XCTAssertTrue(controller.debugMaintenanceOwnerHeld)
        XCTAssertFalse(controller.subsystems.backgroundTasks.acceptsControls)
        let blockedInput = controller.subsystems.homeController.acceptInput("Do not save during erasure")
        do { try await blockedInput.saved.value; XCTFail("Maintenance accepted new input") }
        catch is CancellationError {}
        var blockedRun: AgentFinish?
        for await event in controller.subsystems.agentCoordinator.run(threadID: UUID(), goal: "Do not execute during erasure") {
            if case .finished(let finish) = event { blockedRun = finish }
        }
        guard case .failed = blockedRun else { return XCTFail("Maintenance accepted a new run") }

        let reply = controller.applicationShouldTerminate(NSApplication.shared)
        XCTAssertEqual(reply, .terminateLater)
        XCTAssertEqual(controller.sessionStatus, "I’m finishing a data erase.")
        XCTAssertFalse(controller.subsystems.backgroundTasks.acceptsControls)

        await gate.release()
        let recovered = await waitUntil {
            !controller.debugMaintenanceOwnerHeld
                && controller.subsystems.backgroundTasks.acceptsControls
        }
        XCTAssertTrue(recovered)
        let reopened = controller.subsystems.homeController.acceptInput("Keep this after maintenance failed")
        try await reopened.saved.value
        let saved = await controller.subsystems.homeController.threadStore?.thread(id: reopened.threadID)
        XCTAssertEqual(saved?.waitingInputs?.first?.text, "Keep this after maintenance failed")
    }

    private func executablePlan(taskID: TaskID, workspace: URL) throws -> ExecutionPlan {
        let action = try ExecutableAction(
            id: ActionID("fixture-step"),
            summary: "Create fixture.txt",
            approvalRequirement: .action,
            operation: .transform(
                workspace: workspace,
                command: .createUTF8File(path: "fixture.txt", contents: "fixture")
            ),
            postcondition: .fileContents("fixture")
        )
        return try ExecutionPlan(
            taskID: taskID,
            goal: "fixture background task",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }

    private func waitUntil(
        timeout: Duration = .seconds(2),
        condition: @escaping @MainActor () async -> Bool
    ) async -> Bool {
        let deadline = ContinuousClock.now.advanced(by: timeout)
        while ContinuousClock.now < deadline {
            if await condition() { return true }
            do {
                try await Task.sleep(
                    until: min(deadline, ContinuousClock.now.advanced(by: .milliseconds(5))),
                    clock: .continuous
                )
            } catch {
                return false
            }
        }
        return await condition()
    }

    private func removeFixture(_ directory: URL) throws {
        guard FileManager.default.fileExists(atPath: directory.path) else { return }
        try TestTempDirectory.remove(directory)
    }
}

private struct SilentNotifier: AppNotificationClient {
    func configure(
        onApprove: @escaping @MainActor @Sendable (TaskID, String, UUID) -> Void,
        onDeny: @escaping @MainActor @Sendable (TaskID, UUID) -> Void,
        onOpen: @escaping @MainActor @Sendable () -> Void
    ) {}
    func requestAuthorization() async -> Bool { true }
    func deliver(_ notification: TaskNotification) async {}
}

private actor AsyncGate {
    private var waiter: CheckedContinuation<Void, Never>?
    private var released = false

    func wait() async {
        if released { return }
        await withCheckedContinuation { continuation in
            if released {
                continuation.resume()
            } else {
                waiter = continuation
            }
        }
    }

    func release() {
        released = true
        waiter?.resume()
        waiter = nil
    }
}

private actor FixtureProbe {
    private var entered = false
    private var finished = false
    private var failure: String?

    func markEntered() {
        entered = true
    }

    func markFinished() {
        finished = true
    }

    func snapshot() -> (entered: Bool, finished: Bool, failure: String?) {
        (entered, finished, failure)
    }
}

private enum FixtureError: Error {
    case release
}

#endif
