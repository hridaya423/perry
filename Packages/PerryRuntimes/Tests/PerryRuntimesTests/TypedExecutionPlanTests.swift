import Foundation
import XCTest
import PerryCore
@testable import PerryRuntimes

final class TypedExecutionPlanTests: XCTestCase {
    private let workspace = URL(fileURLWithPath: "/private/tmp/perry-plan-fixture", isDirectory: true)

    func testEveryActionFamilyRoundTripsWithExecutableParameters() throws {
        let text = "  e\u{301}\r\n\t🍐\n  "
        let operations: [(ExecutableAction.Operation, ExecutableAction.Postcondition)] = [
            (.transform(workspace: workspace, command: .createUTF8File(path: "report.txt", contents: text)), .fileContents(text)),
            (.transform(workspace: workspace, command: .createDirectory(path: "reports")), .directoryExists),
            (.transform(workspace: workspace, command: .rename(path: "old.txt", destination: "new.txt")), .renamedItem(device: 1, inode: 42)),
            (.transform(workspace: workspace, command: .moveToTrash(path: "discard.txt")), .trashedItem(device: 1, inode: 43)),
            (.computer(
                window: .init(bundleID: "com.apple.TextEdit", processID: 123, windowID: 456, connectionGeneration: 7),
                command: .typeText(text, target: .accessibilityID("editor"))
            ), .elementValue(text)),
            (.integration(accountID: "workspace-one:user-two", command: .slackSendMessage(channelID: "C123", text: text)),
             .integrationResource(identifier: "message-123", expectedText: text)),
            (.shell(
                workspace: workspace,
                executable: .init(path: URL(fileURLWithPath: "/opt/perry/codex"), version: "fixture-1", sha256: String(repeating: "a", count: 64)),
                confinement: .workspaceReadWrite,
                command: .codingTask(runtimeID: "codex", prompt: "Write exactly: \(text)")
            ), .workspaceFileContents(path: "generated.txt", contents: text)),
            (.askUser(prompt: "Which report?", choices: ["Monthly", "Annual"]), .answered),
        ]
        let actions = try operations.enumerated().map { index, pair in
            try ExecutableAction(
                id: ActionID("action-\(index)"), summary: "Fixture \(index)",
                approvalRequirement: .action,
                operation: pair.0, postcondition: pair.1
            )
        }
        let plan = try PerryRuntimes.ExecutionPlan(
            taskID: "original-task", goal: "Preserve every executable field",
            actions: actions, requestedScopes: Set(actions.flatMap { $0.operation.requiredScopes })
        )
        let encoded = try plan.canonicalData()
        let decoded = try JSONDecoder().decode(PerryRuntimes.ExecutionPlan.self, from: encoded)

        XCTAssertEqual(decoded.planID, plan.planID)
        XCTAssertEqual(decoded.actions.map(\.id), plan.actions.map(\.id))
        XCTAssertEqual(try decoded.canonicalData(), encoded)
        XCTAssertEqual(try decoded.approvalDigest(), try plan.approvalDigest())
        guard case .transform(_, .createUTF8File(let path, let contents)) = decoded.actions[0].operation else {
            return XCTFail("File action changed family")
        }
        XCTAssertEqual(path, "report.txt")
        XCTAssertEqual(Array(contents.utf8), Array(text.utf8))
    }

    func testApprovalDigestChangesForByteDistinctContentsAndTargetIdentity() throws {
        let identifier = UUID()
        func plan(text: String, workspace: URL) throws -> PerryRuntimes.ExecutionPlan {
            let action = try ExecutableAction(
                id: "write", summary: "Write", approvalRequirement: .action,
                operation: .transform(workspace: workspace, command: .createUTF8File(path: "report.txt", contents: text)),
                postcondition: .fileContents(text)
            )
            return try PerryRuntimes.ExecutionPlan(
                planID: identifier, taskID: "task", goal: "Write", actions: [action], requestedScopes: [.workspaceWrite]
            )
        }
        let composed = try plan(text: "é", workspace: workspace)
        let decomposed = try plan(text: "e\u{301}", workspace: workspace)
        let retargeted = try plan(text: "é", workspace: workspace.appendingPathComponent("other"))

        XCTAssertNotEqual(try composed.approvalDigest(), try decomposed.approvalDigest())
        XCTAssertNotEqual(try composed.approvalDigest(), try retargeted.approvalDigest())
    }

    func testFileActionRejectsTraversalWrongPostconditionAndMissingApproval() throws {
        for path in ["../secret", "/outside", "folder/../secret", "folder//file", ""] {
            XCTAssertThrowsError(try ExecutableAction(
                id: "write", summary: "Write", approvalRequirement: .action,
                operation: .transform(workspace: workspace, command: .createUTF8File(path: path, contents: "value")),
                postcondition: .fileContents("value")
            ))
        }
        XCTAssertThrowsError(try ExecutableAction(
            id: "write", summary: "Write", approvalRequirement: .none,
            operation: .transform(workspace: workspace, command: .createDirectory(path: "folder")),
            postcondition: .directoryExists
        ))
        XCTAssertThrowsError(try ExecutableAction(
            id: "write", summary: "Write", approvalRequirement: .action,
            operation: .transform(workspace: workspace, command: .createUTF8File(path: "file", contents: "é")),
            postcondition: .fileContents("e\u{301}")
        ))
    }

    func testUnknownPlanAndActionFieldsAreRejected() throws {
        let action = try ExecutableAction(
            id: "question", summary: "Ask", approvalRequirement: .action,
            operation: .askUser(prompt: "Continue?", choices: []), postcondition: .answered
        )
        let plan = try PerryRuntimes.ExecutionPlan(taskID: "task", goal: "Ask", actions: [action], requestedScopes: [])
        var fields = try XCTUnwrap(JSONSerialization.jsonObject(with: plan.canonicalData()) as? [String: Any])
        fields["unrecognizedEffect"] = "run a shell command"
        XCTAssertThrowsError(try JSONDecoder().decode(
            PerryRuntimes.ExecutionPlan.self,
            from: JSONSerialization.data(withJSONObject: fields)
        ))
        fields.removeValue(forKey: "unrecognizedEffect")
        var actions = try XCTUnwrap(fields["actions"] as? [[String: Any]])
        actions[0]["unrecognizedEffect"] = "run a shell command"
        fields["actions"] = actions
        XCTAssertThrowsError(try JSONDecoder().decode(
            PerryRuntimes.ExecutionPlan.self,
            from: JSONSerialization.data(withJSONObject: fields)
        ))
        actions[0].removeValue(forKey: "unrecognizedEffect")
        actions[0]["operation"] = ["askUser": ["prompt": "Continue?", "choices": [], "shell": "unexpected"]]
        fields["actions"] = actions
        XCTAssertThrowsError(try JSONDecoder().decode(
            PerryRuntimes.ExecutionPlan.self,
            from: JSONSerialization.data(withJSONObject: fields)
        ))
        actions[0]["operation"] = ["askUser": ["prompt": "Continue?", "choices": []]]
        actions[0]["postcondition"] = ["answered": ["unrecognizedEvidence": true]]
        fields["actions"] = actions
        XCTAssertThrowsError(try JSONDecoder().decode(
            PerryRuntimes.ExecutionPlan.self,
            from: JSONSerialization.data(withJSONObject: fields)
        ))
    }

    func testPolicyFloorsRejectWeakApprovalOnRiskyOperations() throws {
        let riskyOperations: [ExecutableAction.Operation] = [
            .transform(workspace: workspace, command: .moveToTrash(path: "old.txt")),
            .integration(accountID: "account", command: .slackSendMessage(channelID: "C1", text: "hi")),
        ]
        for operation in riskyOperations {
            let postcondition: ExecutableAction.Postcondition = switch operation {
            case .transform: .trashedItem(device: 1, inode: 2)
            case .integration: .integrationResource(identifier: "r", expectedText: "hi")
            default: .answered
            }
            XCTAssertThrowsError(try ExecutableAction(
                id: "risky", summary: "Risky", approvalRequirement: .plan,
                operation: operation, postcondition: postcondition
            ), "\(operation.kind.rawValue) accepted plan-scoped approval below its floor")
        }
        for scope in [ApprovalScope.none, .plan] {
            XCTAssertThrowsError(try ExecutableAction(
                id: "question", summary: "Ask", approvalRequirement: scope,
                operation: .askUser(prompt: "Continue?", choices: ["a"]), postcondition: .answered
            ))
        }
        let window = ExecutableAction.WindowIdentity(
            bundleID: "com.apple.TextEdit", processID: 1, windowID: 2, connectionGeneration: 3
        )
        let reversibleOperations: [ExecutableAction.Operation] = [
            .transform(workspace: workspace, command: .createUTF8File(path: "a.txt", contents: "x")),
            .computer(window: window, command: .click(.windowPixels(x: 1, y: 1))),
        ]
        for operation in reversibleOperations {
            let postcondition: ExecutableAction.Postcondition = switch operation {
            case .transform: .fileContents("x")
            case .computer: .visualChange(baselineSHA256: String(repeating: "a", count: 64))
            default: .answered
            }
            for scope in [ApprovalScope.plan, .action] {
                XCTAssertNoThrow(try ExecutableAction(
                    id: "ok", summary: "OK", approvalRequirement: scope,
                    operation: operation, postcondition: postcondition
                ), "\(operation.kind.rawValue) rejected \(scope) approval")
            }
        }
    }
}
