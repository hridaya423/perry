import AppKit
import XCTest
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay
@testable import Perry

@MainActor
final class TalkCompletionTests: XCTestCase {
    private final class Input: TalkSpeechInput {
        let text: String
        let allowsSpeechPlan: Bool
        init(_ text: String = "Explain this", confirmed: Bool = false) {
            self.text = text
            self.allowsSpeechPlan = confirmed
        }
        var preparedSpeech: VerifiedPlanCompiler.Compiled? { allowsSpeechPlan ? VerifiedPlanCompiler.compile(text) : nil }
        func start() async throws {}
        func finalize() async -> (transcript: String, words: [SpokenWord]) { (text, []) }
        func cancel() {}
    }

    final class Output: TalkSpeechOutput, GuideSessionOutput, GuideSessionContext {
        private(set) var isSpeaking = false
        private var pending = 0
        var speechHeld = false { didSet { if !speechHeld && pending == 0 { isSpeaking = false } } }
        var stopped = 0
        func speak(_ sentence: String) {
            pending += 1
            isSpeaking = true
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(20))
                self.pending -= 1
                self.isSpeaking = self.pending > 0 || self.speechHeld
            }
        }
        func shutUp() { pending = 0; isSpeaking = false; stopped += 1 }
        func guideShowOverlay() {}
        func guideStopSpatialInput() {}
        func guideSetStatus(_ status: String) {}
        func guideSpeak(_ text: String, identity: GuideSpeechIdentity) {}
        func guidePlay(_ cue: SoundPlayer.Cue) {}
        func guidePresent(_ presentation: GuidePresentation) {}
        func guideSetBuddyState(_ state: PerryBuddyState) {}
        func guideInteractiveFrames() -> [CGRect] { [] }
        func guideShowFullPath(_ viewPlan: EverythingViewPlan) {}
        func guideClearPresentation() {}
        func guideTargetHint() -> ScreenTargetHint { ScreenTargetHint() }
        func guideAppBundleID(for targetHint: ScreenTargetHint) -> String? { targetHint.bundleID }
        func guideSpatialRegionDescription() -> String? { nil }
    }

    private struct Provider: ModelProvider {
        let id: ProviderID = .codex
        let displayName = "Test"
        let capabilities: ModelCapabilities = [.vision, .streaming]
        let reason: ModelStopReason?
        func warm() async {}
        func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
            AsyncThrowingStream { continuation in
                continuation.yield(.textDelta("A partial answer. "))
                if let reason { continuation.yield(.done(reason)) }
                continuation.finish()
            }
        }
    }

    private func execution(provider: any ModelProvider) throws -> (HomeController, AgentCoordinator, ThreadStore) {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let store = ThreadStore(directory: root)
        let home = HomeController()
        home.threadStore = store
        let router = ProviderRouter(providers: [provider])
        let coordinator = AgentCoordinator(
            provider: { try await router.route($0).provider }, host: PerryToolHost(executors: []),
            threads: store, consent: ToolConsentStore(directory: nil)
        )
        return (home, coordinator, store)
    }

    func testSpokenInputSurvivesCancellationWhileCaptureIsPending() async throws {
        let session = SessionController()
        let output = Output()
        let (home, coordinator, store) = try execution(provider: Provider(reason: .endTurn))
        let thread = try await store.upsert(PerryThread(draft: "Separate conversation draft"))
        home.homeModel.sidebarSelection = .thread(thread.id)
        home.homeModel.newConversationDraft = "Separate welcome draft"
        let capture = AsyncStream<Void>.makeStream()
        var dispatched = false
        let talk = TalkSession(
            sessionController: session, overlayState: PerryCursorState(), output: output,
            services: .init(makeInput: { Input("Keep my spoken request") }, output: output, capture: {
                for await _ in capture.stream { break }
                return GuideObservation(snapshot: AXSnapshot(appBundleID: "fixture.app", windowTitle: "Fixture", elements: []))
            }, acceptInput: { home.acceptInput($0, threadID: $1, contextKey: $2) }, run: {
                dispatched = true
                return home.runSpokenTurn($0, spatial: $1, coordinator: coordinator)
            }), tracer: PointerTraceRecorder(point: { .zero })
        )
        talk.keyDown()
        talk.holdCommitted()
        talk.keyUp()
        for _ in 0..<200 {
            if await store.thread(id: thread.id)?.waitingInputs?.first != nil { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        let saved = await store.thread(id: thread.id)
        XCTAssertEqual(saved?.waitingInputs?.map(\.text), ["Keep my spoken request"])
        XCTAssertEqual(saved?.draft, "Separate conversation draft")
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertFalse(dispatched)
        talk.cancel()
        capture.continuation.finish()
        await home.joinInputSaves()
        XCTAssertFalse(dispatched)
        XCTAssertEqual(home.homeModel.newConversationDraft, "Separate welcome draft")
        let afterCancellation = await store.thread(id: thread.id)
        XCTAssertEqual(afterCancellation?.waitingInputs?.count, 1)
        XCTAssertTrue(afterCancellation?.turns.isEmpty == true)
    }

    func testRequestStillRunsWithNoWindowToLookAt() async throws {
        let output = Output()
        var dispatched: AgentCoordinator.SpatialContext?
        let talk = TalkSession(
            sessionController: SessionController(), overlayState: PerryCursorState(), output: output,
            services: .init(
                makeInput: { Input("Open my browser") }, output: output,
                capture: { throw ScreenError.noTargetWindow },
                acceptInput: { text, id, _ in .init(threadID: id ?? UUID(), request: .init(text: text), saved: Task {}) },
                targetHint: { ScreenTargetHint(bundleID: "fixture.app", processID: 42) },
                run: { input, spatial in
                    dispatched = spatial
                    return (input.threadID, AsyncStream { $0.yield(.finished(.completed)); $0.finish() }, nil)
                }
            ),
            tracer: PointerTraceRecorder(point: { .zero })
        )
        defer { talk.cancel() }
        talk.keyDown()
        talk.holdCommitted()
        talk.keyUp()
        for _ in 0..<100 where dispatched == nil && talk.phase != .idle { try await Task.sleep(for: .milliseconds(10)) }
        let context = try XCTUnwrap(dispatched)
        XCTAssertEqual(context.target.processID, 42)
        XCTAssertNil(context.target.windowID)
    }

    func testReleaseKeepsListening250msBeforeFinalizing() async throws {
        final class TimedInput: TalkSpeechInput {
            var finalizedAt: ContinuousClock.Instant?
            func start() async throws {}
            func finalize() async -> (transcript: String, words: [SpokenWord]) {
                finalizedAt = .now
                return ("Explain this", [])
            }
            func cancel() {}
        }
        let input = TimedInput()
        let output = Output()
        let (home, coordinator, _) = try execution(provider: Provider(reason: .endTurn))
        let talk = TalkSession(
            sessionController: SessionController(), overlayState: PerryCursorState(), output: output,
            services: .init(makeInput: { input }, output: output, capture: {
                GuideObservation(snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: []))
            }, acceptInput: { home.acceptInput($0, threadID: $1, contextKey: $2) }, run: { home.runSpokenTurn($0, spatial: $1, coordinator: coordinator) }),
            tracer: PointerTraceRecorder(point: { .zero })
        )
        talk.keyDown()
        talk.holdCommitted()
        let released = ContinuousClock.now
        talk.keyUp()
        for _ in 0..<100 where input.finalizedAt == nil {
            try await Task.sleep(for: .milliseconds(10))
        }
        let finalizedAt = try XCTUnwrap(input.finalizedAt)
        XCTAssertGreaterThanOrEqual(finalizedAt - released, .milliseconds(250))
        talk.cancel()
    }

    func testKeyPressDuringSpeechPlaybackBargesIn() async throws {
        let controller = SessionController()
        let overlay = PerryCursorState()
        let output = Output()
        output.speechHeld = true
        let talk = TalkSession(
            sessionController: controller, overlayState: overlay, output: output,
            services: .init(makeInput: { Input() }, output: output, capture: {
                GuideObservation(snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: []))
            }, acceptInput: { text, id, _ in
                .init(threadID: id ?? UUID(), request: .init(text: text), saved: Task {})
            }, run: { input, _ in
                (input.threadID, AsyncStream { continuation in
                    continuation.yield(.textDelta("Done. "))
                    continuation.yield(.finished(.completed))
                    continuation.finish()
                }, nil)
            }), tracer: PointerTraceRecorder(point: { .zero })
        )
        talk.keyDown()
        talk.holdCommitted()
        talk.keyUp()
        for _ in 0..<200 {
            if case .talking(let state) = controller.state, state.turnCount == 1 { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        try await Task.sleep(for: .milliseconds(100))
        talk.keyDown()
        XCTAssertEqual(output.stopped, 1)
        XCTAssertFalse(output.isSpeaking)
        XCTAssertEqual(talk.phase, .listening)
        output.speechHeld = false
        talk.cancel()
    }

    func testOnlyCompletedAnswersAdvanceTalkAndOnboarding() async throws {
        let reasons: [ModelStopReason?] = [nil, .maxTokens, .cancelled, .other("incomplete"), .toolUse, .endTurn]
        for reason in reasons {
            let controller = SessionController()
            let overlay = PerryCursorState()
            let output = Output()
            let (home, coordinator, store) = try execution(provider: Provider(reason: reason))
            let talk = TalkSession(
                sessionController: controller, overlayState: overlay, output: output,
                services: .init(makeInput: { Input() }, output: output, capture: {
                    GuideObservation(snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: []), processID: 42, windowID: 7)
                }, acceptInput: { home.acceptInput($0, threadID: $1, contextKey: $2) }, run: { home.runSpokenTurn($0, spatial: $1, coordinator: coordinator) }),
                tracer: PointerTraceRecorder(point: { .zero })
            )
            var completed = 0
            talk.onTurnCompleted = { completed += 1 }
            talk.keyDown()
            talk.holdCommitted()
            talk.keyUp()
            for _ in 0..<200 where talk.phase != .idle {
                try await Task.sleep(for: .milliseconds(10))
            }
            XCTAssertEqual(talk.phase, .idle)
            guard case .talking(let state) = controller.state else { return XCTFail("Expected Talk state") }
            let succeeded = reason == .endTurn
            XCTAssertEqual(completed, succeeded ? 1 : 0)
            XCTAssertEqual(state.turnCount, succeeded ? 1 : 0)
            XCTAssertFalse(state.isWorking)
            XCTAssertEqual(state.transcript, "Explain this")
            XCTAssertTrue(state.answerText?.contains("partial answer") == true)
            guard case .thread(let id) = home.homeModel.sidebarSelection else { return XCTFail("Missing shared conversation") }
            let saved = await store.thread(id: id)
            XCTAssertEqual(saved?.turns.count, 1)
            XCTAssertEqual(saved?.turns.last?.outcome, succeeded ? .completed : (reason == .cancelled ? .interrupted : .failed))
            XCTAssertEqual(saved?.draft, succeeded ? "" : "Explain this")
            XCTAssertEqual(home.homeModel.threads.first?.id, id)
            if !succeeded {
                XCTAssertNotEqual(overlay.buddyState, .success)
                XCTAssertFalse(output.isSpeaking)
            }
            talk.cancel()
        }
    }

    private func planTarget() -> ScreenTargetHint {
        ScreenTargetHint(bundleID: "fixture.app", processID: 42, windowID: 73, windowTitle: "Fixture")
    }

    private func planObservation() -> GuideObservation {
        GuideObservation(
            snapshot: AXSnapshot(appBundleID: "fixture.app", windowTitle: "Fixture", elements: []),
            processID: 42, windowID: 73
        )
    }

    func testOnlyConfirmedSpeechCanPrepareWhileSaving() async throws {
        let target = planTarget()
        let observation = planObservation()
        let goal = "Set city to Oslo"
        for confirmed in [true, false] {
            let save = AsyncStream<Void>.makeStream()
            let read = AsyncStream<Void>.makeStream()
            let output = Output()
            var prepared: [String] = []
            var dispatched: AgentCoordinator.SpatialContext?
            let talk = TalkSession(
                sessionController: SessionController(), overlayState: PerryCursorState(), output: output,
                services: .init(
                    makeInput: { Input(goal, confirmed: confirmed) }, output: output,
                    capture: { observation },
                    acceptInput: { text, id, _ in
                        .init(threadID: id ?? UUID(), request: .init(text: text), saved: Task {
                            for await _ in save.stream { break }
                        })
                    },
                    targetHint: { target },
                    run: { input, spatial in
                        dispatched = spatial
                        return (input.threadID, AsyncStream { continuation in
                            continuation.yield(.finished(.completed))
                            continuation.finish()
                        }, nil)
                    },
                    preparePlan: { command, context, _, _ in
                        prepared.append(command.goal)
                        XCTAssertEqual(context.target, target)
                        for await _ in read.stream { break }
                        return nil
                    }
                ),
                tracer: PointerTraceRecorder(point: { .zero })
            )
            defer {
                save.continuation.finish()
                read.continuation.finish()
                talk.cancel()
            }
            talk.keyDown()
            talk.holdCommitted()
            talk.keyUp()
            if confirmed {
                for _ in 0..<200 where prepared.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
                XCTAssertEqual(prepared, [goal])
                XCTAssertNil(dispatched)
            }
            save.continuation.finish()
            for _ in 0..<200 where dispatched == nil { try await Task.sleep(for: .milliseconds(10)) }
            let context = try XCTUnwrap(dispatched)
            XCTAssertEqual(context.allowsSpeechPlan, confirmed)
            XCTAssertEqual(context.preparedPlan?.command.goal, confirmed ? goal : nil)
            XCTAssertEqual(prepared, confirmed ? [goal] : [])
        }
    }
}
