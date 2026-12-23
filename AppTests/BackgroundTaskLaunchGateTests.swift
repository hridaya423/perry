import XCTest
@testable import Perry
import PerryGuide
import PerryRuntimes

@MainActor
final class BackgroundTaskLaunchGateTests: XCTestCase {
    func testTypedTaskRequiresApprovalBeforeLaunch() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-typed-launch-\(UUID())")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        addTeardownBlock { try TestTempDirectory.remove(directory) }
        let plan = try workspaceFilePlan(goal: #"create file "report.txt" with "report""#, workspace: directory, taskID: "task")
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: plan)
        XCTAssertNotNil(queued.workspaceActionToApprove)
        XCTAssertNotNil(BackgroundTaskLaunchGate.blocker(record: queued))
        let prepared = try await coordinator.approveWorkspaceAction(id: queued.id, expectedRevision: queued.revision)
        XCTAssertNil(prepared.workspaceActionToApprove)
        XCTAssertNil(BackgroundTaskLaunchGate.blocker(record: prepared))
        _ = try await coordinator.requestCancellation(id: queued.id)
        let loaded = await coordinator.record(id: queued.id)
        let cancelled = try XCTUnwrap(loaded)
        XCTAssertNotNil(BackgroundTaskLaunchGate.blocker(record: cancelled))
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("report.txt").path))
    }

    func testOnlyOneLaunchCanReserveATask() {
        let gate = BackgroundTaskLaunchGate()
        let taskID = TaskID("task")

        XCTAssertNotNil(gate.acquire(for: taskID))
        XCTAssertNil(gate.acquire(for: taskID))
    }

    func testCancelledLaunchCannotBecomeCurrentAgain() throws {
        let gate = BackgroundTaskLaunchGate()
        let taskID = TaskID("task")
        let oldLease = try XCTUnwrap(gate.acquire(for: taskID))

        gate.cancel(taskID)
        let replacement = try XCTUnwrap(gate.acquire(for: taskID))

        XCTAssertFalse(gate.contains(oldLease))
        XCTAssertTrue(gate.contains(replacement))
    }
}
