import AVFoundation
import Foundation
import os
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay
import Speech
import XCTest
@testable import Perry

private func voiceBenchNowNs() -> UInt64 {
    clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
}

private func voiceBenchElapsedMs(since startNs: UInt64) -> Double {
    Double(voiceBenchNowNs() &- startNs) / 1_000_000.0
}

private struct VoiceBenchConfig {
    let runs: Int
    let timeoutSeconds: Double
    let outputPath: String?

    static func load(environment: [String: String] = ProcessInfo.processInfo.environment) -> VoiceBenchConfig {
        let runs = min(max(Int(environment["PERRY_VOICE_BENCH_RUNS"] ?? "") ?? 5, 1), 20)
        let timeoutSeconds = min(max(Double(environment["PERRY_VOICE_BENCH_TIMEOUT_SEC"] ?? "") ?? 10.0, 3.0), 30.0)
        let rawOut = environment["PERRY_VOICE_BENCH_OUT"]?.trimmingCharacters(in: .whitespacesAndNewlines)
        let outputPath = (rawOut?.isEmpty == false) ? rawOut : nil
        return VoiceBenchConfig(runs: runs, timeoutSeconds: timeoutSeconds, outputPath: outputPath)
    }
}

private struct VoiceBenchStats {
    let count: Int
    let minMs: Double
    let p50Ms: Double
    let p95Ms: Double
    let maxMs: Double
    let meanMs: Double

    init(_ values: [Double]) {
        let sorted = values.sorted()
        count = sorted.count
        guard !sorted.isEmpty else {
            minMs = 0; p50Ms = 0; p95Ms = 0; maxMs = 0; meanMs = 0
            return
        }
        minMs = sorted.first!
        maxMs = sorted.last!
        meanMs = sorted.reduce(0, +) / Double(sorted.count)
        p50Ms = Self.percentile(sorted, 50)
        p95Ms = Self.percentile(sorted, 95)
    }

    private static func percentile(_ sorted: [Double], _ p: Double) -> Double {
        guard sorted.count > 1 else { return sorted[0] }
        let position = (p / 100.0) * Double(sorted.count - 1)
        let lower = Int(floor(position))
        let upper = Int(ceil(position))
        if lower == upper { return sorted[lower] }
        let weight = position - Double(lower)
        return sorted[lower] + (sorted[upper] - sorted[lower]) * weight
    }

    func jsonObject() -> [String: Any] {
        [
            "n": count,
            "min_ms": (minMs * 1000).rounded() / 1000,
            "p50_ms": (p50Ms * 1000).rounded() / 1000,
            "p95_ms": (p95Ms * 1000).rounded() / 1000,
            "max_ms": (maxMs * 1000).rounded() / 1000,
            "mean_ms": (meanMs * 1000).rounded() / 1000,
        ]
    }
}

private enum VoiceBenchPCM {
    struct NonSilentHit: Sendable {
        let frameIndex: Int
        let peakNormalized: Double
    }

    static func firstNonSilentFrame(in buffer: AVAudioPCMBuffer, threshold: Double = 1e-4) -> NonSilentHit? {
        let frameCount = Int(buffer.frameLength)
        let channelCount = Int(buffer.format.channelCount)
        guard frameCount > 0, channelCount > 0 else { return nil }
        let interleaved = buffer.format.isInterleaved

        if let channels = buffer.floatChannelData {
            var firstFrame: Int?
            var peak = 0.0
            if interleaved {
                let data = channels[0]
                for frame in 0..<frameCount {
                    let base = frame * channelCount
                    for ch in 0..<channelCount {
                        let mag = abs(Double(data[base + ch]))
                        if mag > peak { peak = mag }
                        if firstFrame == nil, mag > threshold { firstFrame = frame }
                    }
                }
            } else {
                for frame in 0..<frameCount {
                    for ch in 0..<channelCount {
                        let mag = abs(Double(channels[ch][frame]))
                        if mag > peak { peak = mag }
                        if firstFrame == nil, mag > threshold { firstFrame = frame }
                    }
                }
            }
            return firstFrame.map { NonSilentHit(frameIndex: $0, peakNormalized: peak) }
        }

        if let channels = buffer.int16ChannelData {
            var firstFrame: Int?
            var peak = 0.0
            if interleaved {
                let data = channels[0]
                for frame in 0..<frameCount {
                    let base = frame * channelCount
                    for ch in 0..<channelCount {
                        let mag = abs(Double(data[base + ch])) / 32_768.0
                        if mag > peak { peak = mag }
                        if firstFrame == nil, mag > threshold { firstFrame = frame }
                    }
                }
            } else {
                for frame in 0..<frameCount {
                    for ch in 0..<channelCount {
                        let mag = abs(Double(channels[ch][frame])) / 32_768.0
                        if mag > peak { peak = mag }
                        if firstFrame == nil, mag > threshold { firstFrame = frame }
                    }
                }
            }
            return firstFrame.map { NonSilentHit(frameIndex: $0, peakNormalized: peak) }
        }

        if let channels = buffer.int32ChannelData {
            var firstFrame: Int?
            var peak = 0.0
            if interleaved {
                let data = channels[0]
                for frame in 0..<frameCount {
                    let base = frame * channelCount
                    for ch in 0..<channelCount {
                        let mag = abs(Double(data[base + ch])) / 2_147_483_648.0
                        if mag > peak { peak = mag }
                        if firstFrame == nil, mag > threshold { firstFrame = frame }
                    }
                }
            } else {
                for frame in 0..<frameCount {
                    for ch in 0..<channelCount {
                        let mag = abs(Double(channels[ch][frame])) / 2_147_483_648.0
                        if mag > peak { peak = mag }
                        if firstFrame == nil, mag > threshold { firstFrame = frame }
                    }
                }
            }
            return firstFrame.map { NonSilentHit(frameIndex: $0, peakNormalized: peak) }
        }

        return nil
    }

    static func firstNonSilentInt16Sample(in pcm: Data, threshold: Double = 1e-4) -> NonSilentHit? {
        let count = pcm.count / 2
        guard count > 0 else { return nil }
        var firstIndex: Int?
        var peak = 0.0
        pcm.withUnsafeBytes { raw in
            for index in 0..<count {
                let sample = Int16(littleEndian: raw.loadUnaligned(fromByteOffset: index * 2, as: Int16.self))
                let mag = abs(Double(sample)) / 32_768.0
                if mag > peak { peak = mag }
                if firstIndex == nil, mag > threshold { firstIndex = index }
            }
        }
        return firstIndex.map { NonSilentHit(frameIndex: $0, peakNormalized: peak) }
    }

    static func commonFormatName(_ format: AVAudioCommonFormat) -> String {
        switch format {
        case .pcmFormatFloat32: return "float32"
        case .pcmFormatFloat64: return "float64"
        case .pcmFormatInt16: return "int16"
        case .pcmFormatInt32: return "int32"
        case .otherFormat: return "other"
        @unknown default: return "unknown"
        }
    }
}

private enum VoiceBenchReport {
    static func emit(section: String, payload: [String: Any], outputPath: String?) {
        var wrapped = payload
        wrapped["section"] = section
        wrapped["os"] = ProcessInfo.processInfo.operatingSystemVersionString
        if let jsonData = try? JSONSerialization.data(withJSONObject: wrapped, options: [.sortedKeys]),
           let jsonText = String(data: jsonData, encoding: .utf8) {
            print("VOICE_BENCH_JSON[\(section)]: \(jsonText)")
        }
        guard let outputPath else { return }
        let targetURL: URL
        if outputPath.hasSuffix(".json") {
            let base = URL(fileURLWithPath: outputPath)
            let dir = base.deletingLastPathComponent()
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let stem = base.deletingPathExtension().lastPathComponent
            targetURL = dir.appendingPathComponent("\(stem)-\(section).json")
        } else {
            let dir = URL(fileURLWithPath: outputPath, isDirectory: true)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            targetURL = dir.appendingPathComponent("\(section).json")
        }
        if let pretty = try? JSONSerialization.data(withJSONObject: wrapped, options: [.prettyPrinted, .sortedKeys]) {
            try? pretty.write(to: targetURL)
        }
    }
}

private struct SystemSynthesisTrial: Sendable {
    let firstBufferMs: Double
    let firstNonSilentPCMMs: Double
    let leadingSilenceMs: Double
    let sampleRate: Double
    let commonFormat: String
    let peak: Double
}

private enum VoiceBenchError: LocalizedError {
    case timedOut(String)
    case processFailed(String)
    case noAudio(String)

    var errorDescription: String? {
        switch self {
        case .timedOut(let detail): return "Voice benchmark timed out: \(detail)"
        case .processFailed(let detail): return "Voice benchmark helper failed: \(detail)"
        case .noAudio(let detail): return "Voice benchmark produced no non-silent audio: \(detail)"
        }
    }
}

private final class SystemSynthesisCapture: @unchecked Sendable {
    private let lock = NSLock()
    private var finished = false
    private var firstBufferMs: Double?
    private var cumulativeSilentFrames = 0

    @MainActor
    func measure(
        synthesizer: AVSpeechSynthesizer,
        text: String,
        voice: AVSpeechSynthesisVoice,
        rate: Float,
        timeoutSeconds: Double
    ) async throws -> SystemSynthesisTrial {
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = voice
        utterance.rate = rate
        utterance.volume = 1.0
        let startNs = voiceBenchNowNs()

        defer {
            synthesizer.stopSpeaking(at: .immediate)
        }

        return try await withCheckedThrowingContinuation { continuation in
            let complete: @Sendable (Result<SystemSynthesisTrial, Error>) -> Void = { result in
                self.lock.lock()
                let shouldResume = !self.finished
                if shouldResume { self.finished = true }
                self.lock.unlock()
                guard shouldResume else { return }
                continuation.resume(with: result)
            }

            let timer = Task {
                do { try await Task.sleep(for: .seconds(timeoutSeconds)) } catch { return }
                complete(.failure(VoiceBenchError.timedOut("AVSpeechSynthesizer.write (\(timeoutSeconds)s)")))
            }

            synthesizer.write(utterance) { buffer in
                let nowNs = voiceBenchNowNs()
                let elapsedMs = Double(nowNs &- startNs) / 1_000_000.0
                guard let pcm = buffer as? AVAudioPCMBuffer else { return }
                if pcm.frameLength == 0 {
                    timer.cancel()
                    complete(.failure(VoiceBenchError.noAudio("AVSpeechSynthesizer ended without non-silent PCM")))
                    return
                }

                self.lock.lock()
                if self.finished {
                    self.lock.unlock()
                    return
                }
                if self.firstBufferMs == nil {
                    self.firstBufferMs = elapsedMs
                }
                let priorSilentFrames = self.cumulativeSilentFrames
                self.lock.unlock()

                if let hit = VoiceBenchPCM.firstNonSilentFrame(in: pcm) {
                    self.lock.lock()
                    let firstBuf = self.firstBufferMs ?? elapsedMs
                    self.lock.unlock()
                    let leadingFrames = priorSilentFrames + hit.frameIndex
                    let rateHz = pcm.format.sampleRate > 0 ? pcm.format.sampleRate : 22_050
                    let trial = SystemSynthesisTrial(
                        firstBufferMs: firstBuf,
                        firstNonSilentPCMMs: elapsedMs,
                        leadingSilenceMs: Double(leadingFrames) / rateHz * 1000.0,
                        sampleRate: rateHz,
                        commonFormat: VoiceBenchPCM.commonFormatName(pcm.format.commonFormat),
                        peak: hit.peakNormalized
                    )
                    timer.cancel()
                    complete(.success(trial))
                } else {
                    self.lock.lock()
                    self.cumulativeSilentFrames += Int(pcm.frameLength)
                    self.lock.unlock()
                }
            }
        }
    }
}

final class VoiceLatencyBenchTests: XCTestCase {
    private static let singleSentence = "I moved the meeting to Thursday and told Sam."
    private static let multiSentence = "I checked your calendar for Thursday afternoon. Your design review moved to three o'clock with Sam. I also updated the invite notes for the team."

    @MainActor
    func testLocalSystemSpeechFirstNonSilentPCMLatency() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PERRY_VOICE_BENCH"] == "1")
        let config = VoiceBenchConfig.load()
        let perryVoice = VoiceController.speakingVoice(for: "en-US")
        let fallbackVoice = AVSpeechSynthesisVoice(language: "en-US")
        guard let voice = perryVoice ?? fallbackVoice else {
            throw XCTSkip("No local en-US AVSpeechSynthesisVoice is available on this Mac")
        }
        let voiceSource = perryVoice != nil ? "perry-natural" : "system-default"
        let rate = VoiceController.speechRate(for: 1.0)

        var uncachedLookupMs: [Double] = []
        var cachedLookupMs: [Double] = []
        for _ in 0..<config.runs {
            VoiceController.clearVoiceCaches()
            let t0 = voiceBenchNowNs()
            _ = VoiceController.speakingVoice(for: "en-US")
            uncachedLookupMs.append(voiceBenchElapsedMs(since: t0))

            let t1 = voiceBenchNowNs()
            _ = VoiceController.speakingVoice(for: "en-US")
            cachedLookupMs.append(voiceBenchElapsedMs(since: t1))
        }
        let uncachedStats = VoiceBenchStats(uncachedLookupMs)
        let cachedStats = VoiceBenchStats(cachedLookupMs)

        let coldSynth = AVSpeechSynthesizer()
        let coldTrial = try await SystemSynthesisCapture().measure(
            synthesizer: coldSynth,
            text: Self.singleSentence,
            voice: voice,
            rate: rate,
            timeoutSeconds: config.timeoutSeconds
        )
        XCTAssertGreaterThan(coldTrial.peak, 1e-4)
        XCTAssertGreaterThan(coldTrial.firstNonSilentPCMMs, 0)

        let prewarmStart = voiceBenchNowNs()
        let controller = VoiceController(
            overlayState: PerryCursorState(), workers: ScreenWorkerService(), notifier: SilentBenchNotifier(),
            supportDirectory: { nil }, hooks: VoiceController.Hooks()
        )
        let original = controller.synthesizer
        let prewarmed = await controller.prewarmSystemVoiceAndWait(
            voice,
            rate: 1.0,
            timeout: .seconds(config.timeoutSeconds)
        )
        let prewarmMs = voiceBenchElapsedMs(since: prewarmStart)
        XCTAssertTrue(prewarmed, "VoiceController.prewarmSystemVoiceAndWait did not complete within timeout")

        let warmSynth = controller.synthesizer
        XCTAssertFalse(warmSynth === original)
        warmSynth.delegate = nil
        var warmFirstBufferMs: [Double] = []
        var warmFirstNonSilentMs: [Double] = []
        var warmLeadingSilenceMs: [Double] = []
        for _ in 0..<config.runs {
            let trial = try await SystemSynthesisCapture().measure(
                synthesizer: warmSynth,
                text: Self.singleSentence,
                voice: voice,
                rate: rate,
                timeoutSeconds: config.timeoutSeconds
            )
            XCTAssertGreaterThan(trial.peak, 1e-4)
            warmFirstBufferMs.append(trial.firstBufferMs)
            warmFirstNonSilentMs.append(trial.firstNonSilentPCMMs)
            warmLeadingSilenceMs.append(trial.leadingSilenceMs)
        }

        let chunks = VoiceController.neuralSpeechChunks(from: Self.multiSentence)
        let firstChunk = try XCTUnwrap(chunks.first)
        XCTAssertGreaterThan(chunks.count, 1)

        var fullMultiMs: [Double] = []
        var firstChunkMs: [Double] = []
        for run in 0..<config.runs {
            if run.isMultiple(of: 2) {
                let full = try await SystemSynthesisCapture().measure(
                    synthesizer: warmSynth, text: Self.multiSentence, voice: voice, rate: rate, timeoutSeconds: config.timeoutSeconds
                )
                let first = try await SystemSynthesisCapture().measure(
                    synthesizer: warmSynth, text: firstChunk, voice: voice, rate: rate, timeoutSeconds: config.timeoutSeconds
                )
                fullMultiMs.append(full.firstNonSilentPCMMs)
                firstChunkMs.append(first.firstNonSilentPCMMs)
            } else {
                let first = try await SystemSynthesisCapture().measure(
                    synthesizer: warmSynth, text: firstChunk, voice: voice, rate: rate, timeoutSeconds: config.timeoutSeconds
                )
                let full = try await SystemSynthesisCapture().measure(
                    synthesizer: warmSynth, text: Self.multiSentence, voice: voice, rate: rate, timeoutSeconds: config.timeoutSeconds
                )
                firstChunkMs.append(first.firstNonSilentPCMMs)
                fullMultiMs.append(full.firstNonSilentPCMMs)
            }
        }

        let warmBufferStats = VoiceBenchStats(warmFirstBufferMs)
        let warmNonSilentStats = VoiceBenchStats(warmFirstNonSilentMs)
        let warmSilenceStats = VoiceBenchStats(warmLeadingSilenceMs)
        let fullMultiStats = VoiceBenchStats(fullMultiMs)
        let firstChunkStats = VoiceBenchStats(firstChunkMs)

        XCTAssertLessThanOrEqual(cachedStats.p50Ms, max(uncachedStats.p50Ms, 1.0))

        let payload: [String: Any] = [
            "voice_source": voiceSource,
            "voice_identifier": voice.identifier,
            "voice_name": voice.name,
            "voice_quality_raw": voice.quality.rawValue,
            "sample_rate": coldTrial.sampleRate,
            "common_format": coldTrial.commonFormat,
            "voice_lookup_before_uncached_ms": uncachedStats.jsonObject(),
            "voice_lookup_after_cached_ms": cachedStats.jsonObject(),
            "tts_before_cold_first_buffer_ms": (coldTrial.firstBufferMs * 1000).rounded() / 1000,
            "tts_before_cold_first_non_silent_pcm_ms": (coldTrial.firstNonSilentPCMMs * 1000).rounded() / 1000,
            "tts_before_cold_leading_silence_ms": (coldTrial.leadingSilenceMs * 1000).rounded() / 1000,
            "tts_prewarm_ms": (prewarmMs * 1000).rounded() / 1000,
            "tts_after_warm_first_buffer_ms": warmBufferStats.jsonObject(),
            "tts_after_warm_first_non_silent_pcm_ms": warmNonSilentStats.jsonObject(),
            "tts_after_warm_leading_silence_ms": warmSilenceStats.jsonObject(),
            "tts_multi_sentence_before_unchunked_ms": fullMultiStats.jsonObject(),
            "tts_multi_sentence_after_first_chunk_ms": firstChunkStats.jsonObject(),
            "multi_sentence_chunk_count": chunks.count,
        ]
        VoiceBenchReport.emit(section: "local-system-tts", payload: payload, outputPath: config.outputPath)
        print(String(
            format: "VOICE_BENCH[system-tts] voice=%@ (%@) lookup: %.3f->%.3f ms | cold->warm first-non-silent-PCM: %.2f->%.2f ms (p95 %.2f ms, prewarm %.2f ms) | multi-sentence unchunked->chunked p50: %.2f->%.2f ms",
            voice.name, voiceSource, uncachedStats.p50Ms, cachedStats.p50Ms,
            coldTrial.firstNonSilentPCMMs, warmNonSilentStats.p50Ms, warmNonSilentStats.p95Ms, prewarmMs,
            fullMultiStats.p50Ms, firstChunkStats.p50Ms
        ))
    }

    @MainActor
    func testLocalNeuralAndKokoroVoicePathBeforeAfter() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PERRY_VOICE_BENCH"] == "1")
        let config = VoiceBenchConfig.load()

        // Part A: Real local Kokoro synthesis to first non-silent PCM when installed.
        var kokoroPayload: [String: Any] = ["available": false]
        let hasHelper = Bundle.main.url(forAuxiliaryExecutable: "perry-voice") != nil
        if KokoroVoice.isInstalled, hasHelper {
            let voiceID = PerryPreferences.kokoroVoice ?? KokoroVoice.defaultVoice
            let voice = KokoroVoice(voice: voiceID, speed: 1.0)
            let coldTimeout = min(max(config.timeoutSeconds, 15.0), 30.0)
            let cold = try await Self.measureNeuralFirstNonSilentPCM(
                voice: voice,
                text: Self.singleSentence,
                timeoutSeconds: coldTimeout
            )
            XCTAssertGreaterThan(cold.peak, 1e-4)
            if ProcessInfo.processInfo.environment["PERRY_KOKORO_IDLE_BENCH"] == "1" {
                try await Task.sleep(for: .seconds(65))
                let resumed = try await Self.measureNeuralFirstNonSilentPCM(
                    voice: voice, text: Self.singleSentence, timeoutSeconds: coldTimeout
                )
                XCTAssertGreaterThan(resumed.peak, 1e-4)
                print("KOKORO_RESUME after=65s first_non_silent_pcm_ms=\(resumed.firstNonSilentMs)")
            }

            let chunks = VoiceController.neuralSpeechChunks(from: Self.multiSentence)
            let firstChunk = try XCTUnwrap(chunks.first)
            var unchunkedMs: [Double] = []
            var chunkedMs: [Double] = []
            for run in 0..<config.runs {
                if run.isMultiple(of: 2) {
                    let full = try await Self.measureNeuralFirstNonSilentPCM(voice: voice, text: Self.multiSentence, timeoutSeconds: config.timeoutSeconds)
                    let first = try await Self.measureNeuralFirstNonSilentPCM(voice: voice, text: firstChunk, timeoutSeconds: config.timeoutSeconds)
                    unchunkedMs.append(full.firstNonSilentMs)
                    chunkedMs.append(first.firstNonSilentMs)
                } else {
                    let first = try await Self.measureNeuralFirstNonSilentPCM(voice: voice, text: firstChunk, timeoutSeconds: config.timeoutSeconds)
                    let full = try await Self.measureNeuralFirstNonSilentPCM(voice: voice, text: Self.multiSentence, timeoutSeconds: config.timeoutSeconds)
                    chunkedMs.append(first.firstNonSilentMs)
                    unchunkedMs.append(full.firstNonSilentMs)
                }
            }
            let unchunkedStats = VoiceBenchStats(unchunkedMs)
            let chunkedStats = VoiceBenchStats(chunkedMs)
            kokoroPayload = [
                "available": true,
                "voice": voiceID,
                "cold_first_non_silent_pcm_ms": (cold.firstNonSilentMs * 1000).rounded() / 1000,
                "multi_sentence_before_unchunked_ms": unchunkedStats.jsonObject(),
                "multi_sentence_after_first_chunk_ms": chunkedStats.jsonObject(),
            ]
        } else {
            kokoroPayload["reason"] = !hasHelper ? "perry-voice helper not bundled" : "Kokoro models not installed on this Mac"
        }

        // Part B: Real 24 kHz Int16 -> Float32 PCM conversion (legacy scalar vs Accelerate vDSP) and PCMChunker latency.
        let sampleCount = 48_000 // 2 seconds of 24 kHz mono speech
        var pcm = Data(count: sampleCount * 2)
        pcm.withUnsafeMutableBytes { raw in
            let samples = raw.bindMemory(to: Int16.self)
            for index in 0..<sampleCount {
                let value = Int16(16_000.0 * sin(2.0 * .pi * 440.0 * Double(index) / 24_000.0))
                samples[index] = value.littleEndian
            }
        }

        var scalarOut = [Float](repeating: 0, count: sampleCount)
        var simdOut = [Float](repeating: 0, count: sampleCount)
        let iterations = 100
        var scalarMs: [Double] = []
        var simdMs: [Double] = []
        for iteration in 0..<iterations {
            if iteration.isMultiple(of: 2) {
                let t0 = voiceBenchNowNs()
                scalarOut.withUnsafeMutableBufferPointer { dst in
                    Self.legacyScalarInt16ToFloat32(pcm, into: dst.baseAddress!, frames: sampleCount)
                }
                scalarMs.append(voiceBenchElapsedMs(since: t0))

                let t1 = voiceBenchNowNs()
                simdOut.withUnsafeMutableBufferPointer { dst in
                    NeuralSpeechPlayer.convertInt16PCMToFloat32(pcm, into: dst.baseAddress!, frames: sampleCount)
                }
                simdMs.append(voiceBenchElapsedMs(since: t1))
            } else {
                let t1 = voiceBenchNowNs()
                simdOut.withUnsafeMutableBufferPointer { dst in
                    NeuralSpeechPlayer.convertInt16PCMToFloat32(pcm, into: dst.baseAddress!, frames: sampleCount)
                }
                simdMs.append(voiceBenchElapsedMs(since: t1))

                let t0 = voiceBenchNowNs()
                scalarOut.withUnsafeMutableBufferPointer { dst in
                    Self.legacyScalarInt16ToFloat32(pcm, into: dst.baseAddress!, frames: sampleCount)
                }
                scalarMs.append(voiceBenchElapsedMs(since: t0))
            }
        }

        var maxAbsDiff: Float = 0
        for index in 0..<sampleCount {
            let diff = abs(scalarOut[index] - simdOut[index])
            if diff > maxAbsDiff { maxAbsDiff = diff }
        }
        XCTAssertEqual(maxAbsDiff, 0, "SIMD Int16->Float32 must be bit-exact with scalar conversion")

        // Verify PCMChunker first-chunk buffering reduction (50 ms -> 25 ms at 24 kHz mono 16-bit).
        let packetBytes = 480 // 10 ms at 24 kHz mono Int16
        let legacyFirstThreshold = 2_400
        let legacyAudioWaitMs = Double(Self.bytesUntilFirstEmit(pcm: pcm, packetBytes: packetBytes, firstMinimum: legacyFirstThreshold)) / 48.0
        let optimizedAudioWaitMs = Double(Self.bytesUntilFirstEmit(pcm: pcm, packetBytes: packetBytes, firstMinimum: PCMChunker.firstBytes)) / 48.0
        XCTAssertLessThan(optimizedAudioWaitMs, legacyAudioWaitMs)

        let scalarStats = VoiceBenchStats(scalarMs)
        let simdStats = VoiceBenchStats(simdMs)
        let speedup = simdStats.p50Ms > 0 ? scalarStats.p50Ms / simdStats.p50Ms : 0

        let payload: [String: Any] = [
            "kokoro": kokoroPayload,
            "pcm_int16_to_float32_samples": sampleCount,
            "pcm_convert_before_scalar_ms": scalarStats.jsonObject(),
            "pcm_convert_after_simd_ms": simdStats.jsonObject(),
            "pcm_convert_speedup_x": (speedup * 100).rounded() / 100,
            "pcm_chunker_first_buffer_before_ms": legacyAudioWaitMs,
            "pcm_chunker_first_buffer_after_ms": optimizedAudioWaitMs,
        ]
        VoiceBenchReport.emit(section: "local-neural-voice", payload: payload, outputPath: config.outputPath)
        print(String(
            format: "VOICE_BENCH[neural] kokoro_available=%@ | Int16->Float32 (48k samples) p50: %.4f->%.4f ms (%.2fx) | PCMChunker first-buffer wait: %.1f->%.1f ms",
            String(describing: kokoroPayload["available"] ?? false),
            scalarStats.p50Ms, simdStats.p50Ms, speedup, legacyAudioWaitMs, optimizedAudioWaitMs
        ))
    }

    func testLocalSTTPrerecordedSpeechBeforeAfter() async throws {
        guard #available(macOS 26, *) else {
            throw XCTSkip("SpeechAnalyzer requires macOS 26+")
        }
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PERRY_VOICE_BENCH"] == "1")
        let config = VoiceBenchConfig.load()
        let locale = Locale(identifier: "en-US")

        let prepareStart = voiceBenchNowNs()
        guard let target = await AnalyzerRecognitionSession.prepare(locale: locale) else {
            throw XCTSkip("SpeechTranscriber assets are not available on this Mac")
        }
        let prepareMs = voiceBenchElapsedMs(since: prepareStart)
        AnalyzerTarget.remember(target, for: locale)

        let audioURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-voice-bench-\(UUID().uuidString).aiff")
        defer { try? FileManager.default.removeItem(at: audioURL) }

        let sayStart = voiceBenchNowNs()
        try await Self.generateSyntheticSpeech(text: Self.singleSentence, outputURL: audioURL, timeoutSeconds: config.timeoutSeconds)
        let sayMs = voiceBenchElapsedMs(since: sayStart)
        let tapBuffers = try AnalyzerRecognitionTests.tapBuffers(from: audioURL)
        XCTAssertFalse(tapBuffers.isEmpty)

        var beforeFirstPartialMs: [Double] = []
        var beforeFinalAfterEndMs: [Double] = []
        var beforeTotalMs: [Double] = []
        var afterFirstPartialMs: [Double] = []
        var afterFinalAfterEndMs: [Double] = []
        var afterTotalMs: [Double] = []
        var lastTranscript = ""
        var lastWordCount = 0

        for run in 0..<config.runs {
            if run.isMultiple(of: 2) {
                let legacy = try await Self.runLegacyDeferredAnalyzer(
                    target: target, words: ["Sam"], buffers: tapBuffers, timeoutSeconds: config.timeoutSeconds
                )
                let optimized = try await Self.runProductionAnalyzer(
                    target: target, words: ["Sam"], buffers: tapBuffers, timeoutSeconds: config.timeoutSeconds
                )
                beforeFirstPartialMs.append(legacy.firstPartialMs)
                beforeFinalAfterEndMs.append(legacy.finalAfterEndAudioMs)
                beforeTotalMs.append(legacy.totalMs)
                afterFirstPartialMs.append(optimized.firstPartialMs)
                afterFinalAfterEndMs.append(optimized.finalAfterEndAudioMs)
                afterTotalMs.append(optimized.totalMs)
                lastTranscript = optimized.transcript
                lastWordCount = optimized.words.count
                Self.assertExpectedTranscript(optimized.transcript, words: optimized.words, partials: optimized.partials)
            } else {
                let optimized = try await Self.runProductionAnalyzer(
                    target: target, words: ["Sam"], buffers: tapBuffers, timeoutSeconds: config.timeoutSeconds
                )
                let legacy = try await Self.runLegacyDeferredAnalyzer(
                    target: target, words: ["Sam"], buffers: tapBuffers, timeoutSeconds: config.timeoutSeconds
                )
                afterFirstPartialMs.append(optimized.firstPartialMs)
                afterFinalAfterEndMs.append(optimized.finalAfterEndAudioMs)
                afterTotalMs.append(optimized.totalMs)
                beforeFirstPartialMs.append(legacy.firstPartialMs)
                beforeFinalAfterEndMs.append(legacy.finalAfterEndAudioMs)
                beforeTotalMs.append(legacy.totalMs)
                lastTranscript = optimized.transcript
                lastWordCount = optimized.words.count
                Self.assertExpectedTranscript(optimized.transcript, words: optimized.words, partials: optimized.partials)
            }
        }

        // Optionally measure legacy SFSpeechRecognizer only when already authorized (never prompt!).
        var sfSpeechInfo: [String: Any] = [
            "authorized": SFSpeechRecognizer.authorizationStatus() == .authorized,
        ]
        if SFSpeechRecognizer.authorizationStatus() == .authorized,
           let recognizer = SFSpeechRecognizer(locale: locale),
           recognizer.isAvailable, recognizer.supportsOnDeviceRecognition {
            if let sfResult = try? await Self.runSFSpeechOnDevice(
                recognizer: recognizer, words: ["Sam"], buffers: tapBuffers, timeoutSeconds: config.timeoutSeconds
            ) {
                sfSpeechInfo["first_partial_ms"] = (sfResult.firstPartialMs * 1000).rounded() / 1000
                sfSpeechInfo["final_after_end_audio_ms"] = (sfResult.finalAfterEndAudioMs * 1000).rounded() / 1000
                sfSpeechInfo["total_ms"] = (sfResult.totalMs * 1000).rounded() / 1000
                sfSpeechInfo["transcript"] = sfResult.transcript
            }
        }

        let beforePartialStats = VoiceBenchStats(beforeFirstPartialMs)
        let beforeFinalStats = VoiceBenchStats(beforeFinalAfterEndMs)
        let beforeTotalStats = VoiceBenchStats(beforeTotalMs)
        let afterPartialStats = VoiceBenchStats(afterFirstPartialMs)
        let afterFinalStats = VoiceBenchStats(afterFinalAfterEndMs)
        let afterTotalStats = VoiceBenchStats(afterTotalMs)

        let payload: [String: Any] = [
            "locale": target.locale.identifier,
            "prepare_ms": (prepareMs * 1000).rounded() / 1000,
            "fixture_say_ms": (sayMs * 1000).rounded() / 1000,
            "tap_buffer_count": tapBuffers.count,
            "transcript": lastTranscript,
            "word_count": lastWordCount,
            "stt_before_deferred_first_partial_ms": beforePartialStats.jsonObject(),
            "stt_before_deferred_final_after_end_audio_ms": beforeFinalStats.jsonObject(),
            "stt_before_deferred_total_ms": beforeTotalStats.jsonObject(),
            "stt_after_sync_first_partial_ms": afterPartialStats.jsonObject(),
            "stt_after_sync_final_after_end_audio_ms": afterFinalStats.jsonObject(),
            "stt_after_sync_total_ms": afterTotalStats.jsonObject(),
            "sf_speech_on_device": sfSpeechInfo,
        ]
        VoiceBenchReport.emit(section: "local-stt", payload: payload, outputPath: config.outputPath)
        print(String(
            format: "VOICE_BENCH[stt] prepare=%.1f ms | first-partial p50: %.2f->%.2f ms | final-after-endAudio p50: %.2f->%.2f ms | total p50: %.2f->%.2f ms (p95 %.2f->%.2f ms) | transcript=\"%@\"",
            prepareMs, beforePartialStats.p50Ms, afterPartialStats.p50Ms,
            beforeFinalStats.p50Ms, afterFinalStats.p50Ms,
            beforeTotalStats.p50Ms, afterTotalStats.p50Ms,
            beforeTotalStats.p95Ms, afterTotalStats.p95Ms,
            lastTranscript
        ))
    }

    // MARK: - Unit / Regression Checks for Voice Optimizations

    @MainActor
    func testPrewarmAdoptsTheReadySynthesizerWithoutStartingPlayback() async throws {
        guard let voice = VoiceController.speakingVoice(for: "en-US") ?? AVSpeechSynthesisVoice(language: "en-US") else {
            throw XCTSkip("No local en-US voice available")
        }
        let controller = VoiceController(
            overlayState: PerryCursorState(),
            workers: ScreenWorkerService(),
            notifier: SilentBenchNotifier(),
            supportDirectory: { nil },
            hooks: VoiceController.Hooks()
        )
        XCTAssertFalse(controller.isSpeaking)
        let original = controller.synthesizer
        let ok = await controller.prewarmSystemVoiceAndWait(voice, rate: 1.0, timeout: .seconds(5))
        XCTAssertTrue(ok)
        XCTAssertFalse(controller.synthesizer === original)
        XCTAssertTrue(controller.synthesizer.delegate === controller)
        XCTAssertNil(controller.warmingSynthesizer)
        XCTAssertFalse(controller.isSpeaking)
        XCTAssertFalse(controller.synthesizer.isSpeaking)
        XCTAssertEqual(controller.overlayState.voiceState, .idle)
    }

    @MainActor
    func testNeuralSpeechChunksSplitsMultiSentenceAndPreservesSingleSentence() {
        XCTAssertEqual(VoiceController.neuralSpeechChunks(from: ""), [])
        XCTAssertEqual(VoiceController.neuralSpeechChunks(from: "Done."), ["Done."])
        XCTAssertEqual(
            VoiceController.neuralSpeechChunks(from: "First sentence. Second sentence."),
            ["First sentence.", "Second sentence."]
        )
        let chunks = VoiceController.neuralSpeechChunks(from: Self.multiSentence)
        XCTAssertEqual(chunks.count, 3)
        XCTAssertEqual(chunks.first, "I checked your calendar for Thursday afternoon.")
    }

    func testSIMDInt16ToFloat32MatchesScalarExactlyIncludingUnalignedSlices() {
        let edgeSamples: [Int16] = [Int16.min, -16_384, -1, 0, 1, 16_384, Int16.max, -12_345, 23_456]
        var aligned = Data(count: edgeSamples.count * 2)
        aligned.withUnsafeMutableBytes { raw in
            for (index, sample) in edgeSamples.enumerated() {
                raw.storeBytes(of: sample.littleEndian, toByteOffset: index * 2, as: Int16.self)
            }
        }
        var prefixed = Data([0xFF])
        prefixed.append(aligned)
        let unaligned = prefixed.dropFirst(1)

        for candidate in [aligned, Data(unaligned), unaligned] {
            var scalar = [Float](repeating: 0, count: edgeSamples.count)
            var simd = [Float](repeating: 0, count: edgeSamples.count)
            scalar.withUnsafeMutableBufferPointer { Self.legacyScalarInt16ToFloat32(candidate, into: $0.baseAddress!, frames: edgeSamples.count) }
            simd.withUnsafeMutableBufferPointer { NeuralSpeechPlayer.convertInt16PCMToFloat32(candidate, into: $0.baseAddress!, frames: edgeSamples.count) }
            XCTAssertEqual(simd, scalar)
        }
    }

    func testKokoroLineBufferParsesSplitAndCombinedFrames() {
        var buffer = KokoroLineBuffer()
        let firstHeader = Data("{\"bytes\":4,\"rate\":24000}\n".utf8)
        let firstPayload = Data([1, 2, 3, 4])
        let secondHeader = Data("{\"bytes\":2,\"rate\":24000}\n".utf8)
        let secondPayload = Data([5, 6])
        let combined = firstHeader + firstPayload + secondHeader + secondPayload

        for chunkSize in [1, 3, 7, 19, combined.count] {
            buffer.clear()
            var offset = 0
            var decodedPayloads: [Data] = []
            var expectedRemaining = 0
            var currentPayload = Data()
            var readingHeader = true

            while offset < combined.count {
                let end = min(offset + chunkSize, combined.count)
                buffer.append(Data(combined[offset..<end]))
                offset = end

                while true {
                    if readingHeader {
                        guard let line = buffer.nextLine() else { break }
                        let json = (try? JSONSerialization.jsonObject(with: line) as? [String: Any]) ?? [:]
                        expectedRemaining = json["bytes"] as? Int ?? 0
                        currentPayload = Data()
                        readingHeader = false
                    } else {
                        guard let piece = buffer.takeBytes(upTo: expectedRemaining) else { break }
                        currentPayload.append(piece)
                        expectedRemaining -= piece.count
                        if expectedRemaining == 0 {
                            decodedPayloads.append(currentPayload)
                            readingHeader = true
                        }
                    }
                }
            }
            XCTAssertEqual(decodedPayloads, [firstPayload, secondPayload], "chunkSize=\(chunkSize)")
        }
    }

    // MARK: - Helpers

    private struct NeuralTrial {
        let firstNonSilentMs: Double
        let peak: Double
    }

    private static func measureNeuralFirstNonSilentPCM(
        voice: any NeuralVoice,
        text: String,
        timeoutSeconds: Double
    ) async throws -> NeuralTrial {
        let startNs = voiceBenchNowNs()
        let stream = voice.audio(for: text, previous: nil)
        return try await withThrowingTaskGroup(of: NeuralTrial.self) { group in
            group.addTask {
                for try await chunk in stream {
                    if let hit = VoiceBenchPCM.firstNonSilentInt16Sample(in: chunk) {
                        return NeuralTrial(firstNonSilentMs: voiceBenchElapsedMs(since: startNs), peak: hit.peakNormalized)
                    }
                }
                throw VoiceBenchError.noAudio("Neural stream finished without non-silent PCM")
            }
            group.addTask {
                try await Task.sleep(for: .seconds(timeoutSeconds))
                throw VoiceBenchError.timedOut("Neural voice synthesis (\(timeoutSeconds)s)")
            }
            let result = try await group.next()!
            group.cancelAll()
            return result
        }
    }

    private static func legacyScalarInt16ToFloat32(_ pcm: Data, into output: UnsafeMutablePointer<Float>, frames: Int) {
        pcm.withUnsafeBytes { raw in
            for index in 0..<frames {
                let sample = Int16(littleEndian: raw.loadUnaligned(fromByteOffset: index * 2, as: Int16.self))
                output[index] = Float(sample) / 32_768
            }
        }
    }

    private static func bytesUntilFirstEmit(pcm: Data, packetBytes: Int, firstMinimum: Int) -> Int {
        var chunker = PCMChunker()
        var fed = 0
        var offset = 0
        while offset < pcm.count {
            let end = min(offset + packetBytes, pcm.count)
            let piece = Data(pcm[offset..<end])
            fed += piece.count
            offset = end
            if chunker.append(piece, minimum: firstMinimum) != nil {
                return fed
            }
        }
        return fed
    }

    private struct STTTrial: Sendable {
        let firstPartialMs: Double
        let finalAfterEndAudioMs: Double
        let totalMs: Double
        let partials: Int
        let transcript: String
        let words: [SpokenWord]
    }

    private static func assertExpectedTranscript(_ text: String, words: [SpokenWord], partials: Int) {
        let lowered = text.lowercased()
        XCTAssertTrue(lowered.contains("meeting"), text)
        XCTAssertTrue(lowered.contains("thursday"), text)
        XCTAssertTrue(lowered.contains("sam"), text)
        XCTAssertGreaterThan(partials, 0)
        XCTAssertFalse(words.isEmpty)
        XCTAssertEqual(words.map(\.start), words.map(\.start).sorted())
    }

    @available(macOS 26, *)
    private static func runProductionAnalyzer(
        target: AnalyzerTarget,
        words: [String],
        buffers: [AVAudioPCMBuffer],
        timeoutSeconds: Double
    ) async throws -> STTTrial {
        let events = AsyncStream<DictationRecognitionEvent>.makeStream()
        let startNs = voiceBenchNowNs()
        let session = AnalyzerRecognitionSession(target: target, words: words) { events.continuation.yield($0) }
        for buffer in buffers {
            session.append(buffer, owned: false)
        }
        let endAudioNs = voiceBenchNowNs()
        session.endAudio()
        do {
            return try await collectSTTEvents(
                stream: events.stream,
                startNs: startNs,
                endAudioNs: endAudioNs,
                timeoutSeconds: timeoutSeconds
            )
        } catch {
            session.cancel()
            throw error
        }
    }

    @available(macOS 26, *)
    private static func runLegacyDeferredAnalyzer(
        target: AnalyzerTarget,
        words: [String],
        buffers: [AVAudioPCMBuffer],
        timeoutSeconds: Double
    ) async throws -> STTTrial {
        let events = AsyncStream<DictationRecognitionEvent>.makeStream()
        let startNs = voiceBenchNowNs()
        let transcriber = AnalyzerRecognitionSession.transcriber(for: target.locale)
        let (stream, input) = AsyncStream<AnalyzerInput>.makeStream()
        let analyzer = SpeechAnalyzer(modules: [transcriber], options: .init(priority: .userInitiated, modelRetention: .lingering))
        let deliver: @Sendable (DictationRecognitionEvent) async -> Void = { event in
            guard !Task.isCancelled else { return }
            await MainActor.run { _ = events.continuation.yield(event) }
        }
        let resultsTask = Task {
            var settled = AttributedString()
            do {
                for try await result in transcriber.results {
                    let heard: AttributedString
                    if result.isFinal {
                        settled += result.text
                        heard = settled
                    } else {
                        heard = settled + result.text
                    }
                    await deliver(.transcript(
                        AnalyzerRecognitionSession.plain(heard),
                        isFinal: false,
                        words: AnalyzerRecognitionSession.words(in: heard)
                    ))
                }
                await deliver(.transcript(
                    AnalyzerRecognitionSession.plain(settled),
                    isFinal: true,
                    words: AnalyzerRecognitionSession.words(in: settled)
                ))
            } catch {
                await deliver(.failure(error))
            }
        }
        let startTask = Task {
            if !words.isEmpty {
                let context = AnalysisContext()
                context.contextualStrings[.general] = words
                try? await analyzer.setContext(context)
            }
            do {
                try await analyzer.start(inputSequence: stream)
            } catch {
                await deliver(.failure(error))
            }
        }

        var converter: AVAudioConverter?
        for buffer in buffers {
            if buffer.format == target.format {
                if let copied = MicCapture.copy(buffer) {
                    input.yield(AnalyzerInput(buffer: copied))
                }
            } else {
                if converter?.inputFormat != buffer.format {
                    converter = AVAudioConverter(from: buffer.format, to: target.format)
                }
                let capacity = AVAudioFrameCount(Double(buffer.frameLength) * target.format.sampleRate / buffer.format.sampleRate) + 1
                if let converter, let output = AVAudioPCMBuffer(pcmFormat: target.format, frameCapacity: capacity) {
                    var supplied = false
                    var error: NSError?
                    converter.convert(to: output, error: &error) { _, status in
                        if supplied { status.pointee = .noDataNow; return nil }
                        supplied = true
                        status.pointee = .haveData
                        return buffer
                    }
                    if error == nil, output.frameLength > 0 {
                        input.yield(AnalyzerInput(buffer: output))
                    }
                }
            }
        }
        let endAudioNs = voiceBenchNowNs()
        input.finish()
        Task {
            await startTask.value
            try? await analyzer.finalizeAndFinishThroughEndOfInput()
        }
        defer { resultsTask.cancel() }
        do {
            return try await collectSTTEvents(
                stream: events.stream,
                startNs: startNs,
                endAudioNs: endAudioNs,
                timeoutSeconds: timeoutSeconds
            )
        } catch {
            input.finish()
            resultsTask.cancel()
            await analyzer.cancelAndFinishNow()
            throw error
        }
    }

    private static func runSFSpeechOnDevice(
        recognizer: SFSpeechRecognizer,
        words: [String],
        buffers: [AVAudioPCMBuffer],
        timeoutSeconds: Double
    ) async throws -> STTTrial {
        let events = AsyncStream<DictationRecognitionEvent>.makeStream()
        let request = try DictationController.makeOnDeviceRequest(supported: recognizer.supportsOnDeviceRecognition, customWords: words)
        let startNs = voiceBenchNowNs()
        let session = SystemRecognitionSession(recognizer: recognizer, request: request) { events.continuation.yield($0) }
        for buffer in buffers {
            session.append(buffer, owned: false)
        }
        let endAudioNs = voiceBenchNowNs()
        session.endAudio()
        do {
            return try await collectSTTEvents(
                stream: events.stream,
                startNs: startNs,
                endAudioNs: endAudioNs,
                timeoutSeconds: timeoutSeconds
            )
        } catch {
            session.cancel()
            throw error
        }
    }

    private static func collectSTTEvents(
        stream: AsyncStream<DictationRecognitionEvent>,
        startNs: UInt64,
        endAudioNs: UInt64,
        timeoutSeconds: Double
    ) async throws -> STTTrial {
        try await withThrowingTaskGroup(of: STTTrial.self) { group in
            group.addTask {
                var firstPartialMs: Double?
                var partials = 0
                for await event in stream {
                    switch event {
                    case .streamed: break
                    case .transcript(let text, isFinal: false, _):
                        if !text.isEmpty {
                            partials += 1
                            if firstPartialMs == nil { firstPartialMs = voiceBenchElapsedMs(since: startNs) }
                        }
                    case .transcript(let text, isFinal: true, let words):
                        let now = voiceBenchNowNs()
                        return STTTrial(
                            firstPartialMs: firstPartialMs ?? Double(now &- startNs) / 1_000_000.0,
                            finalAfterEndAudioMs: Double(now &- endAudioNs) / 1_000_000.0,
                            totalMs: Double(now &- startNs) / 1_000_000.0,
                            partials: partials,
                            transcript: text,
                            words: words
                        )
                    case .failure(let error):
                        throw error
                    }
                }
                throw VoiceBenchError.noAudio("STT stream closed before final transcript")
            }
            group.addTask {
                try await Task.sleep(for: .seconds(timeoutSeconds))
                throw VoiceBenchError.timedOut("STT recognition (\(timeoutSeconds)s)")
            }
            let result = try await group.next()!
            group.cancelAll()
            return result
        }
    }

    private static func generateSyntheticSpeech(text: String, outputURL: URL, timeoutSeconds: Double) async throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/say")
        process.arguments = ["-o", outputURL.path, text]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            let settled = OSAllocatedUnfairLock(initialState: false)
            let finish: @Sendable (Result<Void, Error>) -> Void = { result in
                let shouldResume = settled.withLock { done -> Bool in
                    guard !done else { return false }
                    done = true
                    return true
                }
                if shouldResume { continuation.resume(with: result) }
            }
            let timer = Task {
                try? await Task.sleep(for: .seconds(timeoutSeconds))
                if process.isRunning { process.terminate() }
                finish(.failure(VoiceBenchError.timedOut("/usr/bin/say (\(timeoutSeconds)s)")))
            }
            process.terminationHandler = { proc in
                timer.cancel()
                if proc.terminationStatus == 0 {
                    finish(.success(()))
                } else {
                    finish(.failure(VoiceBenchError.processFailed("/usr/bin/say exited \(proc.terminationStatus)")))
                }
            }
            do {
                try process.run()
            } catch {
                timer.cancel()
                finish(.failure(error))
            }
        }
    }


}

private final class SilentBenchNotifier: AppNotificationClient, @unchecked Sendable {
    func configure(
        onApprove: @escaping @MainActor @Sendable (TaskID, String, UUID) -> Void,
        onDeny: @escaping @MainActor @Sendable (TaskID, UUID) -> Void,
        onOpen: @escaping @MainActor @Sendable () -> Void
    ) {}

    func requestAuthorization() async -> Bool { true }

    func deliver(_ notification: TaskNotification) async {}
}

private extension VoiceController {
    func prewarmSystemVoiceAndWait(
        _ voice: AVSpeechSynthesisVoice,
        rate: Double = 1,
        timeout: Duration = .seconds(5)
    ) async -> Bool {
        let completed = OSAllocatedUnfairLock(initialState: false)
        return await withCheckedContinuation { continuation in
            let finish: @Sendable (Bool) -> Void = { ok in
                let shouldResume = completed.withLock { done -> Bool in
                    guard !done else { return false }
                    done = true
                    return true
                }
                if shouldResume { continuation.resume(returning: ok) }
            }
            let timer = Task {
                do { try await Task.sleep(for: timeout) } catch { return }
                finish(false)
            }
            prewarmSystemVoice(voice, rate: rate) {
                timer.cancel()
                finish(true)
            }
        }
    }
}
