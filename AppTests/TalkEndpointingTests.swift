import AVFoundation
import XCTest
@testable import Perry

final class SpeechReleaseTailTests: XCTestCase {
    func testShortDrainRequiresFreshQuietThroughReleaseAndRejectsContinuedVoice() {
        var tail = SpeechReleaseTail()
        tail.record(time: 1, rms: 0.03)
        tail.record(time: 1.021, rms: 0)
        XCTAssertFalse(tail.receivedQuiet(after: 1.022, now: 1.03))
        tail.record(time: 1.042, rms: 0)
        XCTAssertTrue(tail.receivedQuiet(after: 1.022, now: 1.05))
        XCTAssertFalse(tail.receivedQuiet(after: 1.022, now: 1.15))
        tail.record(time: 1.063, rms: 0.004)
        tail.record(time: 1.105, rms: 0)
        XCTAssertFalse(tail.receivedQuiet(after: 1.022, now: 1.11))
    }

    func testExactFortyMillisecondBoundaryDoesNotRequireAnExtraTap() {
        let voice = 300_000.0
        var tail = SpeechReleaseTail()
        tail.record(time: voice, rms: 0.03)
        tail.record(time: voice + 0.036, rms: 0)
        XCTAssertFalse(tail.receivedQuiet(after: voice + 0.005, now: voice + 0.040))
        tail.record(time: voice + 0.040, rms: 0)
        XCTAssertTrue(tail.receivedQuiet(after: voice + 0.005, now: voice + 0.044))
    }

    func testAgreedClickNeedsContinuousFreshQuietAndPostReleaseAudio() {
        let base = 300_000.0
        var tail = SpeechReleaseTail()
        tail.record(time: base, rms: 0.03)
        for i in 1...5 { tail.record(time: base + Double(i) * 0.004, rms: 0) }
        XCTAssertFalse(tail.receivedQuiet(after: base + 0.003, now: base + 0.024, agreedClick: true))
        tail.record(time: base + 0.024, rms: 0)
        XCTAssertTrue(tail.receivedQuiet(after: base + 0.003, now: base + 0.028, agreedClick: true))
        XCTAssertFalse(tail.receivedQuiet(after: base + 0.003, now: base + 0.028))
        XCTAssertFalse(tail.receivedQuiet(after: base + 0.025, now: base + 0.028, agreedClick: true))
        XCTAssertFalse(tail.receivedQuiet(after: base + 0.003, now: base + 0.039, agreedClick: true))
        var gap = SpeechReleaseTail()
        gap.record(time: base, rms: 0.03)
        for i in 4...8 { gap.record(time: base + Double(i) * 0.004, rms: 0) }
        XCTAssertFalse(gap.receivedQuiet(after: base + 0.003, now: base + 0.036, agreedClick: true))
        tail.record(time: base + 0.028, rms: 0.002)
        for i in 8...16 { tail.record(time: base + Double(i) * 0.004, rms: 0) }
        XCTAssertFalse(tail.receivedQuiet(after: base + 0.003, now: base + 0.068, agreedClick: true))
    }

    private func recorded(voiceUntil: TimeInterval, quietUntil: TimeInterval) -> SpeechReleaseTail {
        var tail = SpeechReleaseTail()
        var time = 0.0
        while time < voiceUntil { time += 0.02; tail.record(time: time, rms: 0.05) }
        while time < quietUntil { time += 0.02; tail.record(time: time, rms: 0.0001) }
        return tail
    }

    func testAQuietTailNeedsNoWait() {
        let tail = recorded(voiceUntil: 0.5, quietUntil: 0.8)
        XCTAssertEqual(tail.pad(now: 0.81, latency: 0.02), .zero)
    }

    func testSpeechRightUpToReleaseWaitsForTheInputLatencyPlusTheTail() {
        let tail = recorded(voiceUntil: 0.5, quietUntil: 0.5)
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.02), .milliseconds(120))
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.1), .milliseconds(220))
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.6), .milliseconds(350))
    }

    func testAStaleOrUnknownBufferClockFallsBackToTheFullWait() {
        let tail = recorded(voiceUntil: 0.5, quietUntil: 0.8)
        XCTAssertEqual(tail.pad(now: 1.5, latency: 0.02), .milliseconds(150))
        XCTAssertEqual(SpeechReleaseTail().pad(now: 1, latency: 0.02), .milliseconds(150))
    }

    func testAHighInputLatencyNeverSkipsTheWait() {
        let tail = recorded(voiceUntil: 0.5, quietUntil: 0.8)
        XCTAssertGreaterThan(tail.pad(now: 0.81, latency: 0.2), .zero)
    }

    func testAGapInTheBufferClockForgetsEarlierVoice() {
        var tail = SpeechReleaseTail()
        tail.record(time: 0, rms: 0.05)
        tail.record(time: 0.5, rms: 0.0001)
        XCTAssertGreaterThan(tail.pad(now: 0.51, latency: 0.02), .zero)
    }

    func testNonFiniteInputResetsTheTail() {
        var tail = SpeechReleaseTail()
        tail.record(time: 0, rms: 0.05)
        tail.record(time: 0.02, rms: .nan)
        XCTAssertEqual(tail.pad(now: 0.03, latency: 0.02), .milliseconds(150))
    }
}

extension SpeechReleaseTailTests {
    func testReleaseCreditsOnlyDeliveredSilenceOnAFastRoute() {
        let tail = recorded(voiceUntil: 0.5, quietUntil: 0.58)
        XCTAssertEqual(tail.pad(now: 0.59, latency: 0.02), .milliseconds(45))
        XCTAssertEqual(tail.pad(now: 0.59, latency: 0.10), .milliseconds(220))
        XCTAssertEqual(tail.pad(now: 0.59, latency: .nan), .milliseconds(350))
        XCTAssertEqual(tail.pad(now: 0.90, latency: 0.02), .milliseconds(150))
    }

    func testAWeakTrailingMurmurKeepsTheFullWait() {
        var tail = SpeechReleaseTail()
        var time = 0.0
        for _ in 0..<30 { time += 0.021; tail.record(time: time, rms: 0.05) }
        for _ in 0..<15 { time += 0.021; tail.record(time: time, rms: 0.004) }
        XCTAssertEqual(tail.pad(now: time + 0.005, latency: 0.02), .milliseconds(120))
    }
}

extension SpeechReleaseTailTests {
    func testTheRoomIsNotTakenForVoice() {
        var tail = SpeechReleaseTail(), time = 0.0
        func hear(_ seconds: Double, _ rms: ClosedRange<Double>) {
            for _ in 0..<Int(seconds / 0.004) { time += 0.004; tail.record(time: time, rms: .random(in: rms)) }
        }
        hear(0.3, 0.0018...0.003)
        hear(0.8, 0.04...0.09)
        hear(0.06, 0.0018...0.003)
        XCTAssertGreaterThan(tail.pad(now: time, latency: 0.01), .milliseconds(30))
        XCTAssertTrue(tail.receivedQuiet(after: time - 0.02, now: time + 0.004))
        hear(0.08, 0.0018...0.003)
        XCTAssertEqual(tail.pad(now: time, latency: 0.01), .zero)
        hear(0.04, 0.01...0.02)
        XCTAssertGreaterThan(tail.pad(now: time, latency: 0.01), .milliseconds(100), "a soft last sound is still a sound")
    }

    func testTheLastVoicedBufferMapsToUptimeAcrossTheQuietTail() {
        var tail = SpeechReleaseTail()
        var host = 100.0
        for _ in 0..<10 { host += 0.02; tail.record(time: host, rms: 0.05) }
        for _ in 0..<10 { host += 0.02; tail.record(time: host, rms: 0.0001) }
        XCTAssertEqual(tail.lastVoicedUptime(hostNow: host, uptimeNow: 500) ?? .nan, 499.8, accuracy: 1e-6)
    }

    func testAWeakTrailingMurmurIsTheLastVoice() {
        var tail = SpeechReleaseTail()
        var host = 100.0
        for _ in 0..<10 { host += 0.02; tail.record(time: host, rms: 0.05) }
        for _ in 0..<5 { host += 0.02; tail.record(time: host, rms: 0.004) }
        XCTAssertEqual(tail.lastVoicedUptime(hostNow: host, uptimeNow: 500) ?? .nan, 500, accuracy: 1e-6)
        for _ in 0..<5 { host += 0.02; tail.record(time: host, rms: 0.0001) }
        XCTAssertEqual(tail.lastVoicedUptime(hostNow: host, uptimeNow: 500) ?? .nan, 499.9, accuracy: 1e-6)
    }

    func testNoVoiceOrAStoppedBufferClockReportsNothing() {
        XCTAssertNil(SpeechReleaseTail().lastVoicedUptime(hostNow: 1, uptimeNow: 10))
        var quiet = SpeechReleaseTail()
        var host = 100.0
        for _ in 0..<5 { host += 0.02; quiet.record(time: host, rms: 0.0001) }
        XCTAssertNil(quiet.lastVoicedUptime(hostNow: host, uptimeNow: 500))
        var spoken = SpeechReleaseTail()
        var spokenHost = 200.0
        for _ in 0..<5 { spokenHost += 0.02; spoken.record(time: spokenHost, rms: 0.05) }
        XCTAssertNotNil(spoken.lastVoicedUptime(hostNow: spokenHost + SpeechReleaseTail.maximumVoiceAge, uptimeNow: 500))
        XCTAssertNil(spoken.lastVoicedUptime(hostNow: spokenHost + SpeechReleaseTail.maximumVoiceAge + 0.01, uptimeNow: 500))
    }

    func testABrokenBufferClockReportsNothing() {
        var tail = SpeechReleaseTail()
        tail.record(time: 100, rms: 0.05)
        XCTAssertNil(tail.lastVoicedUptime(hostNow: 100, uptimeNow: .nan))
        XCTAssertNil(tail.lastVoicedUptime(hostNow: .nan, uptimeNow: 500))
        XCTAssertNil(tail.lastVoicedUptime(hostNow: 99, uptimeNow: 500))
    }
}

final class SpeechPlanPreparationTests: XCTestCase {
    func testIncompleteClickCanRequestLabelsButCannotAuthorizeAnAction() {
        var plan = SpeechPlanPreparation()
        plan.partial("Set City to Oslo, then click Overview and wait for Details")
        XCTAssertFalse(plan.anticipatingClick)
        plan.partial("Click Overview and wait")
        XCTAssertTrue(plan.anticipatingClick)
        XCTAssertNil(plan.usable)
        plan.partial("Do not click Overview")
        XCTAssertFalse(plan.anticipatingClick)
        plan.partial("Tap Overview and wait for Details")
        plan.end("Tap Overview and wait for Details", confirmed: false)
        XCTAssertFalse(plan.anticipatingClick)
        XCTAssertNil(plan.usable)
    }

    func testOnlyMatchingConfirmedWordsReuseAPartial() {
        let words = "Set City to Oslo"
        var preparation = SpeechPlanPreparation()
        preparation.partial(words)
        XCTAssertNil(preparation.usable)
        var timeout = preparation
        timeout.end(words, confirmed: false)
        XCTAssertFalse(timeout.confirmed)
        XCTAssertNil(timeout.usable)
        var corrected = preparation
        corrected.end("Set City to Lyon", confirmed: true)
        XCTAssertTrue(corrected.confirmed)
        XCTAssertNil(corrected.usable)
        preparation.end(words, confirmed: true)
        XCTAssertEqual(preparation.usable?.intent.edits.map(\.value), ["Oslo"])
    }
}

final class ClickEndpointerTests: XCTestCase {
    private struct Feed {
        let endpointer = ClickEndpointer()
        var time = 100.0
        var outcomes: [ClickEndpointer.Outcome] = []

        init(generation: Int = 1) {
            endpointer.arm(generation: generation, startedAt: time)
        }

        mutating func frames(_ seconds: Double, rms: Double, generation: Int = 1) {
            for _ in 0..<Int((seconds / 0.02).rounded()) {
                time += 0.02
                if let outcome = endpointer.frame(rms: rms, at: time, generation: generation) { outcomes.append(outcome) }
            }
        }

        var decisions: [ClickEndpointer.Outcome] {
            outcomes.filter { if case .meter = $0 { false } else { true } }
        }

        var meters: Int { outcomes.count - decisions.count }
    }

    func testFramesBeforeArmingOrForAnotherGenerationAreIgnored() {
        let endpointer = ClickEndpointer()
        XCTAssertNil(endpointer.frame(rms: 0.05, at: 1, generation: 0))
        endpointer.arm(generation: 3, startedAt: 1)
        XCTAssertNil(endpointer.frame(rms: 0.05, at: 1.02, generation: 2))
        XCTAssertNotNil(endpointer.frame(rms: 0.05, at: 1.04, generation: 3))
    }

    func testMeterUpdatesAreThrottledToTheMeterInterval() {
        var feed = Feed()
        feed.frames(1, rms: 0.001)
        XCTAssertEqual(feed.decisions, [])
        XCTAssertGreaterThanOrEqual(feed.meters, 14)
        XCTAssertLessThanOrEqual(feed.meters, 21)
    }

    func testAClearEndIsPendingBeforeItCommitsAndNothingFollowsTheCommit() {
        var feed = Feed()
        feed.frames(0.4, rms: 0.001)
        feed.frames(0.8, rms: 0.05)
        XCTAssertNil(feed.endpointer.transcript("Open my notes.", at: feed.time, generation: 1))
        feed.frames(1.5, rms: 0.001)
        XCTAssertEqual(feed.decisions, [.pending, .commit])
        let before = feed.outcomes.count
        feed.frames(0.5, rms: 0.05)
        XCTAssertEqual(feed.outcomes.count, before)
    }

    func testVoiceAfterPendingResumes() {
        var feed = Feed()
        feed.frames(0.4, rms: 0.001)
        feed.frames(0.8, rms: 0.05)
        _ = feed.endpointer.transcript("Open my notes.", at: feed.time, generation: 1)
        feed.frames(0.5, rms: 0.001)
        feed.frames(0.2, rms: 0.05)
        XCTAssertEqual(feed.decisions, [.pending, .resumed])
    }

    func testNewWordsFromTheRecognizerResumeAPendingEnd() {
        var feed = Feed()
        feed.frames(0.4, rms: 0.001)
        feed.frames(0.8, rms: 0.05)
        _ = feed.endpointer.transcript("Open my notes.", at: feed.time, generation: 1)
        feed.frames(0.5, rms: 0.001)
        XCTAssertEqual(feed.decisions, [.pending])
        XCTAssertEqual(feed.endpointer.transcript("Open my notes. And my calendar", at: feed.time, generation: 1), .resumed)
        XCTAssertNil(feed.endpointer.transcript("Open my notes. And my calendar", at: feed.time, generation: 1))
    }

    func testNoSpeechAborts() {
        var feed = Feed()
        feed.frames(8.2, rms: 0.001)
        XCTAssertEqual(feed.decisions, [.abort])
    }

    func testReleasePadIsZeroWithoutAudioOrForAStaleGeneration() {
        var feed = Feed()
        XCTAssertEqual(feed.endpointer.releasePad(now: feed.time, latency: 0.03, generation: 1), .zero)
        feed.frames(0.4, rms: 0.001)
        feed.frames(0.6, rms: 0.05)
        XCTAssertGreaterThan(feed.endpointer.releasePad(now: feed.time, latency: 0.03, generation: 1), .zero)
        XCTAssertEqual(feed.endpointer.releasePad(now: feed.time, latency: 0.03, generation: 2), .zero)
    }

    func testDisarmStopsAllDecisions() {
        var feed = Feed()
        feed.frames(0.4, rms: 0.001)
        feed.endpointer.disarm()
        XCTAssertNil(feed.endpointer.frame(rms: 0.05, at: feed.time + 0.02, generation: 1))
        XCTAssertNil(feed.endpointer.transcript("anything", at: feed.time, generation: 1))
    }
}

final class MicReusePolicyTests: XCTestCase {
    private func format(_ rate: Double = 48_000, channels: AVAudioChannelCount = 1) throws -> AVAudioFormat {
        try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: rate, channels: channels))
    }

    func testARouteIsReusedOnlyForTheSameDeviceDefaultAndFormat() throws {
        let policy = MicReusePolicy(deviceID: 7, defaultInputID: 7, format: try format(), preparedAt: 100)
        XCTAssertTrue(policy.isReusable(for: 7, defaultInputID: 7, format: try format(), now: 105))
        XCTAssertFalse(policy.isReusable(for: 8, defaultInputID: 7, format: try format(), now: 105))
        XCTAssertFalse(policy.isReusable(for: 7, defaultInputID: 9, format: try format(), now: 105))
        XCTAssertFalse(policy.isReusable(for: 7, defaultInputID: 7, format: try format(16_000), now: 105))
        XCTAssertFalse(policy.isReusable(for: 7, defaultInputID: 7, format: try format(channels: 2), now: 105))
    }

    func testARouteExpires() throws {
        let policy = MicReusePolicy(deviceID: nil, defaultInputID: 7, format: try format(), preparedAt: 100)
        XCTAssertTrue(policy.isReusable(for: nil, defaultInputID: 7, format: try format(), now: 100 + MicCapture.reuseWindow))
        XCTAssertFalse(policy.isReusable(for: nil, defaultInputID: 7, format: try format(), now: 100.1 + MicCapture.reuseWindow))
    }

    func testAnUnpreparedCaptureReportsNoLatencyOrState() {
        let capture = MicCapture()
        XCTAssertFalse(capture.isRunning)
        XCTAssertEqual(capture.inputLatency, 0)
        capture.stop()
        XCTAssertFalse(capture.isRunning)
    }
}

@MainActor
final class SpeechOutputWaitTests: XCTestCase {
    private final class Output: TalkSpeechOutput {
        var isSpeaking = true
        func speak(_ sentence: String) {}
        func shutUp() {}
    }

    func testTheDefaultWaitReturnsOnceTheOutputGoesIdle() async {
        let output = Output()
        let finished = expectation(description: "idle")
        Task { @MainActor in
            await output.waitUntilFinished(limit: .seconds(5))
            finished.fulfill()
        }
        try? await Task.sleep(for: .milliseconds(60))
        output.isSpeaking = false
        await fulfillment(of: [finished], timeout: 2)
    }

    func testTheDefaultWaitGivesUpAtItsLimit() async {
        let output = Output()
        let clock = ContinuousClock()
        let elapsed = await clock.measure { await output.waitUntilFinished(limit: .milliseconds(80)) }
        XCTAssertGreaterThanOrEqual(elapsed, .milliseconds(70))
        XCTAssertLessThan(elapsed, .seconds(2))
    }

    func testAnIdleOutputReturnsImmediately() async {
        let output = Output()
        output.isSpeaking = false
        let clock = ContinuousClock()
        let elapsed = await clock.measure { await output.waitUntilFinished(limit: .seconds(5)) }
        XCTAssertLessThan(elapsed, .milliseconds(100))
    }

    func testCancellingTheWaiterReleasesIt() async {
        let output = Output()
        let finished = expectation(description: "released")
        let task = Task { @MainActor in
            await output.waitUntilFinished(limit: .seconds(30))
            finished.fulfill()
        }
        try? await Task.sleep(for: .milliseconds(60))
        task.cancel()
        await fulfillment(of: [finished], timeout: 2)
    }
}

final class TalkCaptureFreshnessTests: XCTestCase {
    func testACaptureOfThePinnedTargetIsReused() {
        let hint = ScreenTargetHint(processID: 10, windowID: 20)
        XCTAssertTrue(TalkCaptureFreshness.isUsable(processID: 10, windowID: 20, hint: hint, age: 3))
        XCTAssertTrue(TalkCaptureFreshness.isUsable(processID: nil, windowID: nil, hint: hint, age: 3))
        XCTAssertTrue(TalkCaptureFreshness.isUsable(processID: 10, windowID: 20, hint: ScreenTargetHint(), age: 3))
    }

    func testAnotherWindowOrProcessIsRejected() {
        let hint = ScreenTargetHint(processID: 10, windowID: 20)
        XCTAssertFalse(TalkCaptureFreshness.isUsable(processID: 11, windowID: 20, hint: hint, age: 1))
        XCTAssertFalse(TalkCaptureFreshness.isUsable(processID: 10, windowID: 21, hint: hint, age: 1))
    }

    func testAnOldCaptureIsRejected() {
        let hint = ScreenTargetHint(processID: 10, windowID: 20)
        XCTAssertTrue(TalkCaptureFreshness.isUsable(processID: 10, windowID: 20, hint: hint, age: TalkCaptureFreshness.maximumAge))
        XCTAssertFalse(TalkCaptureFreshness.isUsable(processID: 10, windowID: 20, hint: hint, age: TalkCaptureFreshness.maximumAge + 0.1))
    }
}

final class ClickPredictionTests: XCTestCase {
    func testOnlyContinuousQuietKeepsTheEarlyDecode() {
        var prediction = ClickPrediction()
        XCTAssertFalse(prediction.shouldFlush(time: 1, rms: 0.02))
        prediction.partial("Click Details and wait for Over")
        XCTAssertFalse(prediction.shouldFlush(time: 1.008, rms: 0))
        XCTAssertTrue(prediction.shouldFlush(time: 1.016, rms: 0))
        prediction.partial("Click Details and wait for Overview.")
        XCTAssertFalse(prediction.shouldFlush(time: 1.020, rms: 0))
        XCTAssertFalse(prediction.invalidated)
        for (time, rms) in [(1.024, 0.002), (1.020, 0), (1.2, 0), (.nan, 0), (1.024, .nan)] {
            var interrupted = prediction
            XCTAssertFalse(interrupted.shouldFlush(time: time, rms: rms))
            XCTAssertTrue(interrupted.invalidated)
        }
        prediction.partial("Click Back and wait for Overview.")
        XCTAssertTrue(prediction.invalidated)
    }
}
