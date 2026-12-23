import XCTest
@testable import Perry

final class AskSpeechGateTests: XCTestCase {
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
}
