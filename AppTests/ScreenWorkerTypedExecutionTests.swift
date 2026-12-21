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

private actor WorkerGate {
    private var released = false
    private var waiter: CheckedContinuation<Void, Never>?

    func waitUntilReleased() async {
        if released { return }
        await withCheckedContinuation { waiter = $0 }
    }

    func release() {
        released = true
        waiter?.resume()
        waiter = nil
    }
}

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
    private func makeDriver() throws -> CuaFakeDriver {
        let driver = try CuaFakeDriver()
        try driver.mark("stable-app")
        try driver.mark("window-id", contents: "1001")
        return driver
    }

    func testTypedComputerExecutionReachesTheDriver() async throws {
        let driver = try makeDriver()
        let service = driver.install(in: self)
        let supervisor = DoSupervisor(confirmer: AutoApproveConfirmer(), typedVerifier: AlwaysVerifiedTypedVerifier())
        let (outcome, actionCount) = try await service.withWorker(scope: .foreground, resources: []) { worker in
            let capture = try await worker.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001))
            let window = ExecutableAction.WindowIdentity(
                bundleID: capture.target.bundleID,
                processID: capture.target.processID,
                windowID: UInt32(capture.target.windowID),
                connectionGeneration: capture.target.connectionGeneration
            )
            let plan = try ExecutionPlan(
                taskID: TaskID("typed-computer"),
                goal: "exercise keyboard, scroll, and drag",
                actions: [
                    try ExecutableAction(
                        id: "press-key",
                        summary: "press shift-command-return",
                        approvalRequirement: .action,
                        operation: .computer(window: window, command: .pressKey("return", modifiers: [.shift, .command], target: nil)),
                        postcondition: .elementValue("")
                    ),
                    try ExecutableAction(
                        id: "scroll-down",
                        summary: "scroll down",
                        approvalRequirement: .action,
                        operation: .computer(window: window, command: .scroll(direction: .down, amount: 1, unit: .line, target: nil)),
                        postcondition: .elementValue("")
                    ),
                    try ExecutableAction(
                        id: "drag-window",
                        summary: "drag across the window",
                        approvalRequirement: .action,
                        operation: .computer(window: window, command: .drag(
                            from: .windowPixels(x: 2, y: 4),
                            to: .windowPixels(x: 30, y: 40),
                            durationMilliseconds: 250,
                            steps: 12
                        )),
                        postcondition: .elementValue("")
                    ),
                ],
                requestedScopes: [.computerControl]
            )
            return (await supervisor.run(
                plan: plan,
                typedExecutor: TypedActionRouter(worker: worker, workspace: nil, remoteIntegrations: nil, askUser: nil, runCodingTask: nil)
            ), plan.actions.count)
        }
        guard case .completed(let stepsRun) = outcome else {
            return XCTFail("typed computer plan did not complete: \(outcome)")
        }
        XCTAssertEqual(stepsRun, actionCount)
        let actions = driver.calls().filter { ["press_key", "scroll", "drag"].contains($0.tool) }
        XCTAssertEqual(actions.map(\.tool), ["press_key", "scroll", "drag"])
        let sessionID = try XCTUnwrap(actions.first?.arguments["session"] as? String)
        XCTAssertNotNil(UUID(uuidString: sessionID))
        XCTAssertTrue(actions.allSatisfy { $0.arguments["session"] as? String == sessionID })
        XCTAssertTrue(actions.allSatisfy { $0.arguments["pid"] as? Int == 4242 && $0.arguments["window_id"] as? Int == 1001 })
        XCTAssertEqual(actions[0].key, "return")
        XCTAssertEqual(actions[0].arguments["modifiers"] as? [String], ["shift", "cmd"])
        XCTAssertEqual(actions[1].arguments["direction"] as? String, "down")
        XCTAssertEqual(actions[1].arguments["amount"] as? Int, 1)
        XCTAssertEqual(actions[1].arguments["by"] as? String, "line")
        XCTAssertEqual(actions[2].arguments["from_x"] as? Double, 2)
        XCTAssertEqual(actions[2].arguments["from_y"] as? Double, 4)
        XCTAssertEqual(actions[2].arguments["to_x"] as? Double, 30)
        XCTAssertEqual(actions[2].arguments["to_y"] as? Double, 40)
        XCTAssertEqual(actions[2].arguments["duration_ms"] as? Int, 250)
        XCTAssertEqual(actions[2].arguments["steps"] as? Int, 12)
    }

    func testTypedRouterDispatchesTheCommandBoundJustBeforeTheStep() async throws {
        let driver = try makeDriver()
        let service = driver.install(in: self)
        let evidence = EvidenceRecordingTypedVerifier()
        let supervisor = DoSupervisor(confirmer: AutoApproveConfirmer(), typedVerifier: evidence)
        let outcome = try await service.withWorker(scope: .foreground, resources: []) { worker in
            let capture = try await worker.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001))
            let window = ExecutableAction.WindowIdentity(
                bundleID: capture.target.bundleID,
                processID: capture.target.processID,
                windowID: UInt32(capture.target.windowID),
                connectionGeneration: capture.target.connectionGeneration
            )
            let plan = try ExecutionPlan(
                taskID: TaskID("bound-click"),
                goal: "click where the control is now",
                actions: [
                    try ExecutableAction(
                        id: "routine-step-0",
                        summary: "click the control",
                        approvalRequirement: .action,
                        operation: .computer(window: window, command: .click(.windowPixels(x: 1, y: 2))),
                        postcondition: .elementValue("")
                    )
                ],
                requestedScopes: [.computerControl]
            )
            var router = TypedActionRouter(worker: worker, workspace: nil, remoteIntegrations: nil, askUser: nil, runCodingTask: nil)
            router.bindComputerCommand = { _ in
                RoutineStepBinding(command: .click(.windowPixels(x: 40, y: 60)), baselineSHA256: "baseline-before-step")
            }
            return await supervisor.run(plan: plan, typedExecutor: router)
        }
        guard case .completed = outcome else {
            return XCTFail("bound click did not complete: \(outcome)")
        }
        let clicks = driver.calls(named: "click")
        XCTAssertEqual(clicks.count, 1, "\(driver.calls())")
        XCTAssertEqual(clicks.first?.x, 40)
        XCTAssertEqual(clicks.first?.y, 60)
        XCTAssertNil(clicks.first?.elementToken)
        XCTAssertEqual(evidence.recorded, [.windowBaseline("baseline-before-step")])
    }

    func testVisualChangeIsMeasuredAgainstTheScreenBeforeThatStep() async throws {
        let driver = try makeDriver()
        let service = driver.install(in: self)
        let (unchanged, changed) = try await service.withWorker(scope: .foreground, resources: []) { worker in
            let capture = try await worker.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001))
            let window = ExecutableAction.WindowIdentity(
                bundleID: capture.target.bundleID,
                processID: capture.target.processID,
                windowID: UInt32(capture.target.windowID),
                connectionGeneration: capture.target.connectionGeneration
            )
            let screenNow = SHA256.hash(data: capture.screenshotData).map { String(format: "%02x", $0) }.joined()
            let staleBaseline = String(repeating: "0", count: 64)
            let action = try ExecutableAction(
                id: "routine-step-1",
                summary: "click the control",
                approvalRequirement: .action,
                operation: .computer(window: window, command: .click(.windowPixels(x: 1, y: 2))),
                postcondition: .visualChange(baselineSHA256: staleBaseline)
            )
            let plan = try ExecutionPlan(
                taskID: TaskID("per-step-baseline"),
                goal: "judge each click against its own before-screen",
                actions: [action],
                requestedScopes: [.computerControl]
            )
            let grant = try await ExecutionApprovalRegistry().issue(plan: plan, scope: .action(action.id))
            let approved = try ApprovedExecutableAction(plan: plan, actionID: action.id, grant: grant)
            let verifier = CompositeActionVerifier(workspace: driver.directory, worker: worker)
            let unchanged = await verifier.verify(
                approvedAction: approved,
                result: ActionExecutionResult(action: action, evidence: .windowBaseline(screenNow)),
                context: .empty
            )
            let changed = await verifier.verify(
                approvedAction: approved,
                result: ActionExecutionResult(action: action, evidence: .windowBaseline(staleBaseline)),
                context: .empty
            )
            return (unchanged, changed)
        }
        guard case .unverified = unchanged else {
            return XCTFail("a step that left the screen as it found it was verified: \(unchanged)")
        }
        guard case .verified = changed else {
            return XCTFail("a step that changed the screen was not verified: \(changed)")
        }
    }

    func testTransformActionWithoutBoundWorkspaceFailsClosed() async throws {
        let driver = try makeDriver()
        _ = driver.install(in: self)
        let workspace = driver.directory.appendingPathComponent("unbound-workspace", isDirectory: true)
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
        guard case .failed(_, let reason) = outcome else {
            return XCTFail("a transform without a bound workspace completed: \(outcome)")
        }
        XCTAssertEqual(reason, "execution error: typed transform is not bound to this executor's workspace")
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: workspace.appendingPathComponent("must-not-be-created.txt").path
        ))
        XCTAssertTrue(driver.requestLogs.isEmpty)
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

    func testSupportedIntegrationConflictFailsBeforeProviderCall() async throws {
        let service = ScreenWorkerService()
        addTeardownBlock { try await service.shutdown() }
        let gate = WorkerGate()
        let holderStarted = expectation(description: "integration holder started")
        let holderFinished = expectation(description: "integration holder finished")
        let holderTeardownFinished = XCTestExpectation(description: "integration holder teardown finished")
        let holder = Task {
            defer {
                holderFinished.fulfill()
                holderTeardownFinished.fulfill()
            }
            return try await service.withWorker(
                scope: .background,
                resources: [.integration("slack")]
            ) { _ in
                holderStarted.fulfill()
                await gate.waitUntilReleased()
                return true
            }
        }
        addTeardownBlock {
            holder.cancel()
            await gate.release()
            let result = await XCTWaiter.fulfillment(of: [holderTeardownFinished], timeout: 1)
            if result != .completed {
                XCTFail("integration holder did not finish during teardown")
            }
        }
        let startedResult = await XCTWaiter.fulfillment(of: [holderStarted], timeout: 1)
        XCTAssertEqual(startedResult, .completed)

        do {
            _ = try await service.withWorker(
                scope: .background,
                resources: [.integration("slack")]
            ) { _ in
                true
            }
            XCTFail("a conflicting integration claim succeeded")
        } catch let error as ScreenWorkerError {
            XCTAssertEqual(error, .resourceBusy)
        } catch {
            XCTFail("unexpected error: \(error)")
        }
        await gate.release()
        let finishedResult = await XCTWaiter.fulfillment(of: [holderFinished], timeout: 1)
        guard finishedResult == .completed else {
            XCTFail("integration holder did not finish after release")
            return
        }
        let holderResult = await holder.result
        if case .failure(let error) = holderResult {
            XCTFail("integration holder failed: \(error)")
        }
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
