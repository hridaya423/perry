import AVFoundation
import XCTest
@testable import Perry

final class MicCaptureTests: XCTestCase {
    func testATapAVAudioEngineRefusesComesBackAsFalseInsteadOfAnException() {
        let engine = AVAudioEngine()
        let mixer = engine.mainMixerNode
        XCTAssertTrue(MicCapture.installTap(on: mixer, format: nil) { _, _ in })
        XCTAssertFalse(MicCapture.installTap(on: mixer, format: nil) { _, _ in })
        mixer.removeTap(onBus: 0)
    }

    func testAnalyzerOwnsAMicrophoneBufferBeforeItIsYieldedAsynchronously() throws {
        guard #available(macOS 26, *) else { throw XCTSkip("SpeechAnalyzer needs macOS 26") }
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        let tap = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4))
        tap.frameLength = 4
        let channel = try XCTUnwrap(tap.floatChannelData?[0])
        for index in 0..<4 { channel[index] = Float(index) }

        let copied = try XCTUnwrap(AnalyzerRecognitionSession.ownedBuffer(tap, owned: false))
        XCTAssertFalse(copied === tap)
        for index in 0..<4 { channel[index] = -1 }
        XCTAssertEqual((0..<4).map { copied.floatChannelData![0][$0] }, [0, 1, 2, 3])

        let handedOver = try XCTUnwrap(AnalyzerRecognitionSession.ownedBuffer(tap, owned: true))
        XCTAssertTrue(handedOver === tap)
    }
}
