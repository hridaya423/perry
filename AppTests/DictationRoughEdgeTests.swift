import XCTest
@testable import Perry

final class DictationRoughEdgeTests: XCTestCase {
    func testOnlyFinalAfterReleaseIsEligibleForLocalExecution() throws {
        var eligible: [String] = []
        var other: [String] = []
        let controller = DictationController(
            onTranscript: { eligible.append($0) }, onUnconfirmed: { other.append($0) }
        )
        let early = try controller.beginRecognitionFixture()
        controller.handleRecognition(.transcript("early", isFinal: true, words: []), generation: early)
        let retry = try controller.beginRecognitionFixture()
        controller.finish()
        controller.handleRecognition(.transcript("replayed", isFinal: true, words: []), generation: retry, reroutedTo: "en-US")
        let final = try controller.beginRecognitionFixture()
        controller.finish()
        controller.handleRecognition(.transcript("confirmed", isFinal: true, words: []), generation: final)
        XCTAssertEqual(eligible, ["confirmed"])
        XCTAssertEqual(other, ["early", "replayed"])
    }

    func testFinalizationTimeoutDeliversTheLatestPartial() throws {
        let delivered = expectation(description: "Partial delivered")
        var transcripts: [String] = []
        let controller = DictationController(
            onTranscript: { _ in XCTFail("A timeout cannot confirm an action") },
            onUnconfirmed: {
                transcripts.append($0)
                delivered.fulfill()
            },
            onFailure: { _ in XCTFail("Heard words were dropped") }
        )
        controller.finalizationTimeout = 0.2
        let generation = try controller.beginRecognitionFixture()
        controller.handleRecognition(.transcript("open the", isFinal: false, words: []), generation: generation)
        controller.handleRecognition(.transcript("open the calendar", isFinal: false, words: []), generation: generation)
        controller.finish()

        wait(for: [delivered], timeout: 2)
        XCTAssertEqual(transcripts, ["open the calendar"])
        XCTAssertFalse(controller.isRunning)
    }
}
