import AVFoundation
import XCTest
@testable import Perry

final class SpeechReleaseTailTests: XCTestCase {
    func testShortDrainRequiresFreshQuietThroughReleaseAndRejectsContinuedVoice() {
        var tail = SpeechReleaseTail()
        tail.record(time: 1, rms: 0.03)
        tail.record(time: 1.021, rms: 0)
        XCTAssertFalse(tail.receivedQuiet(after: 1.022, now: 1.03))
        tail.record(time: 1.041, rms: 0)
        XCTAssertFalse(tail.receivedQuiet(after: 1.035, now: 1.046))
        tail.record(time: 1.042, rms: 0)
        XCTAssertTrue(tail.receivedQuiet(after: 1.022, now: 1.05))
        XCTAssertFalse(tail.receivedQuiet(after: 1.022, now: 1.15))
        tail.record(time: 1.063, rms: 0.004)
        tail.record(time: 1.105, rms: 0)
        XCTAssertFalse(tail.receivedQuiet(after: 1.022, now: 1.11))
    }

    private func recorded(voiceUntil: TimeInterval, quietUntil: TimeInterval) -> SpeechReleaseTail {
        var tail = SpeechReleaseTail()
        var time = 0.0
        while time < voiceUntil { time += 0.02; tail.record(time: time, rms: 0.05) }
        while time < quietUntil { time += 0.02; tail.record(time: time, rms: 0.0001) }
        return tail
    }

    func testSpeechRightUpToReleaseWaitsForTheInputLatencyPlusTheTail() {
        let tail = recorded(voiceUntil: 0.5, quietUntil: 0.5)
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.02), .milliseconds(120))
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.1), .milliseconds(220))
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.6), .milliseconds(350))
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
        feed.frames(0.52, rms: 0.001)
        feed.frames(0.1, rms: 0.05)
        XCTAssertFalse(feed.decisions.contains(.commit), "Do not commit before the correction has its own pause")
    }
}

final class TalkCaptureFreshnessTests: XCTestCase {
    func testAnotherWindowOrProcessIsRejected() {
        let hint = ScreenTargetHint(processID: 10, windowID: 20)
        XCTAssertFalse(TalkCaptureFreshness.isUsable(processID: nil, windowID: 20, hint: hint, age: 1))
        XCTAssertFalse(TalkCaptureFreshness.isUsable(processID: 10, windowID: nil, hint: hint, age: 1))
        XCTAssertFalse(TalkCaptureFreshness.isUsable(processID: 11, windowID: 20, hint: hint, age: 1))
        XCTAssertFalse(TalkCaptureFreshness.isUsable(processID: 10, windowID: 21, hint: hint, age: 1))
    }
}
