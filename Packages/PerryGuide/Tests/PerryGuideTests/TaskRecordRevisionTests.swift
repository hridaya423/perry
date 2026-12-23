import Foundation
import XCTest
import PerryCore
import PerryRuntimes
@testable import PerryGuide

final class TaskRecordRevisionTests: XCTestCase {
    func testReusedTaskIDDoesNotAcceptAnOldLaunchRequest() async throws {
        let coordinator = TaskCoordinator()
        let original = try await coordinator.enqueue(executablePlan: makePlan(taskID: "same-id"))
        _ = try await coordinator.cancel(id: original.id)
        let replacement = try await coordinator.enqueue(executablePlan: makePlan(taskID: "same-id"))

        XCTAssertNotEqual(original.revision, replacement.revision)
        do {
            _ = try await coordinator.approveWorkspaceAction(id: original.id, expectedRevision: original.revision)
            XCTFail("A stale revision must not approve a replaced task")
        } catch TaskCoordinatorError.invalidTransition {
        }
        let retained = await coordinator.record(id: original.id)
        XCTAssertEqual(retained?.revision, replacement.revision)
        XCTAssertEqual(retained?.state, .queued)
    }

    private func makePlan(taskID: String) throws -> PerryRuntimes.ExecutionPlan {
        let workspace = FileManager.default.temporaryDirectory
        let action = try ExecutableAction(
            id: ActionID("write"),
            summary: "Write report",
            approvalRequirement: .action,
            operation: .transform(
                workspace: workspace,
                command: .createUTF8File(path: "report.txt", contents: "original")
            ),
            postcondition: .fileContents("original")
        )
        return try PerryRuntimes.ExecutionPlan(
            taskID: TaskID(taskID),
            goal: "Write the original report",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }
}
