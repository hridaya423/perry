import XCTest
@testable import Perry

final class AskSpeechGateTests: XCTestCase {
    func testReleasesAStableSentenceWhileLaterWordsArrive() {
        var gate = AskSpeechGate()
        XCTAssertEqual(gate.feed("The Save button writes the file. It sits in"), ["The Save button writes the file."])
        XCTAssertEqual(gate.finish(completed: true), ["It sits in"])
    }

    func testHoldsSentencesWhileAToolIsRunningAndReleasesThemAfterwards() {
        var gate = AskSpeechGate()
        _ = gate.toolStarted(id: "1")
        XCTAssertEqual(gate.feed("Here is what I see. More text follows."), [])
        XCTAssertEqual(gate.toolFinished(id: "1", failed: false), ["Here is what I see."])
    }

    func testAnActionClaimWaitsForCompletionAndOrderIsKept() {
        var gate = AskSpeechGate()
        XCTAssertEqual(gate.feed("I clicked Save for you. Then check the title bar. Done"), [])
        XCTAssertEqual(gate.finish(completed: true), ["I clicked Save for you.", "Then check the title bar.", "Done"])
    }

    func testAClaimIsNeverSpokenWhenAToolFailedOrTheTurnDidNotComplete() {
        var failed = AskSpeechGate()
        _ = failed.toolStarted(id: "1")
        _ = failed.feed("I opened the menu. You can pick Export now.")
        _ = failed.toolFinished(id: "1", failed: true)
        XCTAssertEqual(failed.finish(completed: true), ["You can pick Export now."])

        var interrupted = AskSpeechGate()
        _ = interrupted.feed("I saved it. And more")
        XCTAssertEqual(interrupted.finish(completed: false), [])
    }

    func testClaimDetection() {
        for claim in ["I clicked Save.", "I've opened the file.", "We just changed the setting.", "It's done.", "All set"] {
            XCTAssertTrue(AskSpeechGate.claimsAction(claim), claim)
        }
        for plain in ["Save writes the document.", "Click Save to keep your changes.", "I can see a Save button."] {
            XCTAssertFalse(AskSpeechGate.claimsAction(plain), plain)
        }
    }
}

@MainActor
private final class Flag { var done = false }

final class VoiceOutputStreamingTests: XCTestCase {
    func testUnderrunsRaiseBothBuffersToTheirCeilingAndRouteChangeResets() {
        var tuner = PCMBufferTuner()
        XCTAssertEqual(tuner.minimum(pendingBuffers: 0), PCMChunker.firstBytes)
        XCTAssertEqual(tuner.minimum(pendingBuffers: 2), PCMChunker.steadyBytes)
        for _ in 0..<8 { tuner.recordUnderrun() }
        XCTAssertEqual(tuner.minimum(pendingBuffers: 0), PCMBufferTuner.firstCeiling)
        XCTAssertEqual(tuner.minimum(pendingBuffers: 1), PCMBufferTuner.steadyCeiling)
        XCTAssertEqual(tuner.minimum(pendingBuffers: 0) % 2, 0)
        tuner.reset()
        XCTAssertEqual(tuner.minimum(pendingBuffers: 0), PCMChunker.firstBytes)
    }

    func testLongSentencesSplitAtClauseMarksWithoutLosingWords() {
        let text = "First we open the file, then we look at the toolbar for a long while, and after that we pick the save option; finally we confirm."
        let parts = VoiceController.boundedClauses(text, limit: 60)
        XCTAssertTrue(parts.allSatisfy { $0.count <= 60 })
        XCTAssertGreaterThan(parts.count, 1)
        XCTAssertEqual(parts.joined(separator: " ").split(separator: " "), text.split(separator: " "))
        XCTAssertEqual(VoiceController.boundedClauses("Short.", limit: 60), ["Short."])
    }

    func testLeadingLimitShortensOnlyALongOpeningChunk() throws {
        let long = "I checked your calendar for Thursday afternoon and moved the design review to three o'clock with Sam before updating the invite notes for the whole team."
        let plain = VoiceController.neuralSpeechChunks(from: long)
        XCTAssertEqual(plain, [long])
        let chunks = VoiceController.neuralSpeechChunks(from: long, leadingLimit: VoiceController.maxLeadingClauseCharacters)
        XCTAssertEqual(chunks.count, 2)
        XCTAssertLessThanOrEqual(try XCTUnwrap(chunks.first).count, VoiceController.maxLeadingClauseCharacters)
        XCTAssertEqual(chunks.joined(separator: " "), long)

        let short = "I moved the meeting to Thursday and told Sam. Then I updated the notes."
        XCTAssertEqual(
            VoiceController.neuralSpeechChunks(from: short, leadingLimit: VoiceController.maxLeadingClauseCharacters),
            VoiceController.neuralSpeechChunks(from: short)
        )
    }

    func testLeadingClauseNeverEmitsATinyOpeningFragment() {
        let text = "Sure, I checked your calendar for Thursday afternoon and moved the design review to three with Sam today."
        guard let split = VoiceController.leadingClause(of: text, limit: VoiceController.maxLeadingClauseCharacters) else {
            return XCTFail("a long sentence with no late clause mark should still split at a word")
        }
        XCTAssertGreaterThanOrEqual(split.head.count, VoiceController.minLeadingClauseCharacters)
        XCTAssertLessThanOrEqual(split.head.count, VoiceController.maxLeadingClauseCharacters)
        XCTAssertEqual(split.head + " " + split.rest, text)
        XCTAssertNil(VoiceController.leadingClause(of: String(repeating: "a", count: 200), limit: 90))
    }

    func testAUnbrokenRunStillMakesProgress() {
        let parts = VoiceController.boundedClauses(String(repeating: "a", count: 130), limit: 50)
        XCTAssertEqual(parts.map(\.count), [50, 50, 30])
    }

    func testKeepAliveLearnsFromObservedReuseAndStaysBounded() {
        var keepAlive = KokoroKeepAlive()
        XCTAssertEqual(keepAlive.extend(now: 0, spoke: true), KokoroKeepAlive.afterSpeech)
        _ = keepAlive.extend(now: 30, spoke: true)
        _ = keepAlive.extend(now: 60, spoke: true)
        XCTAssertEqual(keepAlive.speechWindow, KokoroKeepAlive.shortestReuse)
        _ = keepAlive.extend(now: 460, spoke: true)
        XCTAssertEqual(keepAlive.speechWindow, KokoroKeepAlive.longestReuse)
        keepAlive.reset()
        XCTAssertEqual(keepAlive.speechWindow, KokoroKeepAlive.afterSpeech)
    }

    func testSystemVoiceWarmthIsPerVoiceAndLapses() {
        let start = ContinuousClock.Instant.now
        var warmth = SystemVoiceWarmth()
        XCTAssertFalse(warmth.isWarm(voiceID: "a", now: start))
        warmth.record(voiceID: "a", now: start)
        XCTAssertTrue(warmth.isWarm(voiceID: "a", now: start + .seconds(59)))
        XCTAssertFalse(warmth.isWarm(voiceID: "a", now: start + SystemVoiceWarmth.cooldown))
        XCTAssertFalse(warmth.isWarm(voiceID: "b", now: start + .seconds(1)), "another voice is still cold")
        XCTAssertFalse(warmth.isWarm(voiceID: "a", now: start - .seconds(1)), "a clock that moved backwards is not trusted")
        warmth.record(voiceID: "b", now: start + .seconds(2))
        XCTAssertFalse(warmth.isWarm(voiceID: "a", now: start + .seconds(3)), "only the chosen voice is held")
        XCTAssertTrue(warmth.isWarm(voiceID: "b", now: start + .seconds(3)))
    }

    @MainActor
    func testCompletionSignalReturnsOnEventAndOnFailsafe() async {
        let signal = SpeechCompletionSignal()
        let flag = Flag()
        let waiting = Task { @MainActor in await signal.wait(limit: .seconds(5)) { flag.done } }
        try? await Task.sleep(for: .milliseconds(50))
        flag.done = true
        signal.fire()
        let started = ContinuousClock.now
        await waiting.value
        XCTAssertLessThan(ContinuousClock.now - started, .seconds(1))

        let started2 = ContinuousClock.now
        await signal.wait(limit: .milliseconds(150)) { false }
        XCTAssertGreaterThanOrEqual(ContinuousClock.now - started2, .milliseconds(100))
    }
}
