import Foundation
import XCTest
@testable import Perry
import PerryGuide
import PerryCore
import PerryRuntimes

@MainActor
final class BackgroundTaskRecoveryNoticeTests: XCTestCase {
    func testRestoredBackupTakesPrecedenceOverPreparedApprovalAndLiveFlag() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        addTeardownBlock { try TestTempDirectory.remove(directory) }
        let fileURL = directory.appendingPathComponent("tasks.json")
        let coordinator = TaskCoordinator(fileURL: fileURL)
        let queued = try await coordinator.enqueue(
            executablePlan: try executablePlan(taskID: "restored", workspace: directory)
        )
        _ = try await coordinator.approveWorkspaceAction(id: "restored", expectedRevision: queued.revision)
        _ = try await coordinator.pause(id: "restored")
        try Data("corrupt-primary".utf8).write(to: fileURL)
        let restored = TaskCoordinator(fileURL: fileURL)
        let record = await restored.record(id: "restored")
        let pending = try XCTUnwrap(record)
        XCTAssertEqual(pending.recoveryDisposition, .restoredBackup)
        XCTAssertEqual(
            BackgroundTaskRecoveryNotice(record: pending, isRunning: false), .restoredBackup
        )
        XCTAssertEqual(
            BackgroundTaskRecoveryNotice(record: pending, isRunning: true), .restoredBackup
        )
        XCTAssertEqual(
            BackgroundTaskLaunchGate.blocker(record: pending),
            BackgroundTaskRecoveryNotice.restoredBackup.message
        )
    }

    func testLaunchPolicyRejectsCancelledTasks() async throws {
        let directory = try makeTemporaryDirectory()
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(
            executablePlan: try executablePlan(taskID: "cancelled", workspace: directory)
        )
        let cancelled = try await coordinator.requestCancellation(
            id: "cancelled", expectedRevision: queued.revision
        )
        XCTAssertNotNil(BackgroundTaskLaunchGate.blocker(record: cancelled))
    }

    private func executablePlan(taskID: TaskID, workspace: URL) throws -> ExecutionPlan {
        let action = try ExecutableAction(
            id: ActionID("create"),
            summary: "Create result.txt",
            approvalRequirement: .action,
            operation: .transform(
                workspace: workspace,
                command: .createUTF8File(path: "result.txt", contents: "done")
            ),
            postcondition: .fileContents("done")
        )
        return try ExecutionPlan(
            taskID: taskID,
            goal: "Create the result file",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }
}
