import AppKit
import XCTest
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay
@testable import Perry

@MainActor
final class TalkSessionStateTests: XCTestCase {
    func testReleaseRequiresRecentContinuousSilenceAfterSpeech() {
        var tail = SpeechReleaseTail()
        for i in 0...12 { tail.record(time: Double(i) * 0.02, rms: 0) }
        XCTAssertEqual(tail.pad(now: 0.25, latency: 0.01), .milliseconds(150))
        tail.record(time: 0.26, rms: 0.02)
        for i in 14...25 { tail.record(time: Double(i) * 0.02, rms: 0.0005) }
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.01), .zero)
        XCTAssertEqual(tail.pad(now: 0.51, latency: 0.1), .milliseconds(220))
        XCTAssertEqual(tail.pad(now: 0.65, latency: 0.01), .milliseconds(150))
        tail.record(time: 0.52, rms: 0.003)
        XCTAssertEqual(tail.pad(now: 0.53, latency: 0.01), .milliseconds(150))
        tail.record(time: 1, rms: 0)
        XCTAssertEqual(tail.pad(now: 1.01, latency: 0.01), .milliseconds(150))
    }

    func testTalkLifecycle() throws {
        let controller = SessionController()
        let attemptID = UUID()
        try controller.wake(attemptID: attemptID)
        var talk = TalkSessionState(id: UUID(), startedAt: Date(), transcript: "")
        talk.isListening = true
        try controller.startTalk(talk, attemptID: attemptID)
        guard case .talking = controller.state else {
            return XCTFail("expected .talking")
        }
        controller.updateTalk { $0.transcript = "what is this" }
        guard case .talking(let live) = controller.state else {
            return XCTFail("expected .talking")
        }
        XCTAssertEqual(live.transcript, "what is this")
        try controller.completeDismissal()
        XCTAssertEqual(controller.state, .idle)
    }

    func testStartTalkRequiresInvocation() {
        let controller = SessionController()
        XCTAssertThrowsError(
            try controller.startTalk(TalkSessionState(id: UUID(), startedAt: Date(), transcript: ""), attemptID: UUID())
        )
    }

    func testUpdateTalkIsNoOpOutsideTalking() {
        let controller = SessionController()
        controller.updateTalk { $0.transcript = "ghost" }
        XCTAssertEqual(controller.state, .idle)
    }
}
