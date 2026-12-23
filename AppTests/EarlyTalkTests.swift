import PerryBrain
import PerryGuide
import PerryOverlay
import XCTest
@testable import Perry

@MainActor
final class EarlyTalkTests: XCTestCase {
    private final class Output: GuideSessionOutput {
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
    }

    private final class Voice: TalkSpeechOutput {
        var isSpeaking = false
        func speak(_ sentence: String) {}
        func shutUp() {}
    }

    private final class Input: TalkSpeechInput {
        var onHeard: ((String) -> Void)?
        var onStreamed: ((String) -> Void)?
        var final = "", allowsSpeechPlan = true, isPausing = false
        func startIfReady() throws -> Bool { true }
        func start() async throws {}
        func drainAfterRelease() async throws {}
        func finalize() async -> (transcript: String, words: [SpokenWord]) { (final, []) }
        func cancel() {}
    }

    private let input = Input(), output = Output(), session = SessionController()
    private var asked: [String] = [], ran: [(said: String, early: [String])] = [], pins = 0
    private var planned: [String] = [], askedAhead: [String] = [], canPlan = true
    private var cut: [String] = [], planningTakes: Duration = .zero, runTakes: Duration = .zero
    private var gate: (() async -> Void)?, answers: [String: EarlySteps.Outcome] = [:], steerable = false
    /// The session only holds these weakly.
    private var kept: TalkSession?

    private func talk() -> TalkSession {
        var services = TalkSession.Services(
            makeInput: { self.input }, output: Voice(),
            capture: {
                GuideObservation(
                    snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: []), processID: 42,
                    windowID: 7, connectionGeneration: 1, windowBounds: AXElementFrame(x: 0, y: 0, width: 800, height: 600), observationID: "1"
                )
            },
            acceptInput: { text, id, _ in .init(threadID: id ?? UUID(), request: .init(text: text), saved: Task {}) },
            run: { input, spatial in
                self.ran.append((input.request.text, spatial?.early.map(\.step) ?? []))
                let takes = self.runTakes
                return (input.threadID, AsyncStream { stream in
                    Task {
                        if takes > .zero { try? await Task.sleep(for: takes) }
                        stream.yield(.textDelta("Done.")); stream.yield(.finished(.completed)); stream.finish()
                    }
                }, nil)
            }
        )
        services.actEarly = { step, _ in
            self.asked.append(step)
            await self.gate?()
            return self.answers[step] ?? .done("Did \(step).")
        }
        services.targetHint = { ScreenTargetHint(bundleID: "com.example.Editor", processID: 42, windowID: 7, windowTitle: "Document") }
        services.planAhead = { goal, _, isFinal in
            guard !isFinal else { return self.canPlan }
            self.planned.append(goal)
            if self.planningTakes > .zero {
                try? await Task.sleep(for: self.planningTakes)
                if Task.isCancelled { self.cut.append(goal) }
            }
            return self.canPlan
        }
        services.askAhead = { goal, _ in self.askedAhead.append(goal) }
        services.repin = { self.pins += 1 }
        services.hasSteerableTasks = { self.steerable }
        let talk = TalkSession(sessionController: session, overlayState: PerryCursorState(), output: output, services: services)
        kept = talk
        talk.keyDown()
        talk.holdCommitted()
        return talk
    }

    private func finish(_ talk: TalkSession, saying final: String) async {
        input.final = final
        talk.keyUp()
        await talk.turnTask?.value
    }

    private func pause(_ milliseconds: Int = 250) async { try? await Task.sleep(for: .milliseconds(milliseconds)) }

    func testARiskyLastStepGoesThroughTheOrdinaryTurn() async {
        for risky in ["Click Delete", "Click Send", "Open Mail, click Send"] {
            asked = []
            ran = []
            await finish(talk(), saying: risky)
            XCTAssertEqual(asked, [], risky)
            XCTAssertEqual(ran.map(\.early), [[]], risky)
        }
    }

    func testNothingIsPressedOnReleaseWhenTheWordsOrTheirTargetAreInDoubt() async {
        steerable = true
        await finish(talk(), saying: "Click Alarms")
        XCTAssertEqual(asked, [], "The words may be for the task that is running")
        steerable = false
        input.allowsSpeechPlan = false
        await finish(talk(), saying: "Click Alarms")
        XCTAssertEqual(asked, [], "The recognizer never settled on these words")
        input.allowsSpeechPlan = true
        await finish(talk(), saying: "Click Alarms, no wait, click Timers")
        XCTAssertEqual(asked, [])
    }

    func testCancellingTheHoldStopsEverything() async {
        gate = { await self.pause(300) }
        let talk = talk()
        input.onHeard?("Open Clock, go to the stopwatch and start it")
        await pause()
        talk.holdCancelled()
        await pause(400)
        XCTAssertEqual(asked, ["open clock"])
        XCTAssertTrue(ran.isEmpty)
        XCTAssertEqual(pins, 0)

        gate = nil
        talk.keyDown()
        talk.holdCommitted()
        await finish(talk, saying: "Open Calendar")
        XCTAssertEqual(ran.map(\.early), [["open calendar"]], "A new request must not inherit steps from a cancelled one")
    }

    func testTakingItBackOrSteeringATaskActsOnNothing() async {
        let talk = talk()
        input.onHeard?("Open Clock, go to the stopwatch")
        input.onHeard?("Open Clock, go to the stopwatch, no wait")
        await pause()
        XCTAssertEqual(asked, [])
        steerable = true
        input.onHeard?("Open Clock, go to the stopwatch")
        await pause()
        XCTAssertEqual(asked, [])
        talk.cancel()
    }
}
