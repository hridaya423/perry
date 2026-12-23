import CryptoKit
import Darwin
import AppKit
import Foundation
import ImageIO
import XCTest
import PerryBrain
import PerryCore
import PerryGuide
import PerryRuntimes
@testable import Perry

private actor ProviderCallRecorder {
    private var calls = 0

    func record() {
        calls += 1
    }

    func callCount() -> Int {
        calls
    }
}

final class ScreenWorkerTypedExecutionTests: XCTestCase {
    private func identity(_ target: ScreenWindowTarget, windowID: UInt32? = nil) -> ExecutableAction.WindowIdentity {
        ExecutableAction.WindowIdentity(bundleID: target.bundleID, processID: target.processID, windowID: windowID ?? UInt32(target.windowID))
    }

    private func click(in window: ExecutableAction.WindowIdentity, _ postcondition: ExecutableAction.Postcondition) throws -> ExecutableAction {
        try ExecutableAction(
            id: "step", summary: "click the control", approvalRequirement: .action,
            operation: .computer(window: window, command: .click(.windowPixels(x: 1, y: 2))), postcondition: postcondition
        )
    }

    func testAStepClicksWhereTheControlIsNowAndOnlyInItsOwnWindow() async throws {
        let windows = FakeWindows()
        let evidence = EvidenceRecordingTypedVerifier()
        let supervisor = DoSupervisor(confirmer: AutoApproveConfirmer(), typedVerifier: evidence)
        let outcomes = try await windows.makeService().withWorker(scope: .foreground, resources: []) { worker in
            let target = try await worker.capture().target
            var router = TypedActionRouter(worker: worker, workspace: nil, remoteIntegrations: nil, askUser: nil, runCodingTask: nil)
            router.bindComputerCommand = { _ in
                RoutineStepBinding(command: .click(.windowPixels(x: 40, y: 60)), baselineSHA256: "before")
            }
            var outcomes: [DoOutcome] = []
            for window in [self.identity(target), self.identity(target, windowID: 7)] {
                let plan = try ExecutionPlan(
                    taskID: TaskID("click"), goal: "click where the control is now",
                    actions: [self.click(in: window, .elementValue(""))], requestedScopes: [.computerControl]
                )
                outcomes.append(await supervisor.run(plan: plan, typedExecutor: router))
            }
            return outcomes
        }
        guard case .completed = outcomes[0] else { return XCTFail("\(outcomes[0])") }
        guard case .failed = outcomes[1] else { return XCTFail("Another window was clicked: \(outcomes[1])") }
        XCTAssertEqual(windows.actions, [.click(.point(CGPoint(x: 40, y: 60)))])
        XCTAssertEqual(evidence.recorded, [.windowBaseline("before")])
    }

    func testVisualChangeIsMeasuredAgainstTheScreenBeforeThatStep() async throws {
        let (unchanged, changed) = try await FakeWindows().makeService().withWorker(scope: .foreground, resources: []) { worker in
            let capture = try await worker.capture()
            let now = SHA256.hash(data: capture.screenshotData).map { String(format: "%02x", $0) }.joined()
            let old = String(repeating: "0", count: 64)
            let action = try self.click(in: self.identity(capture.target), .visualChange(baselineSHA256: old))
            let plan = try ExecutionPlan(
                taskID: TaskID("per-step-baseline"), goal: "judge each click against its own before-screen",
                actions: [action], requestedScopes: [.computerControl]
            )
            let grant = try await ExecutionApprovalRegistry().issue(plan: plan, scope: .action(action.id))
            let approved = try ApprovedExecutableAction(plan: plan, actionID: action.id, grant: grant)
            let verifier = CompositeActionVerifier(workspace: FileManager.default.temporaryDirectory, worker: worker)
            func verdict(_ baseline: String) async -> VerificationStatus {
                await verifier.verify(approvedAction: approved, result: ActionExecutionResult(action: action, evidence: .windowBaseline(baseline)), context: .empty)
            }
            return (await verdict(now), await verdict(old))
        }
        guard case .unverified = unchanged else { return XCTFail("A step that changed nothing was verified: \(unchanged)") }
        guard case .verified = changed else { return XCTFail("A step that changed the screen was not verified: \(changed)") }
    }

    func testAnotherRunCanNeitherReadNorTypeInAnAppInUse() async throws {
        let windows = FakeWindows()
        let service = windows.makeService()
        let lease = ForegroundWorkerLease()
        try await service.withWorker(scope: .foreground, resources: []) { foreground in
            let runID = UUID()
            lease.set(foreground, for: runID)
            _ = try await foreground.capture()
            for insert in [false, true] {
                let other = Task {
                    try await withScreenWorker(service, lease: lease, runID: UUID(), resources: []) { worker in
                        if insert { try await worker.insertText("must not be sent", target: windows.target.hint) } else { _ = try await worker.capture() }
                    }
                }
                try await Task.sleep(for: .milliseconds(150))
                other.cancel()
                if case .success = await other.result { XCTFail("An unrelated run used an app that was in use") }
            }
        }
        XCTAssertEqual(windows.reads, 1)
        XCTAssertEqual(windows.actions, [])
    }

    func testLookingWithoutAWindowDoesNotChooseOne() async throws {
        let windows = FakeWindows()
        let host = PerryToolHost(executors: ScreenTools(workers: windows.makeService(), lease: nil, observations: AgentObservationStore()).executors)
        let result = await host.handle(ToolCall(id: "unscoped", name: "screen.observe", arguments: .object([:])), context: ToolContext(surface: .agent))
        XCTAssertTrue(result.isError)
        XCTAssertEqual(windows.reads, 0)
    }

    func testTransformActionWithoutBoundWorkspaceFailsClosed() async throws {
        let workspace = FileManager.default.temporaryDirectory.appendingPathComponent("perry-unbound-\(UUID())", isDirectory: true)
        let action = try ExecutableAction(
            id: ActionID("unbound-create"),
            summary: "create an unbound file",
            approvalRequirement: .action,
            operation: .transform(
                workspace: workspace,
                command: .createUTF8File(path: "must-not-be-created.txt", contents: "x")
            ),
            postcondition: .fileContents("x")
        )
        let plan = try ExecutionPlan(
            taskID: TaskID("unbound-transform"),
            goal: "create a file without a bound workspace",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
        let supervisor = DoSupervisor(
            confirmer: AutoApproveConfirmer(),
            typedVerifier: AlwaysVerifiedTypedVerifier()
        )

        let outcome = await supervisor.run(
            plan: plan,
            typedExecutor: TypedActionRouter(
                worker: nil,
                workspace: nil,
                remoteIntegrations: nil,
                askUser: nil,
                runCodingTask: nil
            )
        )
        guard case .failed = outcome else {
            return XCTFail("a transform without a bound workspace completed: \(outcome)")
        }
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: workspace.appendingPathComponent("must-not-be-created.txt").path
        ))
    }

    func testUnknownIntegrationIDFailsBeforeProviderCall() async throws {
        let service = ScreenWorkerService()
        addTeardownBlock { try await service.shutdown() }
        let provider = ProviderCallRecorder()
        let client = RemoteIntegrationClient(transport: { _ in
            await provider.record()
            let url = URL(string: "https://provider.example")!
            let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!
            return (Data(), response)
        })
        let remote = RemoteIntegrationActionRuntime(client: client)
        let action = try ExecutableAction(
            id: ActionID("unknown-integration"),
            summary: "write to an unknown integration",
            approvalRequirement: .action,
            operation: .integration(
                accountID: "not-in-catalog",
                command: .slackSendMessage(channelID: "C1", text: "hello")
            ),
            postcondition: .integrationResource(identifier: "C1", expectedText: "hello")
        )
        let plan = try ExecutionPlan(
            taskID: TaskID("unknown-integration"),
            goal: "write to an unknown integration",
            actions: [action],
            requestedScopes: [.integrationWrite]
        )
        let supervisor = DoSupervisor(
            confirmer: AutoApproveConfirmer(),
            typedVerifier: AlwaysVerifiedTypedVerifier()
        )

        let outcome = await supervisor.run(
            plan: plan,
            typedExecutor: TypedActionRouter(
                worker: nil,
                workspace: nil,
                remoteIntegrations: remote,
                askUser: nil,
                runCodingTask: nil
            )
        )
        guard case .failed(_, let reason) = outcome else {
            return XCTFail("an unknown integration action completed: \(outcome)")
        }
        XCTAssertTrue(
            reason.contains("missingIntegration") || reason.contains("not available"),
            "unexpected failure reason: \(reason)"
        )

        let callCount = await provider.callCount()
        XCTAssertEqual(callCount, 0)
    }
}

private struct AutoApproveConfirmer: Confirmer {
    func requestConfirmation(_ request: ConfirmationRequest) async -> Bool { true }
}

private final class EvidenceRecordingTypedVerifier: TypedActionVerifier, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [ActionExecutionEvidence?] = []

    var recorded: [ActionExecutionEvidence?] {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }

    func verify(
        approvedAction: ApprovedExecutableAction,
        result: ActionExecutionResult,
        context: ScreenContext
    ) async -> VerificationStatus {
        lock.lock()
        storage.append(result.evidence)
        lock.unlock()
        return .verified(evidence: "recorded")
    }
}

private struct AlwaysVerifiedTypedVerifier: TypedActionVerifier {
    func verify(
        approvedAction: ApprovedExecutableAction,
        result: ActionExecutionResult,
        context: ScreenContext
    ) async -> VerificationStatus {
        .verified(evidence: "fixture verification")
    }
}
