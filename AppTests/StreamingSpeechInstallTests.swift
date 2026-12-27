import AVFoundation
import XCTest
@testable import Perry

@MainActor
final class StreamingSpeechInstallTests: XCTestCase {
    func testAHalfDownloadedModelDoesNotCountAsInstalled() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        try FileManager.default.createDirectory(at: directory.appendingPathComponent("decoder.mlmodelc"), withIntermediateDirectories: true)
        try Data().write(to: directory.appendingPathComponent("vocab.json"))
        XCTAssertFalse(StreamingSpeech.isModel(directory))
        for model in ["streaming_encoder.mlmodelc", "joint_decision.mlmodelc"] {
            try FileManager.default.createDirectory(at: directory.appendingPathComponent(model), withIntermediateDirectories: true)
        }
        XCTAssertTrue(StreamingSpeech.isModel(directory))
    }

    /// The decoder takes a minute of sound, and an open microphone is mostly quiet.
    func testQuietBeforeTheFirstWordIsHeldBack() throws {
        let format = try XCTUnwrap(AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true))
        func sound(_ loudness: Int16) throws -> AVAudioPCMBuffer {
            let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1_600))
            buffer.frameLength = 1_600
            for frame in 0..<1_600 { buffer.int16ChannelData![0][frame] = frame % 2 == 0 ? loudness : -loudness }
            return buffer
        }
        var onset = SpeechOnset()
        for tick in 0..<400 { XCTAssertTrue(onset.take(try sound(tick < 3 ? 0 : 60)).isEmpty) }
        XCTAssertEqual(onset.take(try sound(2_000)).count, 7, "The word, and a moment before it")
        XCTAssertEqual(onset.take(try sound(60)).count, 1)
    }
}
