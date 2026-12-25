import XCTest
import PerryRuntimes
@testable import Perry

final class CompositeActionVerifierTests: XCTestCase {
    private var workspace: URL!

    override func setUpWithError() throws {
        try super.setUpWithError()
        workspace = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-composite-verifier-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        defer { workspace = nil }
        if let workspace {
            try TestTempDirectory.remove(workspace)
        }
        try super.tearDownWithError()
    }

    func testShellWithoutProducedFileIsUnverified() async throws {
        let action = try shellAction()
        let approved = try await approve(action)

        let status = await CompositeActionVerifier(workspace: workspace, worker: nil)
            .verify(approvedAction: approved, result: ActionExecutionResult(action: action), context: .empty)
        guard case .unverified = status else {
            XCTFail("process exit alone must not verify a shell action, got \(status)")
            return
        }
    }

    func testMismatchedResultIsUnverified() async throws {
        let action = try shellAction()
        let approved = try await approve(action)
        let result = ActionExecutionResult(
            actionID: "someone-else",
            operation: action.operation
        )

        let status = await CompositeActionVerifier(workspace: workspace, worker: nil)
            .verify(approvedAction: approved, result: result, context: .empty)
        guard case .unverified = status else {
            XCTFail("a result for another action must not verify, got \(status)")
            return
        }
    }

    private func approve(_ action: ExecutableAction) async throws -> ApprovedExecutableAction {
        let plan = try ExecutionPlan(
            taskID: "task",
            goal: "goal",
            actions: [action],
            requestedScopes: action.operation.requiredScopes
        )
        let scope: ExecutionApprovalGrant.Scope = action.approvalRequirement == .plan
            ? .plan
            : .action(action.id)
        let grant = try await ExecutionApprovalRegistry().issue(plan: plan, scope: scope)
        return try ApprovedExecutableAction(plan: plan, actionID: action.id, grant: grant)
    }

    private func shellAction() throws -> ExecutableAction {
        try ExecutableAction(
            id: "shell",
            summary: "Run a coding task",
            approvalRequirement: .plan,
            operation: .shell(
                workspace: workspace,
                executable: ExecutableAction.ExecutableIdentity(
                    path: URL(fileURLWithPath: "/usr/bin/true"),
                    version: "1",
                    sha256: String(repeating: "b", count: 64)
                ),
                confinement: .workspaceReadWrite,
                command: .codingTask(runtimeID: "test-runtime", prompt: "write result.txt")
            ),
            postcondition: .workspaceFileContents(path: "result.txt", contents: "expected")
        )
    }
}
