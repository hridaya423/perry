import AVFoundation
import XCTest
@testable import Perry

final class DictationControllerTests: XCTestCase {
    func testCancelledFinalizationCannotDeliverIntoReplacementInvocation() throws {
        var invocation = VoiceInvocationGate()
        var transcripts: [String] = []
        let controller = DictationController(onTranscript: { text in
            guard let id = invocation.id, invocation.claim(id) else { return }
            transcripts.append(text)
        })
        invocation.begin()
        let oldGeneration = try controller.beginRecognitionFixture()
        controller.finish()
        controller.cancel()
        invocation.begin()
        let replacementID = invocation.id

        controller.handleRecognition(.transcript("old command", isFinal: true, words: []), generation: oldGeneration)

        XCTAssertTrue(transcripts.isEmpty)
        XCTAssertEqual(invocation.id, replacementID)
        let newGeneration = try controller.beginRecognitionFixture()
        controller.handleRecognition(.transcript("new command", isFinal: true, words: []), generation: newGeneration)
        XCTAssertEqual(transcripts, ["new command"])
        XCTAssertNil(invocation.id)
    }

    func testCancelledRecognitionIgnoresPartialAndFinalCallbacks() throws {
        var transcripts: [String] = []
        var partials: [String] = []
        let controller = DictationController(
            onTranscript: { transcripts.append($0) },
            onPartial: { partials.append($0) }
        )
        let generation = try controller.beginRecognitionFixture()
        controller.cancel()

        controller.handleRecognition(.transcript("late", isFinal: false, words: []), generation: generation)
        controller.handleRecognition(.transcript("late command", isFinal: true, words: []), generation: generation)

        XCTAssertTrue(transcripts.isEmpty)
        XCTAssertTrue(partials.isEmpty)
    }

    func testOnDeviceRequestCannotPermitServerRecognition() throws {
        let request = try DictationController.makeOnDeviceRequest(
            supported: true,
            customWords: ["Perry", "DaVinci"]
        )

        XCTAssertTrue(request.requiresOnDeviceRecognition)
        XCTAssertTrue(request.shouldReportPartialResults)
        XCTAssertEqual(request.contextualStrings, ["Perry", "DaVinci"])
    }
}
