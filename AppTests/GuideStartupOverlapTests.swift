import AppKit
import XCTest
import PerryCore
import PerryGuide
import PerryOverlay
@testable import Perry

@MainActor
final class GuideStartupOverlapTests: XCTestCase {
    private final class Output: GuideSessionOutput, GuideSessionContext {
        var spatialReads = 0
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
        func guideClearFullPath() {}
        func guideTargetHint() -> ScreenTargetHint { ScreenTargetHint() }
        func guideAppBundleID(for targetHint: ScreenTargetHint) -> String? { targetHint.bundleID }
        func guideSpatialRegionDescription() -> String? { spatialReads += 1; return nil }
    }

    func testPlanningContextIsPreparedWhileTheWindowIsStillBeingCaptured() async throws {
        let session = SessionController()
        let output = Output()
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        var readsWhenCaptureBegan: Int?
        let guide = GuideSessionCoordinator(
            sessionController: session, workers: ScreenWorkerService(),
            transcriptStore: TranscriptStore(directory: root), memoryStore: MemoryStore(storageDirectory: root),
            output: output, context: output,
            fullGuideCaptureLoader: { _, _ in
                for _ in 0..<5 { await Task.yield() }
                readsWhenCaptureBegan = output.spatialReads
                throw CocoaError(.fileReadUnknown)
            }
        )
        let task = try XCTUnwrap(guide.startGuiding(
            goal: "show me everything",
            targetHint: ScreenTargetHint(bundleID: "fixture.editor", processID: 42, windowID: 73, windowTitle: "Orchid"),
            full: true
        ))
        _ = await task.value
        XCTAssertEqual(readsWhenCaptureBegan, 1, "context must be gathered alongside capture, not after it")
        XCTAssertEqual(output.spatialReads, 1, "a failed capture must not gather context a second time")
        guide.prepareForTermination()
        await guide.joinAfterWorkerShutdown()
    }

    func testPrefetchedContextIsReusedOnlyForTheSameApp() async throws {
        let session = SessionController()
        let output = Output()
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let guide = GuideSessionCoordinator(
            sessionController: session, workers: ScreenWorkerService(),
            transcriptStore: TranscriptStore(directory: root), memoryStore: MemoryStore(storageDirectory: root),
            output: output, context: output
        )
        let prefetch = guide.prefetchPlanningContext(appBundleID: "fixture.editor")
        _ = await guide.planningContext(appBundleID: "fixture.editor", prefetch: prefetch)
        XCTAssertEqual(output.spatialReads, 1)
        _ = await guide.planningContext(appBundleID: "fixture.other", prefetch: prefetch)
        XCTAssertEqual(output.spatialReads, 2, "a different window's app must get its own memory")
    }

    func testExplanationWaitsForSpeechThatStartsLateThenReads() async throws {
        let start = ContinuousClock.now
        let speaking = SpeechClock(startsAfter: .milliseconds(120), lastsFor: .milliseconds(120))
        try await GuideSessionCoordinator.awaitExplanationSettled(
            isSpeaking: { speaking.isSpeaking },
            speechStartGrace: .milliseconds(400),
            reading: .milliseconds(100)
        )
        XCTAssertGreaterThanOrEqual(ContinuousClock.now - start, .milliseconds(320), "late speech plus reading time must both be waited out")
    }

    func testExplanationWithoutSpeechOnlyPaysTheGraceAndReading() async throws {
        let start = ContinuousClock.now
        try await GuideSessionCoordinator.awaitExplanationSettled(
            isSpeaking: { false },
            speechStartGrace: .milliseconds(100),
            reading: .milliseconds(50)
        )
        XCTAssertGreaterThanOrEqual(ContinuousClock.now - start, .milliseconds(150))
    }

    func testExplanationWaitIsCancellable() async throws {
        let task = Task { @MainActor in
            try await GuideSessionCoordinator.awaitExplanationSettled(isSpeaking: { true }, speechStartGrace: .seconds(10), reading: .seconds(10))
        }
        try await Task.sleep(for: .milliseconds(50))
        task.cancel()
        do {
            try await task.value
            XCTFail("cancelled narration wait must throw")
        } catch is CancellationError {}
    }

    private final class SpeechClock {
        let begin = ContinuousClock.now
        let startsAfter: Duration
        let lastsFor: Duration
        init(startsAfter: Duration, lastsFor: Duration) {
            self.startsAfter = startsAfter
            self.lastsFor = lastsFor
        }
        var isSpeaking: Bool {
            let elapsed = ContinuousClock.now - begin
            return elapsed >= startsAfter && elapsed < startsAfter + lastsFor
        }
    }
}
