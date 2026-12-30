import AVFoundation
import PerryBrain
import PerryCore
import Speech
@testable import Perry
import XCTest

final class AnalyzerRecognitionTests: XCTestCase {
    func testOnlyTheExpectedLabelCanFinishAfterDrain() {
        let prefix = "Click Library and wait for Book"
        XCTAssertTrue(VerifiedPlanCompiler.completesSpokenClick(prefix, with: prefix + "."))
        XCTAssertTrue(VerifiedPlanCompiler.completesSpokenClick(prefix, with: prefix + "marks."))
        for changed in ["Click Libraries and wait for Book", "Click Library and wait for Notes",
                        prefix + " two", prefix + "2", prefix + ". No, cancel that."] {
            XCTAssertFalse(VerifiedPlanCompiler.completesSpokenClick(prefix, with: changed), changed)
        }
        for ending in ["Never", "Nine"] {
            XCTAssertFalse(VerifiedPlanCompiler.completesSpokenClick("Click Library and wait for N",
                                                                    with: "Click Library and wait for " + ending))
        }
        XCTAssertFalse(VerifiedPlanCompiler.completesSpokenClick("Set City to York", with: "Set City to Yorkshire"))
    }

#if DEBUG
    // Measure the last active millisecond of the 48 kHz clip independently of tap size.
    static func speechEndFrame(_ chunks: [AVAudioPCMBuffer]) throws -> UInt64 {
        var remaining = chunks.reduce(0) { $0 + Int($1.frameLength) }
        var end = remaining
        var energy: Float = 0
        for chunk in chunks.reversed() {
            let samples = try XCTUnwrap(chunk.floatChannelData?[0])
            for i in (0..<Int(chunk.frameLength)).reversed() {
                energy += samples[i] * samples[i]
                remaining -= 1
                if remaining.isMultiple(of: 48) {
                    if energy > Float(end - remaining) * 0.001 * 0.001 { return UInt64(end) }
                    end = remaining
                    energy = 0
                }
            }
        }
        return try XCTUnwrap(nil, "No voice in the synthesized clip")
    }

    @MainActor
    @discardableResult
    static func play(_ chunks: [AVAudioPCMBuffer], into input: SFSpeechInput, releaseLagMS: UInt64 = 0,
                     afterRelease: [AVAudioPCMBuffer] = [], release: () -> Void) async throws -> (speechEnd: UInt64, released: UInt64) {
        let endFrame = try speechEndFrame(chunks)
        let releaseFrame = endFrame + releaseLagMS * 48
        var released: UInt64?
        let start = DispatchTime.now().uptimeNanoseconds
        var frames: UInt64 = 0
        for chunk in chunks + afterRelease {
            let time = Double(start) / 1e9 + Double(frames) / 48_000
            frames += UInt64(chunk.frameLength)
            let due = start + frames * 1_000_000_000 / 48_000
            let now = DispatchTime.now().uptimeNanoseconds
            if due > now { try await Task.sleep(nanoseconds: due - now) }
            input.appendReplay(chunk, at: time)
            if released == nil && frames >= releaseFrame {
                released = DispatchTime.now().uptimeNanoseconds
                release()
            }
        }
        return (start + endFrame * 1_000_000_000 / 48_000, try XCTUnwrap(released, "Clip ended before key-up"))
    }

    @MainActor
    func testQuietFinalWaitsForReleaseAndCannotSurviveCancellation() async throws {
        guard #available(macOS 26, *),
              let target = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US"))
        else { throw XCTSkip("SpeechTranscriber assets unavailable") }
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        let quiet = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1024))
        quiet.frameLength = 1024
        quiet.floatChannelData![0].initialize(repeating: 0, count: 1024)
        var finals: [String] = []
        let controller = DictationController(onTranscript: { finals.append($0) },
                                            onUnconfirmed: { XCTFail("Unconfirmed: \($0)") })
        controller.fastResults = true
        for word in ["cancelled", "ready"] {
            try controller.startReplay(target: target)
            controller.appendReplay(quiet, at: 0)
            XCTAssertTrue(controller.beginRelease())
            let generation = controller.recognitionGate.generation
            let result = DictationRecognitionEvent.transcript(word, isFinal: true, words: [])
            controller.handleRecognition(result, generation: generation)
            controller.appendReplay(quiet, at: 0.021)
            XCTAssertTrue(finals.isEmpty)
            if word == "cancelled" { controller.cancel() }
            controller.finish { XCTFail("Silence needs no replay") }
            controller.handleRecognition(result, generation: generation)
        }
        XCTAssertEqual(finals, ["ready"])

        let click = try Self.synthesizedSpeech("Click Overview.")
        defer { try? FileManager.default.removeItem(at: click) }
        let prefix = try Self.tapBuffers(from: click)
        let onset = prefix.drop(while: { MicCapture.rms($0) < 0.012 })
        let stopped = expectation(description: "A click interrupted mid-word must not be confirmed")
        let interrupted = DictationController(
            onTranscript: { XCTFail("Clipped command was delivered: \($0)"); stopped.fulfill() },
            onFailure: { _ in stopped.fulfill() }
        )
        interrupted.fastResults = true
        try interrupted.startReplay(target: target)
        for buffer in prefix { interrupted.appendReplay(buffer, at: 0) }
        XCTAssertTrue(interrupted.beginRelease())
        for buffer in onset.prefix(5) { interrupted.appendReplay(buffer, at: 1) }
        interrupted.finish(interruptOnResumption: true, onReplay: {})
        await fulfillment(of: [stopped], timeout: 1)
    }

    @MainActor
    func testReleaseDiscardsAnEarlyFinalWhenMoreWordsArrive() async throws {
        guard #available(macOS 26, *),
              let target = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US"))
        else { throw XCTSkip("SpeechTranscriber assets unavailable") }
        let file = try Self.synthesizedSpeech("I moved the meeting to Thursday and told Sam.")
        defer { try? FileManager.default.removeItem(at: file) }
        let buffers = try Self.tapBuffers(from: file)
        let delivered = expectation(description: "Only the complete utterance is confirmed")
        var finals: [String] = []
        let controller = DictationController(
            onTranscript: { finals.append($0.lowercased()); delivered.fulfill() },
            onUnconfirmed: { XCTFail("Unexpected partial: \($0)") },
            onFailure: { XCTFail("Recognition failed: \($0)") }
        )
        controller.fastResults = true
        try controller.startReplay(target: target)
        let generation = controller.recognitionGate.generation
        let split = buffers.count / 2
        for buffer in buffers[..<split] { controller.appendReplay(buffer, at: 0) }
        XCTAssertTrue(controller.beginRelease())
        let early = DictationRecognitionEvent.transcript("I moved the meeting", isFinal: true, words: [])
        controller.handleRecognition(early, generation: generation)
        XCTAssertTrue(finals.isEmpty)
        for buffer in buffers[split...] { controller.appendReplay(buffer, at: 1) }
        var replayed = false
        controller.finish { replayed = true }
        XCTAssertTrue(replayed)
        XCTAssertNotEqual(controller.recognitionGate.generation, generation)
        controller.handleRecognition(early, generation: generation)
        await fulfillment(of: [delivered], timeout: 5)
        XCTAssertEqual(finals.count, 1)
        let text = try XCTUnwrap(finals.first)
        XCTAssertTrue(text.contains("meeting") && text.contains("thursday") && text.contains("sam"), text)
    }
#endif

    static func synthesizedSpeech(_ sentence: String) throws -> URL {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).aiff")
        let say = Process()
        say.executableURL = URL(fileURLWithPath: "/usr/bin/say")
        say.arguments = ["-o", file.path, sentence]
        try say.run()
        say.waitUntilExit()
        XCTAssertEqual(say.terminationStatus, 0)
        return file
    }

    static func tapBuffers(from url: URL) throws -> [AVAudioPCMBuffer] {
        let file = try AVAudioFile(forReading: url)
        let tap = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        let converter = try XCTUnwrap(AVAudioConverter(from: file.processingFormat, to: tap))
        let source = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length)))
        try file.read(into: source)
        let whole = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: tap, frameCapacity: AVAudioFrameCount(Double(source.frameLength) * 48_000 / file.processingFormat.sampleRate) + 1024))
        var supplied = false
        let status = converter.convert(to: whole, error: nil) { _, status in
            if supplied { status.pointee = .endOfStream; return nil }
            supplied = true
            status.pointee = .haveData
            return source
        }
        XCTAssertNotEqual(status, .error)
        var chunks: [AVAudioPCMBuffer] = []
        var offset: AVAudioFrameCount = 0
        while offset < whole.frameLength {
            let count = min(MicCapture.speechTapFrames, whole.frameLength - offset)
            let chunk = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: tap, frameCapacity: count))
            chunk.frameLength = count
            memcpy(chunk.floatChannelData![0], whole.floatChannelData![0] + Int(offset), Int(count) * MemoryLayout<Float>.size)
            chunks.append(chunk)
            offset += count
        }
        return chunks
    }
}
