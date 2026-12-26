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
        var isSpeaking = false, spoken: [String] = []
        func speak(_ sentence: String) { spoken.append(sentence) }
        func shutUp() {}
    }

    private final class Input: TalkSpeechInput {
        var onHeard: ((String) -> Void)?
        var onStreamed: ((String) -> Void)?
        var onLevel: (@Sendable (TimeInterval, Double) -> Void)?
        var final = "", allowsSpeechPlan = true, isPausing = false, isOn = false
        func startIfReady() throws -> Bool { isOn = true; return true }
        func start() async throws {}
        func drainAfterRelease() async throws {}
        func finalize() async -> (transcript: String, words: [SpokenWord]) { isOn = false; return (final, []) }
        func cancel() { isOn = false }
    }

    private let input = Input(), voice = Voice(), output = Output(), session = SessionController()
    private var asked: [String] = [], ran: [(said: String, early: [String])] = [], pins = 0
    private var planned: [String] = [], askedAhead: [String] = [], canPlan = true
    private var cut: [String] = [], planningTakes: Duration = .zero, runTakes: Duration = .zero
    private var hasWindow = true
    private var gate: (() async -> Void)?, answers: [String: EarlySteps.Outcome] = [:], steerable = false, reply = "Done."
    /// The session only holds these weakly.
    private var kept: TalkSession?

    private func talk() -> TalkSession {
        let talk = idleTalk()
        talk.keyDown()
        talk.holdCommitted()
        return talk
    }

    private func idleTalk() -> TalkSession {
        var services = TalkSession.Services(
            makeInput: { self.input }, output: voice,
            capture: {
                guard self.hasWindow else { throw ScreenError.noTargetWindow }
                return GuideObservation(
                    snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: []), processID: 42,
                    windowID: 7, windowBounds: AXElementFrame(x: 0, y: 0, width: 800, height: 600), observationID: "1"
                )
            },
            acceptInput: { text, id, _ in .init(threadID: id ?? UUID(), request: .init(text: text), saved: Task {}) },
            run: { input, spatial in
                self.ran.append((input.request.text, spatial?.early.map(\.step) ?? []))
                let takes = self.runTakes
                return (input.threadID, AsyncStream { stream in
                    Task {
                        if takes > .zero { try? await Task.sleep(for: takes) }
                        stream.yield(.textDelta(self.reply)); stream.yield(.finished(.completed)); stream.finish()
                    }
                }, nil)
            }
        )
        services.actEarly = { step, _ in
            self.asked.append(step)
            await self.gate?()
            return self.answers[step] ?? .done("Did \(step).")
        }
        services.targetHint = { ScreenTargetHint(bundleID: "com.example.Editor", processID: 42, windowID: self.hasWindow ? 7 : nil, windowTitle: self.hasWindow ? "Document" : nil) }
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
        return talk
    }

    private func finish(_ talk: TalkSession, saying final: String) async {
        input.final = final
        talk.keyUp()
        await talk.turnTask?.value
    }

    private func pause(_ milliseconds: Int = 250) async { try? await Task.sleep(for: .milliseconds(milliseconds)) }

    func testRequestsStartWhileTheUserIsStillTalking() async {
        let heard = [
            ("Um, could you open System Settings", ["open system settings"]),
            ("Open my calculator and tell me how much", ["open my calculator"]),
            ("Can you open my browser, go to X? Um, go to history. And then scroll down and while you're scrolling down, go find a post", ["open my browser", "go to x", "go to history", "scroll down"]),
        ]
        for (words, steps) in heard {
            asked = []
            let talk = talk()
            input.onHeard?(words)
            for _ in 0..<100 where asked != steps { await pause(10) }
            XCTAssertEqual(asked, steps, words)
            talk.cancel()
        }
    }

    func testAPageStillDrawingIsLookedAtAgain() async {
        let talk = talk()
        gate = { if self.asked.filter({ $0 == "go to history" }).count > 1 { self.answers = [:] } }
        answers = ["go to history": .notFound]
        input.onHeard?("Go to X, go to history, then scroll down and find a post")
        for _ in 0..<100 where asked.last != "scroll down" { await pause(10) }
        XCTAssertEqual(asked, ["go to x", "go to history", "go to history", "scroll down"])
        talk.cancel()
    }

    func testAnEmptyDesktopIsNoReasonToWaitForTheKey() async {
        hasWindow = false
        canPlan = false
        input.isPausing = true
        let talk = talk()
        input.onHeard?("Find a quiet cafe near me")
        for _ in 0..<100 where askedAhead.isEmpty { await pause(10) }
        XCTAssertEqual(askedAhead, ["Find a quiet cafe near me"])
        talk.cancel()
    }

    func testPerrySpeaksOnlyWhenThereIsSomethingToHear() async {
        let turns = [
            ("Type hello and press return", "Done.", []), ("Rename the folder to Trips", "I couldn’t find that folder.", ["I couldn’t find that folder."]),
            ("How much storage do I have left?", "About 5.8 GB.", ["About 5.8 GB."]), ("Open Settings and tell me how much storage is left", "About 5.8 GB.", ["About 5.8 GB."]),
        ]
        for (request, answer, spoken) in turns {
            voice.spoken = []
            reply = answer
            await finish(talk(), saying: request)
            XCTAssertEqual(voice.spoken, spoken, request)
        }
    }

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

    /// Says each part of a request, and then nothing for long enough to end it.
    private func say(_ parts: String...) async {
        for _ in 0..<100 where !input.isOn { await pause(10) }
        let clock = ProcessInfo.processInfo.systemUptime
        for part in parts {
            input.final = part
            input.onHeard?(part)
        }
        for tick in 0...80 { input.onLevel?(clock + Double(tick) * 0.02, 0.0001) }
        await pause(30)
    }

    func testVoiceModeTakesOneRequestAfterAnotherUntilToldToStop() async {
        let talk = idleTalk()
        var steered: [String] = [], isSpeaking = false
        let mode = VoiceMode(talk: talk, hooks: .init(
            makeInput: { self.input }, isSpeaking: { isSpeaking }, steer: { steered.append($0); return true }, requestPermission: { true }
        ))
        mode.start()
        await say("Um")
        XCTAssertEqual(ran.map(\.said), [], "A sound is no request")

        await say("Open Clock, go to the timer")
        for _ in 0..<100 where ran.isEmpty || talk.phase != .idle { await pause(10) }
        XCTAssertEqual(ran.map(\.said), ["Open Clock, go to the timer"])

        runTakes = .milliseconds(400)
        await say("What time is it in Tokyo?")
        for _ in 0..<100 where ran.count < 2 { await pause(10) }
        await say("and in Paris")
        XCTAssertEqual(steered, ["and in Paris"], "Words during a turn go to that turn")

        await say("stop")
        XCTAssertEqual(talk.phase, .idle)
        XCTAssertEqual(ran.count, 2)

        reply = "It is noon in Rome."
        runTakes = .zero
        await say("What time is it in Rome?")
        for _ in 0..<100 where ran.count < 3 || talk.phase != .idle { await pause(10) }
        isSpeaking = true
        await pause(150)
        await say("it is noon in Rome")
        await pause(150)
        XCTAssertEqual(ran.count, 3, "Perry must not answer itself")
        isSpeaking = false

        await say("Stop listening")
        XCTAssertFalse(mode.isOn)
        XCTAssertFalse(input.isOn, "The microphone must be off")
        await pause(150)
        XCTAssertFalse(input.isOn)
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
