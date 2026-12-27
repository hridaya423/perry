import XCTest
@testable import PerryGuide
import PerryCore
import PerryRuntimes

final class TaskCoordinatorTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-task-coordinator-tests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        if let directory {
            try? FileManager.default.removeItem(at: directory)
        }
        directory = nil
        super.tearDown()
    }

    func testCorruptPrimaryRestoresTheLastValidTaskBackup() async throws {
        let fileURL = directory.appendingPathComponent("tasks.json")
        let backupURL = fileURL.appendingPathExtension("backup")
        let id = TaskID("recover-from-backup")
        let coordinator = TaskCoordinator(fileURL: fileURL)
        let queued = try await coordinator.enqueue(executablePlan: makePlan(taskID: id))
        _ = try await coordinator.approveWorkspaceAction(id: id, expectedRevision: queued.revision)
        let backupData = try Data(contentsOf: backupURL)
        let corruptData = Data("truncated-primary".utf8)
        try corruptData.write(to: fileURL)

        let recovered = TaskCoordinator(fileURL: fileURL)

        let records = await recovered.records()
        XCTAssertEqual(records.map(\.id), [id])
        XCTAssertEqual(records.first?.recoveryDisposition, .restoredBackup)
        XCTAssertEqual(try Data(contentsOf: backupURL), backupData)
        guard case .recoveredCorruptFile(_, let quarantinePath, _) = await recovered.lastPersistenceError else {
            return XCTFail("expected primary corruption to remain visible")
        }
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: quarantinePath)), corruptData)
    }

    func testADamagedTaskFileNeitherStopsSavingNorReplacesAGoodBackup() async throws {
        let damaged = Data("truncated".utf8)
        for (primaryDamaged, backupDamaged) in [(false, true), (true, false), (true, true)] {
            let folder = directory.appendingPathComponent("\(primaryDamaged)-\(backupDamaged)")
            let fileURL = folder.appendingPathComponent("tasks.json")
            let backupURL = fileURL.appendingPathExtension("backup")
            let coordinator = TaskCoordinator(fileURL: fileURL)
            _ = try await coordinator.enqueue(executablePlan: makePlan(taskID: "first"))
            _ = try await coordinator.enqueue(executablePlan: makePlan(taskID: "second"))
            let primary = try Data(contentsOf: fileURL)
            let backup = try Data(contentsOf: backupURL)
            if primaryDamaged { try damaged.write(to: fileURL) }
            if backupDamaged { try damaged.write(to: backupURL) }

            _ = try await coordinator.enqueue(executablePlan: makePlan(taskID: "third"))

            let saved = await TaskCoordinator(fileURL: fileURL).records().map(\.id.rawValue)
            XCTAssertEqual(saved.sorted(), ["first", "second", "third"])
            XCTAssertEqual(try Data(contentsOf: backupURL), primaryDamaged ? (backupDamaged ? damaged : backup) : primary)
            let kept = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
                .filter { $0.lastPathComponent.contains(".corrupt-") }
            XCTAssertEqual(try kept.map { try Data(contentsOf: $0) }, [damaged])
        }
    }

    func testRestoredBackupRejectsExecutionUntilExplicitReconciliation() async throws {
        let fileURL = directory.appendingPathComponent("tasks.json")
        let id = TaskID("stale-approval")
        let coordinator = TaskCoordinator(fileURL: fileURL)
        let queued = try await coordinator.enqueue(executablePlan: makePlan(taskID: id))
        let approved = try await coordinator.approveWorkspaceAction(id: id, expectedRevision: queued.revision)
        _ = try await coordinator.pause(id: id, expectedRevision: approved.revision)
        try Data("lost-approved-dispatch".utf8).write(to: fileURL)
        let restored = TaskCoordinator(fileURL: fileURL)
        let restoredRecord = await restored.record(id: id)
        let revision = try XCTUnwrap(restoredRecord?.revision)
        XCTAssertEqual(restoredRecord?.recoveryDisposition, .restoredBackup)
        XCTAssertFalse(restoredRecord?.canResumeWorkspaceTask == true)

        do {
            _ = try await restored.executeWorkspaceAction(
                id: id,
                expectedRevision: revision,
                runtime: WorkspaceFileRuntime(baseURL: directory)
            )
            XCTFail("A stale backup must not authorize replay")
        } catch TaskCoordinatorError.invalidTransition {
        }
        do {
            _ = try await restored.approveWorkspaceAction(id: id, expectedRevision: revision)
            XCTFail("A stale backup must not reapprove without reconciliation")
        } catch TaskCoordinatorError.invalidTransition {
        }

        let reconciled = try await restored.reconcileWorkspaceAction(id: id, expectedRevision: revision)
        XCTAssertFalse(reconciled.requiresReconciliation)
        XCTAssertNotNil(reconciled.workspaceActionToApprove)
        XCTAssertFalse(reconciled.canStartAutomatically)

        _ = try await restored.cancel(id: id)
        let remaining = await restored.records()
        XCTAssertTrue(remaining.isEmpty)
        let fresh = try await restored.enqueue(executablePlan: makePlan(taskID: "fresh"))
        XCTAssertEqual(fresh.state, .queued)
    }

    func testRetiredPlanRecordsAreDroppedAndTheRestLoad() async throws {
        let kept = try makePlan(taskID: "kept")
        var retired = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(TaskRecord(executablePlan: makePlan(taskID: "retired")))) as? [String: Any])
        retired["planKind"] = "legacy"
        retired["goal"] = "retired goal"
        retired["steps"] = [["id": "step-1", "kind": "highlight", "summary": "retired step", "payload": [:]]]
        retired.removeValue(forKey: "executionPlan")
        let keptRecord = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(TaskRecord(executablePlan: kept))) as? [String: Any])
        for version in [1, 2, 5] {
            let fileURL = directory.appendingPathComponent("version-\(version).json")
            let tasks = version == 5 ? [retired, keptRecord] : [retired]
            try JSONSerialization.data(withJSONObject: ["version": version, "tasks": tasks]).write(to: fileURL)

            let coordinator = TaskCoordinator(fileURL: fileURL)

            let ids = await coordinator.records().map(\.id)
            XCTAssertEqual(ids, version == 5 ? [TaskID("kept")] : [])
            let issue = await coordinator.lastPersistenceError
            XCTAssertNil(issue)
        }
    }

    func testUnsupportedPrimaryPreservesBothFilesAndBlocksReplacement() async throws {
        let fileURL = directory.appendingPathComponent("tasks.json")
        let backupURL = fileURL.appendingPathExtension("backup")
        let original = TaskCoordinator(fileURL: fileURL)
        let queued = try await original.enqueue(executablePlan: makePlan(taskID: "old"))
        _ = try await original.pause(id: "old", expectedRevision: queued.revision)
        let backup = try Data(contentsOf: backupURL)
        let future = Data(#"{"version":9001,"tasks":[],"futureField":"preserve"}"#.utf8)
        try future.write(to: fileURL)

        let restored = TaskCoordinator(fileURL: fileURL)
        let records = await restored.records()
        XCTAssertTrue(records.isEmpty)
        do {
            _ = try await restored.enqueue(executablePlan: makePlan(taskID: "replacement"))
            XCTFail("Unsupported task data was overwritten")
        } catch TaskCoordinatorError.persistenceFailed {
        }
        XCTAssertEqual(try Data(contentsOf: fileURL), future)
        XCTAssertEqual(try Data(contentsOf: backupURL), backup)
        let files = try FileManager.default.contentsOfDirectory(atPath: directory.path)
        XCTAssertEqual(Set(files), ["tasks.json", "tasks.json.backup"])
    }

    func testRecoverInterruptedRunMovesOnlyRunningRecordToPaused() async throws {
        let id = TaskID("interrupted")
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: makePlan(taskID: id))
        let approved = try await coordinator.approveWorkspaceAction(id: id, expectedRevision: queued.revision)
        _ = try await coordinator.beginWorkspaceDispatch(id: id, expectedRevision: approved.revision)

        let reloaded = TaskCoordinator(storageDirectory: directory)
        let recovered = try await reloaded.recoverInterruptedRuns()

        XCTAssertEqual(recovered.first?.state, .paused)
        XCTAssertEqual(recovered.first?.intent, .pause)
    }

    func testCancellationIntentSurvivesRecoveryAndCannotResume() async throws {
        let id = TaskID("cancelled")
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: makePlan(taskID: id))
        let approved = try await coordinator.approveWorkspaceAction(id: id, expectedRevision: queued.revision)
        _ = try await coordinator.beginWorkspaceDispatch(id: id, expectedRevision: approved.revision)
        _ = try await coordinator.requestCancellation(id: id)

        let reloaded = TaskCoordinator(storageDirectory: directory)
        _ = try await reloaded.recoverInterruptedRuns()

        let recovered = await reloaded.record(id: id)
        XCTAssertEqual(recovered?.state, .paused)
        XCTAssertTrue(recovered?.cancellationRequested == true)
        XCTAssertFalse(recovered?.canResumeWorkspaceTask == true)
        XCTAssertFalse(recovered?.canStartAutomatically == true)
    }

    private func makePlan(taskID: TaskID, goal: String = "demo task") throws -> PerryRuntimes.ExecutionPlan {
        let action = try ExecutableAction(
            id: ActionID("write"),
            summary: "Write report",
            approvalRequirement: .action,
            operation: .transform(
                workspace: directory,
                command: .createUTF8File(path: "report.txt", contents: "contents")
            ),
            postcondition: .fileContents("contents")
        )
        return try PerryRuntimes.ExecutionPlan(
            taskID: taskID,
            goal: goal,
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }
}
