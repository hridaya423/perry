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

    @MainActor
    func testFinalizationTimeoutDeliversTheLatestPartial() async throws {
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
        try await Task.sleep(for: .milliseconds(80))
        controller.handleRecognition(.transcript("open the calendar for Tuesday", isFinal: false, words: []), generation: generation)

        await fulfillment(of: [delivered], timeout: 2)
        XCTAssertEqual(transcripts, ["open the calendar for Tuesday"])
        XCTAssertFalse(controller.isRunning)
    }

    @MainActor
    func testMissingAudioFailsBeforeFinalizationTimeout() async throws {
        let failed = expectation(description: "Missing audio reported")
        var failures = 0
        var delivered: [String] = []
        let controller = DictationController(
            onTranscript: { delivered.append($0) },
            onUnconfirmed: { delivered.append($0) },
            onFailure: { _ in
                failures += 1
                failed.fulfill()
            }
        )
        _ = try controller.beginRecognitionFixture()
        controller.finish()

        await fulfillment(of: [failed], timeout: 0.7)
        controller.cancel()
        XCTAssertEqual(failures, 1)
        XCTAssertTrue(delivered.isEmpty)
        XCTAssertFalse(controller.isRunning)
    }

    func testEmptyFinalKeepsHeardPartialAsUnconfirmed() throws {
        var confirmed: [String] = []
        var unconfirmed: [String] = []
        var failures = 0
        let controller = DictationController(
            onTranscript: { confirmed.append($0) },
            onUnconfirmed: { unconfirmed.append($0) },
            onFailure: { _ in failures += 1 }
        )
        let generation = try controller.beginRecognitionFixture()
        controller.handleRecognition(.transcript("open the", isFinal: false, words: []), generation: generation)
        controller.handleRecognition(.transcript("open the calendar", isFinal: false, words: []), generation: generation)
        controller.handleRecognition(.transcript("", isFinal: true, words: []), generation: generation)
        XCTAssertEqual(unconfirmed, ["open the calendar"])
        XCTAssertTrue(confirmed.isEmpty)
        XCTAssertEqual(failures, 0)
        XCTAssertFalse(controller.isRunning)

        var emptyFailures = 0
        let empty = DictationController(onTranscript: { _ in XCTFail("Nothing was heard") }, onFailure: { _ in emptyFailures += 1 })
        let emptyGeneration = try empty.beginRecognitionFixture()
        empty.handleRecognition(.transcript("", isFinal: true, words: []), generation: emptyGeneration)
        XCTAssertEqual(emptyFailures, 1)
        XCTAssertFalse(empty.isRunning)
    }
}
