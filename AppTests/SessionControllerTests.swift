import XCTest
@testable import Perry

@MainActor
final class SessionControllerTests: XCTestCase {
    private let startedAt = Date(timeIntervalSince1970: 1_700_000_000)
    private let taskID = UUID(uuidString: "00000000-0000-0000-0000-000000000001")!

    func testDismissalInvalidatesApprovalBeforeTheCardCanAppear() throws {
        let controller = SessionController()
        let approvalID = UUID()

        try controller.wake(at: startedAt)
        try controller.startExecution(makeExecution())
        try controller.setExecutionPhase(.running)
        try controller.awaitApproval(approvalID)

        XCTAssertTrue(controller.approvalIsCurrent(approvalID))
        XCTAssertEqual(controller.requestDismissal(), .stopExecution)
        XCTAssertFalse(controller.approvalIsCurrent(approvalID))
        guard case .executing(let execution) = controller.state else {
            return XCTFail("expected an executing session")
        }
        XCTAssertEqual(execution.phase, .stopping)
        XCTAssertNil(execution.pendingApprovalID)
    }

    func testExecutionDismissalRequestsTransactionalStopAndPreservesEvidence() throws {
        let controller = SessionController()

        try controller.wake(at: startedAt)
        try controller.startExecution(makeExecution())
        try controller.setExecutionPhase(.running)
        try controller.setPlannedStepCount(1)
        try controller.recordExecutionStep(id: "rename", summary: "Rename the file")
        try controller.recordVerification(stepID: "rename", verified: false, warning: "Window title did not change")

        XCTAssertEqual(controller.requestDismissal(), .stopExecution)
        guard case .executing(let stopping) = controller.state else {
            return XCTFail("expected a stopping execution")
        }
        XCTAssertEqual(stopping.phase, .stopping)
        XCTAssertEqual(stopping.steps, ["Rename the file"])
        XCTAssertEqual(stopping.verificationResults, [false])
        XCTAssertEqual(stopping.warnings, ["Window title did not change"])
        XCTAssertEqual(controller.requestDismissal(), .stopExecution)
        XCTAssertThrowsError(try controller.completeDismissal())
        XCTAssertEqual(controller.state, .executing(stopping))
    }

    func testAcceptedApprovalResumesItsTaskAndCannotBeReused() throws {
        let controller = SessionController()
        let approvalID = UUID()
        try controller.wake(at: startedAt)
        try controller.startExecution(makeExecution())
        try controller.setExecutionPhase(.running)
        try controller.awaitApproval(approvalID)
        let waiting = controller.state

        XCTAssertThrowsError(try controller.setExecutionPhase(.running))
        XCTAssertThrowsError(try controller.acceptApproval(UUID()))
        XCTAssertEqual(controller.state, waiting)
        try controller.acceptApproval(approvalID)
        guard case .executing(let running) = controller.state else {
            return XCTFail("expected a running execution")
        }
        XCTAssertEqual(running.lifecycle, .running)
        XCTAssertNil(running.pendingApprovalID)
        XCTAssertThrowsError(try controller.acceptApproval(approvalID))
        XCTAssertEqual(controller.state, .executing(running))
        try controller.setExecutionPhase(.verifying)
    }

    func testLateStepsCannotRevivePausedOrStoppingExecution() throws {
        for phase in [ExecutionPhase.paused, .stopping] {
            let controller = SessionController()
            try controller.wake(at: startedAt)
            try controller.startExecution(makeExecution())
            try controller.setExecutionPhase(.running)
            try controller.recordExecutionStep(id: "in-flight", summary: "Existing action")
            try controller.setExecutionPhase(phase)
            let before = controller.state

            XCTAssertThrowsError(try controller.recordExecutionStep(id: "late", summary: "Late action"))
            XCTAssertEqual(controller.state, before)
            try controller.recordExecutionStep(id: "landed", summary: "Action that finished", finished: true)
            try controller.recordVerification(stepID: "in-flight", verified: true)
            guard case .executing(let execution) = controller.state else {
                return XCTFail("expected the execution to retain its phase")
            }
            XCTAssertEqual(execution.phase, phase)
            XCTAssertEqual(execution.steps, ["Existing action", "Action that finished"])
            XCTAssertEqual(execution.verificationResults, [true])
        }
    }

    func testStopWinsOverLateCompletionWithoutErasingActionEvidence() throws {
        let controller = SessionController()
        try controller.wake(at: startedAt)
        try controller.startExecution(makeExecution())
        try controller.setExecutionPhase(.running)
        try controller.recordExecutionStep(id: "rename", summary: "Renamed the file")
        try controller.recordVerification(stepID: "rename", verified: true)
        XCTAssertEqual(controller.requestDismissal(), .stopExecution)

        let finalization = try controller.beginFinalization(outcome: .completed(stepsRun: 1))
        XCTAssertEqual(finalization.execution.lifecycle, .finalizing(.stopping))
        XCTAssertEqual(finalization.outcome, .blocked(reason: "stop was requested while finishing; completed actions were not undone"))
        XCTAssertEqual(finalization.execution.steps, ["Renamed the file"])
        XCTAssertEqual(finalization.execution.verificationResults, [true])
        XCTAssertEqual(controller.state, .executing(finalization.execution))
    }

    func testCompletionCannotSucceedBeforeStartingOrWhileApprovalIsPending() throws {
        for awaitingApproval in [false, true] {
            let controller = SessionController()
            try controller.wake(at: startedAt)
            try controller.startExecution(makeExecution())
            if awaitingApproval {
                try controller.setExecutionPhase(.running)
                try controller.awaitApproval(UUID())
            }

            let finalization = try controller.beginFinalization(outcome: .completed(stepsRun: 0))
            XCTAssertEqual(finalization.execution.lifecycle, .finalizing(.stopping))
            XCTAssertNil(finalization.execution.pendingApprovalID)
            XCTAssertEqual(finalization.outcome, .failed(
                stepSummary: "completion", reason: "completion arrived before execution was allowed to finish"
            ))
        }
    }

    func testCommittedFailedFinalizationCannotBeReportedAsCompleted() throws {
        let controller = SessionController()
        try controller.wake(at: startedAt)
        try controller.startExecution(makeExecution())
        try controller.setExecutionPhase(.running)
        _ = try controller.beginFinalization(
            outcome: .failed(stepSummary: "Typed action", reason: "fixture failure")
        )
        let committed = try controller.commitFinalization(
            taskID: taskID,
            outcome: .failed(stepSummary: "Typed action", reason: "fixture failure")
        )

        XCTAssertEqual(
            committed.outcome,
            .failed(stepSummary: "Typed action", reason: "fixture failure")
        )
        let activity = AgentActivityStripState()
        activity.apply(sessionState: controller.state)
        XCTAssertEqual(activity.phase, .failed)
        XCTAssertFalse(activity.stopIsAvailable)
        XCTAssertThrowsError(try controller.report(summary: "failed"))
        XCTAssertEqual(controller.state, .executing(committed.execution))
    }

    private func makeExecution(lifecycle: ExecutionLifecycle = .starting) -> ExecutionSessionState {
        ExecutionSessionState(
            taskID: taskID,
            goal: "Rename the selected file",
            startedAt: startedAt,
            appBundleID: "com.apple.finder",
            workspace: URL(fileURLWithPath: "/tmp/perry-session-controller-tests"),
            lifecycle: lifecycle
        )
    }
}
