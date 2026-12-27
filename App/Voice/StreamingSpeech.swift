import AVFoundation
import CoreML
import FluidAudio
import os

/// One decoder processes one utterance at a time, and the next one waits its turn. Apple keeps running meanwhile.
final class StreamingSpeech: Sendable {
    private static let busy = OSAllocatedUnfairLock(initialState: false)
    private static let loading = OSAllocatedUnfairLock<Task<StreamingEouAsrManager?, Never>?>(initialState: nil)

    static let directory: URL = {
        if let path = ProcessInfo.processInfo.environment["PERRY_STREAMING_SPEECH_DIR"], !path.isEmpty {
            return URL(fileURLWithPath: path)
        }
        return URL.applicationSupportDirectory.appending(path: "Perry/Speech/320ms")
    }()

    static var isInstalled: Bool { isModel(directory) }

    static func isModel(_ directory: URL) -> Bool {
        ModelNames.ParakeetEOU.requiredModels.allSatisfy { FileManager.default.fileExists(atPath: directory.appending(path: $0).path) }
    }

    private static var model: Task<StreamingEouAsrManager?, Never>? {
        loading.withLock { task in
            if task == nil, isInstalled { task = load() }
            return task
        }
    }

    private static func load() -> Task<StreamingEouAsrManager?, Never> {
        Task.detached(priority: .userInitiated) {
            do {
                let decoder = try await decoder(from: directory)
                PerfMark.mark("speech.model.ready")
                return decoder
            } catch {
                PerfMark.mark("speech.model.unavailable")
                return nil
            }
        }
    }

    static func decoder(from directory: URL) async throws -> StreamingEouAsrManager {
        let config = MLModelConfiguration()
        config.computeUnits = .cpuAndNeuralEngine
        let decoder = StreamingEouAsrManager(configuration: config, chunkSize: .ms320)
        try await decoder.loadModels(from: directory)
        return decoder
    }

    /// Downloads beside the final folder, so an interrupted download resumes and never looks installed.
    static func install(to directory: URL = StreamingSpeech.directory, progress: @escaping @Sendable (Double) -> Void) async throws {
        let staging = directory.deletingLastPathComponent().appending(path: ".download")
        try await ModelHub.download(.parakeetEou320, to: staging) { progress(min($0.fractionCompleted * 2, 1)) }
        let downloaded = staging.appending(path: Repo.parakeetEou320.folderName)
        guard isModel(downloaded) else { throw CocoaError(.fileReadCorruptFile) }
        try? FileManager.default.removeItem(at: directory)
        try FileManager.default.moveItem(at: downloaded, to: directory)
        try? FileManager.default.removeItem(at: staging)
    }

    static func confirmedText(_ text: String, matching partial: String?) -> String? {
        guard let partial, !text.isEmpty, text.utf8.count <= VerifiedPlanCompiler.maxGoalBytes,
              !text.lowercased().hasPrefix("set ") else { return nil }
        let words = partial.hasSuffix(".") ? partial.dropLast() : partial[...]
        return text.lowercased() == words.lowercased() ? String(words) : nil
    }

    static func prepare() { _ = model }

    private enum Heard: @unchecked Sendable {
        case sound(AVAudioPCMBuffer)
        case pause
    }

    private static let maximumSeconds = 60.0
    private static let turnLimit: Duration = .seconds(2)

    private static func takeTurn() async -> Bool {
        let deadline = ContinuousClock.now + turnLimit
        while !busy.withLock({ busy in defer { busy = true }; return !busy }) {
            guard ContinuousClock.now < deadline, (try? await Task.sleep(for: .milliseconds(5), tolerance: .zero)) != nil else { return false }
        }
        return true
    }

    private let audio: AsyncStream<Heard>.Continuation
    private let onset = OSAllocatedUnfairLock(uncheckedState: SpeechOnset())
    private let worker: Task<String?, Never>

    func final() async -> String? { await worker.value }

    init?(onPartial: @escaping @Sendable (String) -> Void = { _ in }) {
        guard let model = Self.model else { return nil }
        let (heard, continuation) = AsyncStream<Heard>.makeStream(bufferingPolicy: .bufferingOldest(256))
        audio = continuation
        worker = Task.detached(priority: .userInitiated) { () -> String? in
            defer { continuation.finish() }
            var parts = heard.makeAsyncIterator()
            guard var part = await parts.next(), await Self.takeTurn() else { return nil }
            defer { Self.busy.withLock { $0 = false } }
            guard let decoder = await model.value, !Task.isCancelled else { return nil }
            await decoder.reset()
            await decoder.setPartialCallback(onPartial)
            // The first window needs left context. The final window needs one shift
            // of lookahead. Neither contributes to microphone quiet detection.
            let shift = Double(StreamingChunkSize.ms320.shiftSamples) / 16_000
            await decoder.injectSilence(shift)
            do {
                var seconds = 0.0
                while true {
                    try Task.checkCancellation()
                    switch part {
                    case .sound(let buffer):
                        seconds += Double(buffer.frameLength) / buffer.format.sampleRate
                        guard seconds <= Self.maximumSeconds else { return nil }
                        try await decoder.appendAudio(buffer)
                    case .pause:
                        // Two shifts of silence, so the last word doesn't wait for that much more sound to be recorded.
                        await decoder.injectSilence(shift * 2)
                    }
                    try await decoder.processBufferedAudio()
                    guard let next = await parts.next() else { break }
                    part = next
                }
                guard seconds <= DictationController.maximumOverlapSeconds else { return nil }
                try Task.checkCancellation()
                PerfMark.mark("speech.stream.drained")
                await decoder.injectSilence(shift)
                try await decoder.processBufferedAudio()
                PerfMark.mark("speech.stream.shift")
                let text = try await decoder.finish()
                try Task.checkCancellation()
                PerfMark.mark("speech.stream.final")
                return text
            } catch {
                if !Task.isCancelled { PerfMark.mark("speech.stream.failed") }
                return nil
            }
        }
    }

    func append(_ buffer: AVAudioPCMBuffer) {
        for buffer in onset.withLockUnchecked({ $0.take(buffer) }) {
            if case .dropped = audio.yield(.sound(buffer)) { return cancel() }
        }
    }

    func pause() { if onset.withLockUnchecked(\.hasCome) { audio.yield(.pause) } }

    func finish() { audio.finish() }

    func cancel() {
        worker.cancel()
        audio.finish()
    }

    deinit { cancel() }
}

/// Holds back the quiet before the first word. A microphone that is always on hears mostly that, and the decoder has a limit.
struct SpeechOnset {
    private static let lead = 0.6, quietest = 0.001
    private var held: [AVAudioPCMBuffer] = []
    private var room: Double?
    private(set) var hasCome = false

    mutating func take(_ buffer: AVAudioPCMBuffer) -> [AVAudioPCMBuffer] {
        guard !hasCome else { return [buffer] }
        held.append(buffer)
        let rms = MicCapture.rms(buffer)
        if rms.isFinite, rms <= max(room ?? rms, Self.quietest) * 3 {
            // One that has just started sends zeros, which say nothing about the room.
            if rms > 0 { room = min(room ?? rms, rms) }
            var length = held.reduce(0) { $0 + Double($1.frameLength) / $1.format.sampleRate }
            while let first = held.first, length - Double(first.frameLength) / first.format.sampleRate >= Self.lead {
                length -= Double(first.frameLength) / first.format.sampleRate
                held.removeFirst()
            }
            return []
        }
        hasCome = true
        defer { held = [] }
        return held
    }
}

/// Notices when the user stops for a moment, measured against how loud they were. A room is never silent.
struct SpeechPause {
    static let length: TimeInterval = 0.1
    private static let voice = 0.01

    private var loudest = 0.0
    private var quietSince: TimeInterval?
    private(set) var isOn = false

    /// True once, when a pause begins.
    mutating func record(time: TimeInterval, rms: Double) -> Bool {
        guard rms.isFinite else { return false }
        loudest = max(loudest, rms)
        guard loudest >= Self.voice, rms < max(loudest * 0.08, SpeechLevel.silence) else {
            quietSince = nil
            isOn = false
            return false
        }
        let began = quietSince ?? time
        quietSince = began
        guard !isOn, time - began >= Self.length else { return false }
        isOn = true
        return true
    }
}

@MainActor
final class StreamingSpeechInstaller: ObservableObject {
    static let shared = StreamingSpeechInstaller()

    @Published private(set) var progress: Double?
    @Published private(set) var failure: String?

    /// The model knows English only.
    static func isOffered(language: String = Locale.current.language.languageCode?.identifier ?? "") -> Bool {
        language.hasPrefix("en") && !StreamingSpeech.isInstalled
    }

    func start() {
        guard progress == nil, !StreamingSpeech.isInstalled else { return }
        progress = 0
        failure = nil
        Task {
            do {
                try await StreamingSpeech.install { fraction in
                    Task { @MainActor [weak self] in
                        guard let self, let shown = self.progress, fraction - shown >= 0.01 else { return }
                        self.progress = fraction
                    }
                }
                StreamingSpeech.prepare()
            } catch {
                failure = "The download stopped. Choose Download to resume."
            }
            progress = nil
        }
    }
}
