import AppKit
import XCTest
import PerryCore
import PerryGuide
import SwiftUI
@testable import Perry

@MainActor
final class InteractivePanelTests: XCTestCase {
    func testNotchCanActivateForKeyboardInput() {
        let panel = PerryPanel(frame: .zero, canBecomeKey: true)
        XCTAssertTrue(panel.canBecomeKey)
        XCTAssertFalse(panel.canBecomeMain)
        panel.close()
    }

    func testHomeOpensEachMigratedPageThroughNotch() {
        let controller = HomeController()
        var presented: [HomeModel.Selection?] = []
        controller.onOpenConversation = { presented.append(controller.homeModel.sidebarSelection) }
        let selections: [HomeModel.Selection] = [.history, .tasks, .settings, .whatsNew]
        for selection in selections { controller.openHome(selection: selection) }
        XCTAssertEqual(presented, selections.map(Optional.some))
    }

    func testRoutineReviewRemainsInNotchUntilClosed() {
        let presentation = NotchPresentation()
        let state = RoutineReviewState()
        state.presentReview(steps: [RoutineStep(summary: "Open a note", action: .click)])
        let id = UUID()
        presentation.present(id: id, priority: .routine, content: RoutineReviewView(state: state, onStopRecording: {}, onDiscard: {}, onSave: {}, onSaveAndTry: {}, onRun: {}))
        XCTAssertEqual(presentation.current?.priority, .routine)
        presentation.remove(id)
        XCTAssertNil(presentation.current)
    }

    func testCompleteErasureCancellationDoesNotConfirm() async {
        let presentation = NotchPresentation.shared
        let originalOnPresent = presentation.onPresent
        presentation.onPresent = nil
        let confirmation = CompleteErasurePrompt.makeConfirmation()
        defer { presentation.onPresent = originalOnPresent }
        let waiting = Task { await confirmation.confirm() }
        for _ in 0..<100 where !presentation.contains(confirmation.requestID) { await Task.yield() }
        XCTAssertTrue(presentation.contains(confirmation.requestID))
        confirmation.cancel()
        let confirmed = await waiting.value
        XCTAssertFalse(confirmed)
        XCTAssertFalse(presentation.contains(confirmation.requestID))
    }

    func testActivityRemainsAvailableWhileAnApprovalIsPresented() {
        let presentation = NotchPresentation()
        let state = AgentActivityStripState()
        let activityID = UUID()
        let strip = AgentActivityStripView(state: state, onPause: {}, onResume: {}, onStop: {}, onRetry: {}, onSteer: { _ in }, onTakeOver: {})
        presentation.present(id: activityID, priority: .activity, content: strip, reveal: state.isExpanded)
        let approvalID = UUID()
        presentation.present(id: approvalID, priority: .approval, content: Text("Approve"))
        presentation.present(id: activityID, priority: .activity, content: strip, reveal: state.isExpanded)
        XCTAssertEqual(presentation.current?.id, approvalID)
        presentation.remove(approvalID)
        XCTAssertEqual(presentation.current?.id, activityID)
        presentation.remove(activityID)
        XCTAssertNil(presentation.current)
    }

    func testActivityStripControlAvailabilityFollowsTaskPhaseAndRetryFinalization() {
        let state = AgentActivityStripState()

        XCTAssertFalse(state.steeringIsAvailable)
        XCTAssertFalse(state.stopIsAvailable)
        XCTAssertFalse(state.retryIsAvailable)

        state.phase = .starting
        XCTAssertFalse(state.steeringIsAvailable)
        XCTAssertTrue(state.stopIsAvailable)

        state.phase = .working
        XCTAssertTrue(state.steeringIsAvailable)
        XCTAssertTrue(state.stopIsAvailable)

        state.phase = .paused
        XCTAssertTrue(state.steeringIsAvailable)
        XCTAssertTrue(state.stopIsAvailable)

        state.phase = .confirming
        XCTAssertFalse(state.steeringIsAvailable)
        XCTAssertTrue(state.stopIsAvailable)

        state.phase = .verifying
        XCTAssertFalse(state.steeringIsAvailable)
        XCTAssertTrue(state.stopIsAvailable)

        state.phase = .failed
        XCTAssertFalse(state.stopIsAvailable)
        XCTAssertFalse(state.retryIsAvailable)

        state.canRetry = true
        XCTAssertTrue(state.retryIsAvailable)

        state.phase = .reporting
        XCTAssertFalse(state.retryIsAvailable)
    }

    func testActivityStripProjectsForegroundExecutionFromSessionState() throws {
        let session = SessionController()
        let taskID = UUID()
        let startedAt = Date(timeIntervalSince1970: 1_700_000_000)
        let stepStartedAt = startedAt.addingTimeInterval(2)
        let approvalID = UUID()

        try session.wake(at: startedAt)
        try session.startExecution(
            ExecutionSessionState(
                taskID: taskID,
                goal: "Rename the selected file",
                startedAt: startedAt,
                appBundleID: "com.apple.finder",
                workspace: URL(fileURLWithPath: "/tmp/perry-activity-projection"),
                lifecycle: .starting
            )
        )
        try session.setPlannedStepCount(2)
        try session.setExecutionPhase(.running)
        try session.recordExecutionStep(
            id: "rename",
            summary: "Rename the file",
            tier: .yellow,
            reversible: true,
            index: 1,
            startedAt: stepStartedAt
        )
        try session.awaitApproval(approvalID, actionSummary: "Send the renamed file", tier: .orange)

        let activity = AgentActivityStripState()
        activity.apply(sessionState: session.state)

        XCTAssertEqual(activity.phase, .confirming)
        XCTAssertEqual(activity.title, "Needs your OK")
        XCTAssertEqual(activity.detail, "Send the renamed file")
        XCTAssertEqual(activity.progress, 0.5)
        XCTAssertEqual(activity.tier, .orange)
        XCTAssertEqual(activity.startedAt, startedAt)
        XCTAssertEqual(activity.steps.map(\.summary), ["Rename the file"])
        XCTAssertEqual(activity.steps.first?.tier, .yellow)
        XCTAssertEqual(activity.steps.first?.timestamp, stepStartedAt)
    }
}
