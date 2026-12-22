import AVFoundation
import CoreML
import FluidAudio
import os

/// One decoder processes one utterance at a time. Apple keeps running if the decoder is busy.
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

    private let audio: AsyncStream<AVAudioPCMBuffer>.Continuation
    private let worker: Task<String?, Never>

    func final() async -> String? { await worker.value }

    init?(onPartial: @escaping @Sendable (String) -> Void = { _ in }) {
        guard let model = Self.model, Self.busy.withLock({ busy in
            guard !busy else { return false }
            busy = true
            return true
        }) else { return nil }
        let (buffers, continuation) = AsyncStream<AVAudioPCMBuffer>.makeStream(bufferingPolicy: .bufferingOldest(64))
        audio = continuation
        worker = Task.detached(priority: .userInitiated) { () -> String? in
            defer {
                continuation.finish()
                Self.busy.withLock { $0 = false }
            }
            guard let decoder = await model.value, !Task.isCancelled else { return nil }
            await decoder.reset()
            await decoder.setPartialCallback(onPartial)
            // The first window needs left context. The final window needs one shift
            // of lookahead. Neither contributes to microphone quiet detection.
            let shift = Double(StreamingChunkSize.ms320.shiftSamples) / 16_000
            await decoder.injectSilence(shift)
            do {
                var seconds = 0.0
                for await buffer in buffers {
                    try Task.checkCancellation()
                    seconds += Double(buffer.frameLength) / buffer.format.sampleRate
                    guard seconds <= DictationController.maximumOverlapSeconds else { return nil }
                    try await decoder.appendAudio(buffer)
                    try await decoder.processBufferedAudio()
                }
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
        if case .dropped = audio.yield(buffer) { cancel() }
    }

    func finish() { audio.finish() }

    func cancel() {
        worker.cancel()
        audio.finish()
    }

    deinit { cancel() }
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
