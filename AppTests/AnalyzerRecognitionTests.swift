import AVFoundation
import PerryBrain
import PerryCore
import Speech
@testable import Perry
import XCTest

final class AnalyzerRecognitionTests: XCTestCase {
    func testStreamingFinalRequiresCompleteAgreementAndPreservesCapitalization() {
        XCTAssertEqual(StreamingSpeech.confirmedText("click overview", matching: "Click Overview."), "Click Overview")
        XCTAssertNil(StreamingSpeech.confirmedText("click overview", matching: nil))
        XCTAssertNil(StreamingSpeech.confirmedText("click overview", matching: "Play overview"))
        XCTAssertNil(StreamingSpeech.confirmedText("click save", matching: "Click save no cancel"))
        XCTAssertNil(StreamingSpeech.confirmedText("do not send", matching: "Do send"))
        XCTAssertNil(StreamingSpeech.confirmedText("click fifteen", matching: "Click fifty"))
        XCTAssertNil(StreamingSpeech.confirmedText("set name to abc", matching: "Set name to ABC"))
    }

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

    func testSpeechClockIsIndependentOfTapSize() throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        for size in [128, 192, 256, 1024] {
            var buffers: [AVAudioPCMBuffer] = []
            for first in stride(from: 0, to: 2301, by: size) {
                let length = min(size, 2301 - first)
                let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(length)))
                buffer.frameLength = buffer.frameCapacity
                let samples = try XCTUnwrap(buffer.floatChannelData?[0])
                for i in 0..<length { samples[i] = first + i == 1023 ? 0.1 : 0 }
                buffers.append(buffer)
            }
            XCTAssertEqual(try Self.speechEndFrame(buffers), 1056)
        }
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
    func testPacedReleaseAcrossUtterances() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_SPEECH_RELEASE_BENCH"] == "1" else {
            throw XCTSkip("Set PERRY_SPEECH_RELEASE_BENCH=1 for real-time audio")
        }
        guard #available(macOS 26, *),
              let target = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US"))
        else { throw XCTSkip("SpeechTranscriber assets unavailable") }
        let phrases = [
            ("Open the calendar", "calendar"),
            ("Show me my unread messages", "messages"),
            ("Find the most recent document", "document"),
            ("Make the text a little larger", "larger"),
            ("Set the volume to fifty", "50|fifty"),
            ("Do not send that message", "not|n’t|n't")
        ]
        for (phrase, expected) in phrases {
            let file = try Self.synthesizedSpeech(phrase)
            defer { try? FileManager.default.removeItem(at: file) }
            let input = SFSpeechInput()
            input.replayTarget = target
            XCTAssertTrue(try input.startIfReady())
            var finish: Task<Void, Error>?
            try await Self.play(Self.tapBuffers(from: file), into: input) {
                let released = DispatchTime.now().uptimeNanoseconds
                finish = Task {
                    try await input.drainAfterRelease()
                    let (text, _) = await input.finalize()
                    let milliseconds = Double(DispatchTime.now().uptimeNanoseconds - released) / 1e6
                    print("SPEECHFINAL", milliseconds, "confirmed", input.allowsSpeechPlan, "heard", text)
                    XCTAssertTrue(input.allowsSpeechPlan, phrase)
                    XCTAssertTrue(expected.split(separator: "|").contains { text.lowercased().contains($0) }, text)
                }
            }
            try await XCTUnwrap(finish).value
            input.cancel()
        }
    }

    @MainActor
    func testSpokenCorrectionAfterAPauseCannotConfirmTheEarlierClick() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_SPEECH_RELEASE_BENCH"] == "1" else {
            throw XCTSkip("Set PERRY_SPEECH_RELEASE_BENCH=1 for real-time audio")
        }
        guard #available(macOS 26, *),
              let target = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US"))
        else { throw XCTSkip("SpeechTranscriber assets unavailable") }
        let command = try Self.synthesizedSpeech("Click overview and wait for details.")
        defer { try? FileManager.default.removeItem(at: command) }
        let correction = try Self.synthesizedSpeech("No, cancel that.")
        defer { try? FileManager.default.removeItem(at: correction) }
        let chunks = try Self.tapBuffers(from: command) + Self.tapBuffers(from: correction)
        let input = SFSpeechInput()
        input.replayTarget = target
        XCTAssertTrue(try input.startIfReady())
        defer { input.cancel() }
        var final: Task<String, Error>?
        try await Self.play(chunks, into: input) {
            XCTAssertFalse(input.allowsSpeechPlan)
            final = Task {
                try await input.drainAfterRelease()
                return await input.finalize().transcript
            }
        }
        let result = try await XCTUnwrap(final).value
        XCTAssertTrue(result.lowercased().contains("cancel"), result)
        XCTAssertNil(VerifiedPlanCompiler.compile(result))
        XCTAssertNil(input.preparedSpeech)
    }

    @MainActor
    func testVoiceResumingJustAfterReleaseBlocksTheEarlierClick() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_SPEECH_RELEASE_BENCH"] == "1" else {
            throw XCTSkip("Set PERRY_SPEECH_RELEASE_BENCH=1 for real-time audio")
        }
        guard #available(macOS 26, *),
              let target = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US"))
        else { throw XCTSkip("SpeechTranscriber assets unavailable") }
        let command = try Self.synthesizedSpeech("Click overview and wait for details.")
        defer { try? FileManager.default.removeItem(at: command) }
        let correction = try Self.synthesizedSpeech("No, cancel that.")
        defer { try? FileManager.default.removeItem(at: correction) }
        let audio = try Self.tapBuffers(from: command)
        let width = Int(MicCapture.speechTapFrames)
        let end = (Int(try Self.speechEndFrame(audio)) + width - 1) / width
        let resumed = try Self.tapBuffers(from: correction).drop(while: { MicCapture.rms($0) <= 0.01 })
        XCTAssertFalse(resumed.isEmpty)
        let quietCount = 960 / width
        guard quietCount >= 3 else { throw XCTSkip("The 20 ms interruption drill needs short taps") }
        let quiet = Array(audio.dropFirst(end).prefix(quietCount))
        XCTAssertEqual(quiet.count, quietCount)
        XCTAssertTrue(quiet.allSatisfy { MicCapture.rms($0) <= SpeechReleaseTail.quietLevel })
        let input = SFSpeechInput()
        input.replayTarget = target
        XCTAssertTrue(try input.startIfReady())
        defer { input.cancel() }
        var final: Task<String, Error>?
        try await Self.play(Array(audio.prefix(end)), into: input, afterRelease: quiet + resumed) {
            final = Task {
                try await input.drainAfterRelease()
                return await input.finalize().transcript
            }
        }
        let result = try await XCTUnwrap(final).value
        XCTAssertTrue(result.isEmpty, result)
        XCTAssertFalse(input.allowsSpeechPlan)
        XCTAssertNil(input.preparedSpeech)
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

    func testSpokenFileTranscribesThroughTheTapPath() async throws {
        guard #available(macOS 26, *) else { throw XCTSkip("SpeechAnalyzer needs macOS 26") }
        let locale = Locale(identifier: "en-US")
        async let dictation = AnalyzerRecognitionSession.readyTarget(for: locale)
        async let talk = AnalyzerRecognitionSession.readyTarget(for: locale)
        guard let target = await dictation else {
            throw XCTSkip("SpeechTranscriber assets are not available on this Mac")
        }
        let other = await talk
        XCTAssertTrue(target.format === other?.format)
        let file = try Self.synthesizedSpeech("I moved the meeting to Thursday and told Sam.")
        defer { try? FileManager.default.removeItem(at: file) }

        let events = AsyncStream<DictationRecognitionEvent>.makeStream()
        let session = AnalyzerRecognitionSession(target: target, words: ["Sam"]) { events.continuation.yield($0) }
        for buffer in try Self.tapBuffers(from: file) {
            session.append(buffer, owned: false)
        }
        session.endAudio()

        var final: (String, [SpokenWord])?
        var partials = 0
        for await event in events.stream {
            switch event {
            case .transcript(let text, isFinal: false, _): if !text.isEmpty { partials += 1 }
            case .transcript(let text, isFinal: true, let words): final = (text, words)
            case .failure(let error): XCTFail("\(error)")
            case .streamed: break
            }
            if final != nil { break }
        }
        let (text, words) = try XCTUnwrap(final)
        let lowered = text.lowercased()
        XCTAssertTrue(lowered.contains("meeting"), text)
        XCTAssertTrue(lowered.contains("thursday"), text)
        XCTAssertTrue(lowered.contains("sam"), text)
        XCTAssertGreaterThan(partials, 0)
        XCTAssertFalse(words.isEmpty)
        XCTAssertEqual(words.map(\.start), words.map(\.start).sorted())
        print("ANALYZER:", text, words.map { "\($0.text)@\(String(format: "%.2f", $0.start))" })
    }

    func testLoopbackSpeechReachesTheTranscriptThroughTheMicrophonePath() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_LOOPBACK_DRILL"] == "1" else { throw XCTSkip("Set PERRY_LOOPBACK_DRILL=1 to run the loopback drill") }
        guard #available(macOS 26, *) else { throw XCTSkip("SpeechAnalyzer needs macOS 26") }
        guard AVCaptureDevice.authorizationStatus(for: .audio) == .authorized else {
            throw XCTSkip("Microphone access is not granted to the test host. The drill never requests it, because the prompt blocks an unattended run. Grant it once in System Settings, Privacy & Security, Microphone.")
        }
        guard SFSpeechRecognizer.authorizationStatus() == .authorized else {
            throw XCTSkip("Speech recognition access is not granted to the test host. The drill never requests it.")
        }
        guard let device = DictationController.availableInputDevices().first(where: { $0.name.contains("BlackHole") }) else {
            throw XCTSkip("No BlackHole loopback device on this Mac")
        }
        let locale = Locale(identifier: "en-US")
        guard let target = await AnalyzerRecognitionSession.prepare(locale: locale) else { throw XCTSkip("No SpeechTranscriber assets") }
        AnalyzerTarget.remember(target, for: locale)

        let heard = expectation(description: "transcript")
        var transcript: String?
        var peak = 0.0
        let controller = DictationController(
            onTranscript: { transcript = $0; heard.fulfill() },
            onLevel: { _, level in peak = max(peak, level) },
            onFailure: { XCTFail("dictation failed: \($0)"); heard.fulfill() },
            onFallback: { XCTFail("capture fell back to another input device") }
        )
        controller.allowsDeviceFallback = false
        controller.configure(DictationPreferences(language: .fixed(identifier: "en-US"), customWords: ["Sam"], inputDeviceID: device.id))
        try controller.start()
        XCTAssertTrue(controller.activeInputDeviceName().contains("BlackHole"), controller.activeInputDeviceName())
        let say = Process()
        say.executableURL = URL(fileURLWithPath: "/usr/bin/say")
        say.arguments = ["-a", device.name, "I moved the meeting to Thursday and told Sam."]
        try say.run()
        say.waitUntilExit()
        try await Task.sleep(for: .milliseconds(600))
        controller.finish()
        await fulfillment(of: [heard], timeout: 10)
        print("LOOPBACK:", transcript ?? "nil", "peak", peak)
        let lowered = try XCTUnwrap(transcript).lowercased()
        XCTAssertGreaterThan(peak, 0.01)
        XCTAssertTrue(lowered.contains("thursday"), lowered)
        XCTAssertTrue(lowered.contains("sam"), lowered)
    }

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
