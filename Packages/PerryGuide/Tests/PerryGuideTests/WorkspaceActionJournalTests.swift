import Foundation
import XCTest
import PerryCore
import PerryRuntimes
@testable import PerryGuide

final class WorkspaceActionJournalTests: XCTestCase {
    private var directory: URL!
    private let contents = "  e\u{301}\r\n\t🍐\n  "

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-workspace-journal-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    }

    override func tearDownWithError() throws {
        if let directory { try FileManager.default.removeItem(at: directory) }
    }

    func testVersionFourPartialPlanRetainsFirstReceiptWithoutExecutingSecondAction() async throws {
        let first = try makePlan().actions[0]
        let second = try ExecutableAction(
            id: "write-second", summary: "Write second report", approvalRequirement: .action,
            operation: .transform(workspace: directory, command: .createUTF8File(path: "second.txt", contents: "second")),
            postcondition: .fileContents("second")
        )
        let plan = try PerryRuntimes.ExecutionPlan(
            taskID: "partial-v4", goal: "Write two reports", actions: [first, second], requestedScopes: [.workspaceWrite]
        )
        let registry = ExecutionApprovalRegistry()
        let grant = try await registry.issue(plan: plan, scope: .action(first.id))
        let receipt = try await WorkspaceFileRuntime(baseURL: directory).execute(
            plan: plan, actionID: first.id, grantID: grant.id, registry: registry
        )
        let attemptID = UUID()
        let revision = UUID()
        let encoder = JSONEncoder()
        let record: [String: Any] = [
            "id": "partial-v4", "revision": revision.uuidString, "planKind": "executable",
            "executionPlan": try JSONSerialization.jsonObject(with: encoder.encode(plan)),
            "state": "paused", "nextStepIndex": 1, "intent": "pause", "recoveryDisposition": "current",
            "workspaceJournal": ["verified": [
                "_0": ["id": attemptID.uuidString, "actionIndex": 0,
                       "grant": try JSONSerialization.jsonObject(with: encoder.encode(grant))],
                "_1": try JSONSerialization.jsonObject(with: encoder.encode(receipt))
            ]]
        ]
        let original = try JSONSerialization.data(withJSONObject: ["version": 4, "tasks": [record]])
        let store = directory.appendingPathComponent("tasks.json")
        try original.write(to: store)

        let coordinator = TaskCoordinator(storageDirectory: directory)
        let loaded = await coordinator.record(id: plan.taskID)
        let retained = try XCTUnwrap(loaded)
        XCTAssertEqual(retained.revision, revision)
        XCTAssertEqual(retained.checkpoint.nextStepIndex, 1)
        XCTAssertEqual(retained.intent, .pause)
        guard let journal = retained.workspaceJournal,
              let completed = journal.completed.first else {
            return XCTFail("The first action's receipt was lost")
        }
        let attempt = completed.attempt
        let restoredReceipt = completed.receipt
        XCTAssertEqual(attempt.id, attemptID)
        XCTAssertEqual(attempt.grant.id, grant.id)
        XCTAssertEqual(restoredReceipt, receipt)
        XCTAssertEqual(try Data(contentsOf: store), original)
        XCTAssertEqual(try Data(contentsOf: output), Data(contents.utf8))
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("second.txt").path))
    }

    func testCrashAfterDispatchRequiresInspectionAndCancellationPreservesUncertainty() async throws {
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: makePlan())
        let prepared = try await coordinator.approveWorkspaceAction(id: queued.id, expectedRevision: queued.revision)
        let dispatched = try await coordinator.beginWorkspaceDispatch(id: queued.id, expectedRevision: prepared.revision)
        XCTAssertTrue(dispatched.requiresReconciliation)
        try Data(contents.utf8).write(to: output)

        let restored = TaskCoordinator(storageDirectory: directory)
        _ = try await restored.recoverInterruptedRuns()
        let loaded = await restored.record(id: queued.id)
        let uncertain = try XCTUnwrap(loaded)
        do {
            _ = try await restored.executeWorkspaceAction(id: uncertain.id, expectedRevision: uncertain.revision, runtime: WorkspaceFileRuntime(baseURL: directory))
            XCTFail("An uncertain action must not replay")
        } catch TaskCoordinatorError.invalidTransition {
        }
        _ = try await restored.requestCancellation(id: queued.id)
        _ = try await restored.finishCancellation(id: queued.id, reason: "cancelled")
        let retained = await restored.record(id: queued.id)
        XCTAssertTrue(retained?.requiresReconciliation == true)
        guard let journal = retained?.workspaceJournal,
              case .dispatched = journal.current else { return XCTFail("Uncertain journal was discarded") }
        XCTAssertEqual(try Data(contentsOf: output), Data(contents.utf8))
    }

    func testDuplicateDispatchCallbacksPerformOneFileCreation() async throws {
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: makePlan())
        let prepared = try await coordinator.approveWorkspaceAction(id: queued.id, expectedRevision: queued.revision)
        let runtime = WorkspaceFileRuntime(baseURL: directory)
        let successes = try await withThrowingTaskGroup(of: Bool.self) { group in
            for _ in 0..<2 {
                group.addTask {
                    do {
                        _ = try await coordinator.executeWorkspaceAction(id: prepared.id, expectedRevision: prepared.revision, runtime: runtime)
                        return true
                    } catch TaskCoordinatorError.invalidTransition {
                        return false
                    }
                }
            }
            var successes = 0
            for try await succeeded in group where succeeded { successes += 1 }
            return successes
        }
        XCTAssertEqual(successes, 1)
        XCTAssertEqual(try Data(contentsOf: output), Data(contents.utf8))
    }

    private var output: URL { directory.appendingPathComponent("report.txt") }

    func testOriginalSinglePhaseJournalFormatStillDecodes() async throws {
        let plan = try makePlan()
        let registry = ExecutionApprovalRegistry()
        let grant = try await registry.issue(plan: plan, scope: .action("write"))
        let grantObject = try JSONSerialization.jsonObject(with: JSONEncoder().encode(grant))
        let attemptID = UUID()
        let attempt: [String: Any] = ["id": attemptID.uuidString, "actionIndex": 0, "grant": grantObject]
        for phase in ["prepared", "dispatched"] {
            let original = try JSONSerialization.data(withJSONObject: [phase: ["_0": attempt]])
            let restored = try JSONDecoder().decode(WorkspaceActionJournal.self, from: original)
            XCTAssertEqual(restored.attempt.id, attemptID)
            XCTAssertEqual(restored.attempt.grant.id, grant.id)
            let encoded = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(restored)) as? [String: Any])
            let payload = try XCTUnwrap(encoded[phase] as? [String: Any])
            XCTAssertEqual(Set(payload.keys), ["_0"])
        }
    }

    func testMalformedPreparedLifecycleRestoresBackupWithoutExecutionAuthority() async throws {
        let coordinator = TaskCoordinator(storageDirectory: directory)
        let queued = try await coordinator.enqueue(executablePlan: makePlan())
        let prepared = try await coordinator.approveWorkspaceAction(id: queued.id, expectedRevision: queued.revision)
        var object = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(prepared)) as? [String: Any])
        object["state"] = "queued"
        object["intent"] = "none"
        let malformed = try JSONSerialization.data(withJSONObject: ["version": 5, "tasks": [object]])
        try malformed.write(to: directory.appendingPathComponent("tasks.json"), options: .atomic)

        let restored = TaskCoordinator(storageDirectory: directory)
        let loaded = await restored.record(id: queued.id)
        let recovered = try XCTUnwrap(loaded)
        XCTAssertEqual(recovered.recoveryDisposition, .restoredBackup)
        XCTAssertTrue(recovered.requiresReconciliation)
        do {
            _ = try await restored.executeWorkspaceAction(id: recovered.id, expectedRevision: recovered.revision, runtime: WorkspaceFileRuntime(baseURL: directory))
            XCTFail("Backup recovery restored execution authority")
        } catch TaskCoordinatorError.invalidTransition {
        }
        let files = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
        let quarantine = try XCTUnwrap(files.first { $0.lastPathComponent.hasPrefix("tasks.json.corrupt-") })
        XCTAssertEqual(try Data(contentsOf: quarantine), malformed)
        XCTAssertFalse(FileManager.default.fileExists(atPath: output.path))
    }

    private func makePlan() throws -> PerryRuntimes.ExecutionPlan {
        let action = try ExecutableAction(
            id: "write", summary: "Write report", approvalRequirement: .action,
            operation: .transform(workspace: directory, command: .createUTF8File(path: "report.txt", contents: contents)),
            postcondition: .fileContents(contents)
        )
        return try PerryRuntimes.ExecutionPlan(taskID: "task", goal: "Write report", actions: [action], requestedScopes: [.workspaceWrite])
    }
}
