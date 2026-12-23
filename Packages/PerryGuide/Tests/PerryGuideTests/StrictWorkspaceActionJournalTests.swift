import Foundation
import XCTest
import PerryRuntimes
@testable import PerryGuide

final class StrictWorkspaceActionJournalTests: XCTestCase {
    func testEncodingRetainsAssociatedValueWireShape() async throws {
        let journal = try await makeVerifiedJournal()
        let fields = try jsonObject(try JSONEncoder().encode(journal))
        XCTAssertEqual(Set(fields.keys), Set(["verified"]))

        let payload = try XCTUnwrap(fields["verified"] as? [String: Any])
        XCTAssertEqual(Set(payload.keys), Set(["_0", "_1"]))

        let attempt = try XCTUnwrap(payload["_0"] as? [String: Any])
        XCTAssertEqual(Set(attempt.keys), Set(["id", "actionIndex", "grant"]))

        let receipt = try XCTUnwrap(payload["_1"] as? [String: Any])
        XCTAssertEqual(Set(receipt.keys), Set(["planID", "actionID", "planDigest", "path", "byteCount"]))
    }

    private func makeVerifiedJournal() async throws -> WorkspaceActionJournal {
        let plan = try makePlan()
        let registry = ExecutionApprovalRegistry()
        let grant = try await registry.issue(plan: plan, scope: .action("write"))
        return .verified(
            .init(actionIndex: 0, grant: grant),
            try makeReceipt(for: plan)
        )
    }

    private func makeReceipt() throws -> WorkspaceFileExecutionReceipt {
        try makeReceipt(for: makePlan())
    }

    private func makeReceipt(for plan: PerryRuntimes.ExecutionPlan) throws -> WorkspaceFileExecutionReceipt {
        let fields: [String: Any] = [
            "planID": plan.planID.uuidString,
            "actionID": "write",
            "planDigest": try plan.approvalDigest(),
            "path": "report.txt",
            "byteCount": 2,
        ]
        return try JSONDecoder().decode(
            WorkspaceFileExecutionReceipt.self,
            from: jsonData(fields)
        )
    }

    private func makePlan(
        taskID: TaskID = TaskID("strict-journal"),
        planID: UUID = UUID()
    ) throws -> PerryRuntimes.ExecutionPlan {
        let workspace = URL(fileURLWithPath: "/private/tmp/perry-strict-journal", isDirectory: true)
        let action = try ExecutableAction(
            id: "write",
            summary: "Write report",
            approvalRequirement: .action,
            operation: .transform(
                workspace: workspace,
                command: .createUTF8File(path: "report.txt", contents: "é")
            ),
            postcondition: .fileContents("é")
        )
        return try PerryRuntimes.ExecutionPlan(
            planID: planID,
            taskID: taskID,
            goal: "Write report",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }

    private func jsonObject(_ data: Data) throws -> [String: Any] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func jsonData(_ object: [String: Any]) throws -> Data {
        try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
    }
}
