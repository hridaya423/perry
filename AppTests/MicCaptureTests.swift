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

    func testLevelIsTheRootMeanSquareOfTheBuffer() throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1024))
        buffer.frameLength = 1024
        let samples = try XCTUnwrap(buffer.floatChannelData?[0])
        for index in 0..<1024 { samples[index] = index.isMultiple(of: 2) ? 0.5 : -0.5 }
        XCTAssertEqual(MicCapture.rms(buffer), 0.5, accuracy: 1e-6)
        buffer.frameLength = 0
        XCTAssertEqual(MicCapture.rms(buffer), 0)
    }

    func testRealtimeEncoderKeepsEmittingAcrossManyTapBuffers() throws {
        let input = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        let wire = try XCTUnwrap(AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 24_000, channels: 1, interleaved: false))
        let encoder = RealtimePCM16Encoder(converter: try XCTUnwrap(AVAudioConverter(from: input, to: wire)))
        var samples: [Int16] = []
        for chunk in 0..<50 {
            let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: input, frameCapacity: 1024))
            buffer.frameLength = 1024
            let channel = try XCTUnwrap(buffer.floatChannelData?[0])
            for index in 0..<1024 {
                channel[index] = 0.5 * sinf(2 * .pi * 440 * Float(chunk * 1024 + index) / 48_000)
            }
            encoder.encode(buffer).withUnsafeBytes { samples += Array($0.bindMemory(to: Int16.self)) }
        }
        XCTAssertGreaterThan(samples.count, 50 * 512 - 64)
        XCTAssertLessThanOrEqual(samples.count, 50 * 512 + 64)
        let largestStep = zip(samples, samples.dropFirst()).map { abs(Int($1) - Int($0)) }.max() ?? 0
        XCTAssertLessThan(largestStep, 2_300)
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

    func testAnalyzerRefusesAMicrophoneBufferItCannotCopy() throws {
        guard #available(macOS 26, *) else { throw XCTSkip("SpeechAnalyzer needs macOS 26") }
        let format = try XCTUnwrap(AVAudioFormat(commonFormat: .pcmFormatInt32, sampleRate: 48_000, channels: 1, interleaved: false))
        let tap = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4))
        tap.frameLength = 4
        XCTAssertNil(AnalyzerRecognitionSession.ownedBuffer(tap, owned: false))
    }
}
