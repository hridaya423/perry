import Foundation
import XCTest
import PerryCore
import PerryRuntimes
@testable import PerryGuide

final class WorkspaceTaskRunnerTests: XCTestCase {
    private var directory: URL!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-workspace-report-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    }

    override func tearDownWithError() throws {
        if let directory { try FileManager.default.removeItem(at: directory) }
    }

    func testUnapprovedRecordCreatesNeitherFileNorHistory() async throws {
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: plan())
        let history = TranscriptStore(directory: directory)
        let runner = ResumableTaskRunner(coordinator: coordinator, notifier: Notifications())
        do {
            _ = try await runner.runWorkspaceTask(record: queued, runtime: WorkspaceFileRuntime(baseURL: directory), history: history, startedAt: Date())
            XCTFail("An unapproved record executed")
        } catch TaskCoordinatorError.invalidTransition {
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: output.path))
        let entries = await history.snapshot()
        XCTAssertTrue(entries.isEmpty)
    }

    func testDiscardCannotRemoveVerifiedWorkAwaitingHistory() async throws {
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: plan())
        let approved = try await coordinator.approveWorkspaceAction(id: queued.id, expectedRevision: queued.revision)
        _ = try await coordinator.executeWorkspaceAction(id: queued.id, expectedRevision: approved.revision, runtime: WorkspaceFileRuntime(baseURL: directory))
        let runner = ResumableTaskRunner(coordinator: coordinator, notifier: Notifications())
        do {
            try await runner.discard(id: queued.id)
            XCTFail("Verified work was discarded without history")
        } catch TaskCoordinatorError.invalidTransition {
        }
        let retained = await coordinator.record(id: queued.id)
        XCTAssertEqual(retained?.workspaceJournal?.completed.count, 1)
        XCTAssertNil(retained?.workspaceJournal?.current)
        XCTAssertEqual(try String(contentsOf: output, encoding: .utf8), "report")
    }

    func testFirstActionSurvivesRelaunchAndSecondRequiresItsOwnApproval() async throws {
        let executionPlan = try twoActionPlan()
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: executionPlan)
        let approved = try await coordinator.approveWorkspaceAction(id: queued.id, expectedRevision: queued.revision)
        let notifications = Notifications()
        let history = TranscriptStore(directory: directory)
        let runner = ResumableTaskRunner(coordinator: coordinator, notifier: notifications)
        let progress = try await runner.runWorkspaceTask(record: approved, runtime: WorkspaceFileRuntime(baseURL: directory), history: history, startedAt: Date())
        guard case .awaitingApproval(let partial) = progress else { return XCTFail("Partial plan was reported as finished") }
        XCTAssertEqual(partial.workspaceJournal?.completed.count, 1)
        XCTAssertEqual(partial.workspaceActionToApprove?.id, executionPlan.actions[1].id)
        XCTAssertFalse(partial.canStartAutomatically)
        XCTAssertEqual(try String(contentsOf: output, encoding: .utf8), "report")
        XCTAssertFalse(FileManager.default.fileExists(atPath: secondOutput.path))
        let initialHistory = await history.snapshot()
        XCTAssertTrue(initialHistory.isEmpty)
        let prompts = await notifications.values
        XCTAssertEqual(prompts.map(\.kind), [.needsConfirmation])
        XCTAssertEqual(prompts.first?.actionID, executionPlan.actions[1].id.rawValue)
        XCTAssertEqual(prompts.first?.taskRevision, partial.revision)

        let restored = TaskCoordinator(storageDirectory: directory)
        let loaded = await restored.record(id: queued.id)
        let retained = try XCTUnwrap(loaded)
        XCTAssertEqual(retained.workspaceJournal?.completed.first?.attempt.id, partial.workspaceJournal?.completed.first?.attempt.id)
        let restarted = ResumableTaskRunner(coordinator: restored, notifier: notifications)
        do {
            _ = try await restarted.runWorkspaceTask(record: retained, runtime: WorkspaceFileRuntime(baseURL: directory), history: history, startedAt: Date())
            XCTFail("Second action ran without fresh approval")
        } catch TaskCoordinatorError.invalidTransition {
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: secondOutput.path))
        let secondApproval = try await restored.approveWorkspaceAction(id: queued.id, expectedRevision: retained.revision)
        let finished = try await restarted.runWorkspaceTask(record: secondApproval, runtime: WorkspaceFileRuntime(baseURL: directory), history: history, startedAt: Date())
        guard case .reported(let outcome) = finished else { return XCTFail("Full plan did not report") }
        XCTAssertEqual(outcome, .completed(stepsRun: 2))
        XCTAssertEqual(try String(contentsOf: secondOutput, encoding: .utf8), "second")
        let remaining = await restored.records()
        let entries = await TranscriptStore(directory: directory).snapshot()
        XCTAssertEqual(remaining.map(\.state), [.completed])
        XCTAssertEqual(remaining.first?.workspaceJournal?.completed.count, 2)
        XCTAssertEqual(entries.count, 1)
        XCTAssertEqual(entries.first?.steps, executionPlan.actions.map(\.summary))
        XCTAssertEqual(entries.first?.outcome, .completed)
    }

    private var output: URL { directory.appendingPathComponent("report.txt") }
    private var secondOutput: URL { directory.appendingPathComponent("second.txt") }

    private func twoActionPlan() throws -> PerryRuntimes.ExecutionPlan {
        let first = try plan().actions[0]
        let second = try ExecutableAction(id: "write-second", summary: "Create second.txt", approvalRequirement: .action, operation: .transform(workspace: directory, command: .createUTF8File(path: "second.txt", contents: "second")), postcondition: .fileContents("second"))
        return try PerryRuntimes.ExecutionPlan(taskID: "task", goal: "Create two files", actions: [first, second], requestedScopes: [.workspaceWrite])
    }

    private func plan() throws -> PerryRuntimes.ExecutionPlan {
        let action = try ExecutableAction(id: "write", summary: "Create report.txt", approvalRequirement: .action, operation: .transform(workspace: directory, command: .createUTF8File(path: "report.txt", contents: "report")), postcondition: .fileContents("report"))
        return try PerryRuntimes.ExecutionPlan(taskID: "task", goal: "Create report", actions: [action], requestedScopes: [.workspaceWrite])
    }

    private actor Notifications: Notifying {
        var values: [TaskNotification] = []
        func deliver(_ notification: TaskNotification) { values.append(notification) }
    }
}
