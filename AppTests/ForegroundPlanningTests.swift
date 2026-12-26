import Foundation
import AppKit
import XCTest
import PerryOverlay
import SwiftUI
import PerryCore
import PerryBrain
import PerryGuide
import PerryRuntimes
@testable import Perry

@MainActor
final class ForegroundPlanningTests: XCTestCase {
    func testProductionAgentStopPreservesPartialAnswerWithoutReportingSuccess() async throws {
        let directory = try makeTemporaryDirectory()
        let controller = makeWakingController(directory: directory, session: SessionController())
        let store = ThreadStore(directory: directory.appendingPathComponent("agent-threads"))
        let gate = FinalizationGate()
        let provider = ForegroundAnswerProvider(reason: .endTurn, waitAfterFirstText: { await gate.pause() })
        let coordinator = AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: []),
            threads: store, consent: ToolConsentStore(directory: nil)
        )
        controller.subsystems.foreground.agentCoordinator = coordinator
        let run = Task { try await controller.subsystems.foreground.debugRun(goal: "Read the synthetic fixture") }
        await gate.waitForEntry()
        let displayed = await waitUntil { controller.transcriptPreview == "The fixture " }
        XCTAssertTrue(displayed)
        controller.subsystems.foreground.cancel()
        await gate.release()
        let outcome = try await run.value
        guard case .blocked = outcome else { return XCTFail("Stopped execution must not complete") }
        let history = await TranscriptStore(directory: directory).snapshot()
        XCTAssertEqual(history.first?.outcome, .stopped)
        let conversations = await store.list()
        XCTAssertEqual(conversations.first?.turns.first?.answer, "The fixture ")
        XCTAssertEqual(conversations.first?.turns.first?.outcome, .interrupted)
        XCTAssertEqual(conversations.first?.draft, "Read the synthetic fixture")
        XCTAssertNil(conversations.first?.pendingTurn)
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
        XCTAssertFalse(controller.subsystems.foreground.supervisorActive)
        controller.dismiss()
    }

    func testBirdLeavesAfterAFinishedFailedOrStoppedTaskAndTheNextRequestBringsItBack() async throws {
        for ending in ["finished", "failed", "stopped"] {
            let directory = try makeTemporaryDirectory()
            let controller = makeWakingController(directory: directory, session: SessionController())
            controller.overlayRetirementDelay = .milliseconds(50)
            let gate = FinalizationGate()
            var provider = ForegroundAnswerProvider(reason: ending == "failed" ? nil : .endTurn)
            if ending == "stopped" { provider.waitAfterFirstText = { await gate.pause() } }
            installAgentRunner(on: controller, directory: directory, provider: provider)
            controller.showOverlayForMarks()
            let run = Task { try await controller.subsystems.foreground.debugRun(goal: "Read the synthetic fixture") }
            if ending == "stopped" {
                await gate.waitForEntry()
                controller.subsystems.foreground.cancel()
                await gate.release()
            }
            _ = try await run.value
            controller.subsystems.voice.shutUp()

            let left = await waitUntil { !controller.subsystems.overlayManager.isShowingOverlay() }
            XCTAssertTrue(left, ending)
            XCTAssertTrue(controller.sessionController.beginInvokingIfNeeded())
            XCTAssertTrue(controller.subsystems.overlayManager.isShowingOverlay(), ending)
            controller.dismiss()
        }
    }

    func testBirdStaysAfterATaskWhileItIsStillNeeded() async throws {
        let controller = makeWakingController(directory: try makeTemporaryDirectory(), session: SessionController())
        controller.overlayRetirementDelay = .milliseconds(20)
        let overlay = controller.subsystems.overlayState
        let question = UUID()
        let mark = PerryGuidanceOverlay.rectangle(rect: CGRect(x: 0, y: 0, width: 10, height: 10))
        let needs: [(String, () -> Void, () -> Void)] = [
            ("talking", { overlay.voiceState = .listening }, { overlay.voiceState = .idle }),
            ("new request", { _ = controller.sessionController.beginInvokingIfNeeded() }, { _ = controller.sessionController.requestDismissal() }),
            ("question", { NotchPresentation.shared.present(id: question, priority: .approval, content: EmptyView()) }, { NotchPresentation.shared.remove(question) }),
            ("marks", { overlay.visualGuidanceOverlays = [mark] }, { overlay.visualGuidanceOverlays = [] }),
            ("pointing", { overlay.detectedElementScreenLocation = .zero }, { overlay.detectedElementScreenLocation = nil })
        ]
        for (name, begin, end) in needs {
            controller.showOverlayForMarks()
            begin()
            controller.retireOverlayAfterTask()
            try await Task.sleep(for: .milliseconds(50))
            XCTAssertTrue(controller.subsystems.overlayManager.isShowingOverlay(), name)
            end()
            let left = await waitUntil { !controller.subsystems.overlayManager.isShowingOverlay() }
            XCTAssertTrue(left, name)
        }
    }

    func testUnsavedAskGuideRequestRemainsAvailableAndCannotCapture() async throws {
        let directory = try makeTemporaryDirectory()
        try Data("Storage unavailable".utf8).write(to: directory.appendingPathComponent("Threads"))
        let session = SessionController()
        var captured = false
        let controller = makeController(directory: directory, fullGuideCaptureLoader: { _, _ in
            captured = true
            throw FullGuidePlannerError.failed
        }, session: session)
        try session.wake()
        try session.startAsk(AskSessionState(id: UUID(), startedAt: Date(), question: "Explain this"))
        let request = "show me everything save document"
        controller.debugDispatch(request)
        let failed = await waitUntil { controller.subsystems.homeController.homeModel.unsavedInputs.contains { $0.request.text == request } }
        XCTAssertTrue(failed)
        guard case .asking(let ask) = session.state else { return XCTFail("Lost the unsaved request") }
        XCTAssertEqual(ask.pendingGuideRequest?.text, request)
        XCTAssertFalse(captured)
        XCTAssertEqual(controller.subsystems.guideCoordinator.debugGuideScopeCount, 0)
    }

    func testSystemSleepHandsAnActiveRunToTheUser() async throws {
        let directory = try makeTemporaryDirectory()
        let gate = FinalizationGate()
        let controller = makeWakingController(
            directory: directory,
            session: SessionController()
        )
        installAgentRunner(
            on: controller,
            directory: directory,
            provider: ForegroundAnswerProvider(
                reason: .endTurn,
                waitAfterFirstText: { await gate.pause() }
            )
        )
        defer { Task { await gate.release() } }

        controller.subsystems.foreground.start(goal: "hold at the prompt")
        let running = await waitUntil(timeout: .seconds(10)) {
            guard case .executing(let execution) = controller.sessionState else { return false }
            return execution.lifecycle == .running
        }
        XCTAssertTrue(running, "run never reached .executing — state: \(controller.sessionState)")

        NSWorkspace.shared.notificationCenter.post(
            name: NSWorkspace.willSleepNotification,
            object: nil
        )
        let handedOff = await waitUntil {
            guard case .executing(let execution) = controller.sessionState else { return false }
            return execution.lifecycle == .paused
        }
        XCTAssertTrue(handedOff, "sleep did not settle the run — state: \(controller.sessionState)")

        controller.dismiss()
        await gate.release()
        await controller.subsystems.foreground.joinStartTask()
    }

    func testStoppingDuringForegroundFinalizationReportsStopped() async throws {
        let directory = try makeTemporaryDirectory()
        let gate = FinalizationGate()
        let controller = makeWakingController(
            directory: directory,
            session: SessionController(),
            finalizationBarrier: { await gate.pause() }
        )
        installAgentRunner(on: controller, directory: directory)

        let operation = Task {
            try await controller.subsystems.foreground.debugRun(goal: "stop during finalization")
        }
        await gate.waitForEntry()
        controller.subsystems.foreground.debugInvokeActivityStop()
        await gate.release()

        let outcome = try await operation.value
        XCTAssertEqual(
            outcome,
            .blocked(reason: "stop was requested while finishing; completed actions were not undone")
        )
        guard case .reporting(let report) = controller.sessionState else {
            return XCTFail("expected a stopped report")
        }
        XCTAssertEqual(report.outcome, .stopped)
        XCTAssertEqual(controller.subsystems.foreground.debugActivityState.title, "Stopped")
    }

    func testErasureClosesAllGuideScopesAndSuppressesDismissedScopeHistory() async throws {
        let directory = try makeTemporaryDirectory()
        let gate = FullGuidePlannerGate()
        let capture = ScreenCapturedWindow.debugFixture(snapshot: AXSnapshot(
            appBundleID: "fixture.app",
            windowTitle: "Fixture window",
            elements: [
                AXElement(
                    stableID: "save",
                    role: .button,
                    label: "Save",
                    frame: AXElementFrame(x: 20, y: 20, width: 80, height: 30),
                    isActionable: true
                )
            ]
        ))
        let controller = makeController(
            directory: directory,
            fullGuideCaptureLoader: { _, _ in capture },
            fullGuidePlanner: { goal, observation, context in
                try await gate.plan(goal: goal, observation: observation, context: context)
            }
        )

        let firstRun = Task { @MainActor in
            await controller.showEverything(goal: "first")
        }
        await gate.waitForFirstEntry()
        controller.dismiss()
        let replacementRun = Task { @MainActor in
            await controller.showEverything(goal: "replacement")
        }
        let replacementStarted = await waitUntil {
            guard case .guiding(let guide) = controller.sessionState else { return false }
            return guide.goal == "replacement"
        }
        XCTAssertTrue(replacementStarted)

        let erasure = Task { @MainActor in
            await controller.subsystems.guideCoordinator.stopForErasure()
        }
        await gate.releaseFirst()
        await erasure.value
        await firstRun.value
        await replacementRun.value

        XCTAssertEqual(controller.subsystems.guideCoordinator.debugGuideScopeCount, 0)
        let history = await TranscriptStore(directory: directory).snapshot()
        XCTAssertEqual(history.count, 0)
    }

    func testVoiceDispatchStopStopsTheTask() async throws {
        let directory = try makeTemporaryDirectory()
        let gate = FinalizationGate()
        let coordinator = makeHeldRunCoordinator(directory: directory, gate: gate)
        let controller = makeController(directory: directory)
        controller.subsystems.agentCoordinator = coordinator
        controller.subsystems.foreground.agentCoordinator = coordinator
        defer { Task { await gate.release() } }

        controller.subsystems.foreground.start(goal: "rename the downloads")
        let execution = try await waitForRunningExecution(controller)

        controller.debugDispatch("stop", voiceTaskScope: execution.taskID)
        guard case .executing(let stopping) = controller.sessionState else {
            return XCTFail("spoken stop dropped the session outright — state: \(controller.sessionState)")
        }
        XCTAssertEqual(stopping.lifecycle, .stopping)
        XCTAssertFalse(controller.sessionStatus.contains("Steering"), "stop was steered into the run instead of stopping it")

        await gate.release()
        await controller.subsystems.foreground.joinStartTask()
        if case .executing = controller.sessionState {
            XCTFail("run never settled after spoken stop — state: \(controller.sessionState)")
        }
        controller.dismiss()
    }

    func testVoiceDispatchDuringApprovalCannotAcceptOrSteer() async throws {
        let directory = try makeTemporaryDirectory()
        let gate = FinalizationGate()
        let session = SessionController()
        let coordinator = makeHeldRunCoordinator(directory: directory, gate: gate)
        let controller = makeController(directory: directory, session: session)
        controller.subsystems.agentCoordinator = coordinator
        controller.subsystems.foreground.agentCoordinator = coordinator
        defer { Task { await gate.release() } }

        controller.subsystems.foreground.start(goal: "perform the fixture task")
        let execution = try await waitForRunningExecution(controller)
        try session.awaitApproval(UUID(), actionSummary: "Send the report")

        controller.debugDispatch("yes, go ahead", voiceTaskScope: execution.taskID)
        guard case .executing(let stillAwaiting) = controller.sessionState else {
            return XCTFail("spoken approval disturbed the session — state: \(controller.sessionState)")
        }
        if case .awaitingApproval = stillAwaiting.lifecycle {} else {
            XCTFail("spoken approval was accepted or bypassed — lifecycle: \(stillAwaiting.lifecycle)")
        }
        XCTAssertFalse(controller.sessionStatus.contains("Steering"))

        controller.debugDispatch("stop", voiceTaskScope: execution.taskID)
        if case .executing(let stopping) = controller.sessionState {
            XCTAssertEqual(stopping.lifecycle, .stopping)
        } else {
            XCTFail("spoken stop during approval dropped the session — state: \(controller.sessionState)")
        }

        await gate.release()
        await controller.subsystems.foreground.joinStartTask()
        controller.dismiss()
    }

    private func makeHeldRunCoordinator(directory: URL, gate: FinalizationGate) -> AgentCoordinator {
        AgentCoordinator(
            provider: { _ in ForegroundAnswerProvider(reason: .endTurn, waitAfterFirstText: { await gate.pause() }) },
            host: PerryToolHost(executors: []),
            threads: ThreadStore(directory: directory.appendingPathComponent("Threads")),
            consent: ToolConsentStore(directory: nil)
        )
    }

    private func waitForRunningExecution(_ controller: AppController) async throws -> ExecutionSessionState {
        let running = await waitUntil(timeout: .seconds(10)) {
            guard case .executing(let execution) = controller.sessionState else { return false }
            return execution.lifecycle == .running
        }
        XCTAssertTrue(running, "run never reached .running — state: \(controller.sessionState)")
        let execution: ExecutionSessionState?
        if case .executing(let current) = controller.sessionState {
            execution = current
        } else {
            execution = nil
        }
        return try XCTUnwrap(execution)
    }

    private func makeController(
        directory: URL,
        finalizationBarrier: (@MainActor () async -> Void)? = nil,
        finalizationPersistenceBarrier: (@Sendable () async -> Void)? = nil,
        fullGuideCaptureLoader: (@MainActor (ScreenWorkerHandle, ScreenTargetHint?) async throws -> ScreenCapturedWindow)? = nil,
        fullGuideContinuationBarrier: (@MainActor (UUID) async -> Void)? = nil,
        fullGuidePlanner: (@MainActor (String, GuideObservation, GuideContext) async throws -> [GuideStep])? = nil,
        typedVerifier: (any TypedActionVerifier)? = nil,
        askUser: (@Sendable (String, [String]) async throws -> Void)? = nil,
        screenContextLoader: EnvironmentProbe.ScreenContextLoader? = nil,
        session: SessionController? = nil,
        confirmer: (any Confirmer)? = nil
    ) -> AppController {
        let setup = RuntimeSetupSnapshot(summary: "Typed foreground fixture", records: [])
        let planner: any GuidePlanner
        if let fullGuidePlanner {
            planner = FixturePathPlanner(path: fullGuidePlanner)
        } else {
            planner = AXGuidePlanner()
        }
        return AppController.testing(directory: directory, session: session) {
            $0.runtimeSetupLoader = { setup }
            $0.permissionSnapshotLoader = {
                PerryPermissionSnapshot(
                    accessibility: true,
                    screenRecording: .granted,
                    microphone: .granted
                )
            }
            $0.fullGuideCaptureLoader = fullGuideCaptureLoader
            $0.fullGuideContinuationBarrier = fullGuideContinuationBarrier
            $0.guidePlanner = planner
            $0.finalizationBarrier = finalizationBarrier
            $0.finalizationPersistenceBarrier = finalizationPersistenceBarrier
            $0.screenContextLoader = screenContextLoader ?? { _, _ in
                (
                    ScreenContext(
                        frontAppBundleID: "fixture.app",
                        frontWindowTitle: "Fixture window",
                        screenshotReferenceID: "screen:fixture",
                        screenshotCoordinateSpace: .windowPixels
                    ),
                    nil
                )
            }
            $0.typedVerifier = typedVerifier
            $0.notifier = ForegroundNotifier()
            $0.confirmer = confirmer ?? ApprovingConfirmer()
            $0.askUser = askUser ?? { _, _ in }
        }
    }

    private func waitUntil(
        timeout: Duration = .seconds(3),
        condition: @escaping @MainActor () async -> Bool
    ) async -> Bool {
        let deadline = ContinuousClock.now.advanced(by: timeout)
        while ContinuousClock.now < deadline {
            if await condition() { return true }
            do {
                try await Task.sleep(
                    until: min(deadline, ContinuousClock.now.advanced(by: .milliseconds(10))),
                    clock: .continuous
                )
            } catch {
                return false
            }
        }
        return await condition()
    }

    private func makeWakingController(
        directory: URL,
        session: SessionController,
        finalizationBarrier: (@MainActor () async -> Void)? = nil,
        finalizationPersistenceBarrier: (@Sendable () async -> Void)? = nil
    ) -> AppController {
        let inspector = RuntimeInventoryInspector(
            readDirectProvider: { nil },
            commandLineProviders: []
        )
        return AppController.testing(directory: directory, session: session) {
            $0.runtimeSetupLoader = { try await inspector.inspect() }
            $0.permissionSnapshotLoader = {
                PerryPermissionSnapshot(
                    accessibility: true,
                    screenRecording: .granted,
                    microphone: .granted
                )
            }
            $0.finalizationBarrier = finalizationBarrier
            $0.finalizationPersistenceBarrier = finalizationPersistenceBarrier
            $0.screenContextLoader = { _, _ in
                (
                    ScreenContext(
                        frontAppBundleID: "fixture.app",
                        frontWindowTitle: "Fixture window",
                        screenshotReferenceID: "screen:fixture",
                        screenshotCoordinateSpace: .windowPixels
                    ),
                    nil
                )
            }
            $0.notifier = ForegroundNotifier()
            $0.confirmer = ApprovingConfirmer()
        }
    }

    private func installAgentRunner(
        on controller: AppController,
        directory: URL,
        provider: any ModelProvider = ForegroundAnswerProvider(reason: .endTurn)
    ) {
        controller.subsystems.foreground.agentCoordinator = AgentCoordinator(
            provider: { _ in provider },
            host: PerryToolHost(executors: []),
            threads: ThreadStore(directory: directory.appendingPathComponent("agent-threads")),
            consent: ToolConsentStore(directory: nil)
        )
    }
}

private struct FixturePathPlanner: GuidePlanner {
    let path: @MainActor (String, GuideObservation, GuideContext) async throws -> [GuideStep]

    func nextStep(goal: String, observation: GuideObservation, progress: GuideProgress, context: GuideContext) async throws -> GuideDecision {
        try await AXGuidePlanner().nextStep(goal: goal, observation: observation, progress: progress, context: context)
    }

    func visiblePath(goal: String, observation: GuideObservation, context: GuideContext) async throws -> [GuideStep] {
        try await path(goal, observation, context)
    }
}

private enum FullGuidePlannerError: Error, LocalizedError {
    case failed

    var errorDescription: String? {
        "fixture full-guide planner failure"
    }
}

private actor FinalizationGate {
    private var entered = false
    private var entryContinuation: CheckedContinuation<Void, Never>?
    private var releaseContinuation: CheckedContinuation<Void, Never>?

    func pause() async {
        entered = true
        entryContinuation?.resume()
        entryContinuation = nil
        await withCheckedContinuation { continuation in
            releaseContinuation = continuation
        }
    }

    func waitForEntry() async {
        if entered { return }
        await withCheckedContinuation { continuation in
            entryContinuation = continuation
        }
    }

    func release() {
        releaseContinuation?.resume()
        releaseContinuation = nil
    }
}

private actor FullGuidePlannerGate {
    private var callCount = 0
    private var entryContinuation: CheckedContinuation<Void, Never>?
    private var releaseContinuation: CheckedContinuation<Void, Never>?

    func plan(goal: String, observation: GuideObservation, context: GuideContext) async throws -> [GuideStep] {
        callCount += 1
        if callCount == 1 {
            entryContinuation?.resume()
            entryContinuation = nil
            await withCheckedContinuation { continuation in
                releaseContinuation = continuation
            }
            throw FullGuidePlannerError.failed
        }
        return [
            GuideStep(
                instruction: "this one Save",
                target: .axElement(stableID: "save")
            ),
        ]
    }

    func waitForFirstEntry() async {
        if callCount > 0 { return }
        await withCheckedContinuation { continuation in
            entryContinuation = continuation
        }
    }

    func releaseFirst() {
        releaseContinuation?.resume()
        releaseContinuation = nil
    }
}

private struct ApprovingConfirmer: Confirmer {
    func requestConfirmation(_ request: ConfirmationRequest) async -> Bool { true }
}

private final class ForegroundNotifier: AppNotificationClient, @unchecked Sendable {
    func configure(
        onApprove: @escaping @MainActor @Sendable (TaskID, String, UUID) -> Void,
        onDeny: @escaping @MainActor @Sendable (TaskID, UUID) -> Void,
        onOpen: @escaping @MainActor @Sendable () -> Void
    ) {}

    func requestAuthorization() async -> Bool { true }

    func deliver(_ notification: TaskNotification) async {}
}

private struct ForegroundAnswerProvider: ModelProvider {
    let id: ProviderID = "fixture.foreground-answer"
    let displayName = "Fixture"
    let capabilities: ModelCapabilities = [.streaming]
    let reason: ModelStopReason?
    var waitAfterFirstText: (@Sendable () async -> Void)? = nil

    func warm() async {}

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                continuation.yield(.textDelta("The fixture "))
                await waitAfterFirstText?()
                guard !Task.isCancelled else {
                    continuation.finish(throwing: CancellationError())
                    return
                }
                continuation.yield(.textDelta("answer."))
                if let reason { continuation.yield(.done(reason)) }
                continuation.finish()
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

@MainActor
final class DoSummaryTests: XCTestCase {
    func testAFailedLastActionIsNotReportedAsDone() {
        XCTAssertEqual(
            ForegroundTaskController.doHeadline(actionsDone: 2, lastActionFailure: "ui.click Save failed: element is gone", answer: "Saved."),
            "I finished, but my last action failed: ui.click Save failed: element is gone."
        )
    }
}
