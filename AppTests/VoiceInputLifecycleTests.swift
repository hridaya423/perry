import XCTest
@testable import Perry

@MainActor
final class VoiceInputLifecycleTests: XCTestCase {
    private struct WakeRun {
        var matcher = WakeWordMatcher()
        var clock: TimeInterval = 50
        var wakes: [String] = []
        var heard = 0

        mutating func frames(_ seconds: Double, rms: Double) {
            for _ in 0..<Int((seconds / 0.02).rounded()) {
                clock += 0.02
                if let command = matcher.hear(rms: rms, at: clock) { wakes.append(command) }
            }
        }

        mutating func inspect(_ transcript: String) {
            if matcher.inspect(transcript, at: clock) { heard += 1 }
        }
    }

    func testWakeWordWaitsForTheEndOfTheSentence() {
        var run = WakeRun()
        run.frames(1.0, rms: 0.001)
        let stream = ["hey", "hey perry", "hey perry what's", "hey perry what's the weather", "hey perry what's the weather in paris"]
        for partial in stream {
            run.frames(0.3, rms: 0.06)
            run.inspect(partial)
            XCTAssertTrue(run.wakes.isEmpty, "dispatched after \"\(partial)\"")
        }
        XCTAssertEqual(run.heard, 1)
        run.frames(0.5, rms: 0.001)
        XCTAssertTrue(run.wakes.isEmpty)
        run.frames(0.7, rms: 0.001)
        XCTAssertEqual(run.wakes, ["what's the weather in paris"])
    }

    func testHeyPerryAloneWaitsForTheRequest() {
        var run = WakeRun()
        run.frames(1.0, rms: 0.001)
        run.frames(0.4, rms: 0.06)
        run.inspect("Hey Perry.")
        run.frames(2, rms: 0.001)
        XCTAssertTrue(run.wakes.isEmpty)
        run.frames(0.6, rms: 0.06)
        run.inspect("Hey Perry. Open my notes.")
        run.frames(1.0, rms: 0.001)
        XCTAssertEqual(run.wakes, ["Open my notes."])
    }

    func testPushToTalkDisabledEventReleasesOnceAndIgnoresLaterKeyUp() {
        let state = PushToTalkTestState()
        let controller = PushToTalkController(gesture: .chord([.option, .command], keyCode: 49), onPress: { state.presses += 1 }, onRelease: { state.releases += 1 })

        controller.handle(keyCode: 49, timestamp: 1, isKeyDown: true, isKeyUp: false, modifiers: true, tapDisabled: false)
        controller.handle(keyCode: 0, timestamp: 2, isKeyDown: false, isKeyUp: false, modifiers: false, tapDisabled: true)
        controller.handle(keyCode: 49, timestamp: 3, isKeyDown: false, isKeyUp: true, modifiers: false, tapDisabled: false)

        XCTAssertEqual(state.presses, 1)
        XCTAssertEqual(state.releases, 1)
    }

    func testPushToTalkStopReleasesOnceAndClearsLatchedState() {
        let state = PushToTalkTestState()
        let controller = PushToTalkController(gesture: .chord([.option, .command], keyCode: 49), onPress: { state.presses += 1 }, onRelease: { state.releases += 1 })

        controller.handle(keyCode: 49, timestamp: 1, isKeyDown: true, isKeyUp: false, modifiers: true, tapDisabled: false)
        controller.stop()
        controller.stop()
        controller.handle(keyCode: 49, timestamp: 2, isKeyDown: false, isKeyUp: true, modifiers: false, tapDisabled: false)

        XCTAssertEqual(state.presses, 1)
        XCTAssertEqual(state.releases, 1)
    }
}

@MainActor
private final class PushToTalkTestState {
    var presses = 0
    var releases = 0
}
