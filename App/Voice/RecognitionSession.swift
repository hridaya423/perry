import AVFoundation
import PerryBrain
import Speech
import os

enum DictationRecognitionEvent: Sendable {
    case transcript(String, isFinal: Bool, words: [SpokenWord])
    /// The local decoder's words so far, three times a second. Rougher than a transcript, and never the final word.
    case streamed(String)
    case failure(Error)

    init?(result: SFSpeechRecognitionResult?, error: Error?) {
        if let error {
            self = .failure(error)
        } else if let result {
            self = .transcript(
                result.bestTranscription.formattedString,
                isFinal: result.isFinal,
                words: result.bestTranscription.segments.map {
                    SpokenWord(text: $0.substring, start: $0.timestamp, duration: $0.duration)
                }
            )
        } else {
            return nil
        }
    }
}

struct DictationRecognitionGate: Equatable, Sendable {
    private(set) var generation = 0
    private var deliveredGeneration: Int?
    private(set) var inputOpen = false

    mutating func advance() -> Int {
        generation += 1
        deliveredGeneration = nil
        inputOpen = true
        return generation
    }

    mutating func invalidate() {
        generation += 1
        deliveredGeneration = nil
        inputOpen = false
    }

    mutating func finishInput() {
        inputOpen = false
    }

    func accepts(_ callbackGeneration: Int) -> Bool {
        generation == callbackGeneration && deliveredGeneration != callbackGeneration
    }

    mutating func claim(_ callbackGeneration: Int) -> Bool {
        guard accepts(callbackGeneration) else { return false }
        deliveredGeneration = callbackGeneration
        return true
    }
}

struct VoiceInvocationGate {
    private enum State {
        case idle
        case recording(UUID)
        case finalizing(UUID)
    }

    private var state = State.idle

    var id: UUID? {
        switch state {
        case .idle: nil
        case .recording(let id), .finalizing(let id): id
        }
    }

    var inputOpen: Bool {
        if case .recording = state { return true }
        return false
    }

    mutating func begin() {
        state = .recording(UUID())
    }

    mutating func finishInput() {
        if case .recording(let id) = state { state = .finalizing(id) }
    }

    mutating func cancel() {
        state = .idle
    }

    mutating func claim(_ id: UUID) -> Bool {
        guard self.id == id else { return false }
        state = .idle
        return true
    }
}

protocol RecognitionSession: AnyObject {
    /// `owned` means the caller hands the buffer over and never touches it again. A tap buffer is not owned.
    func append(_ buffer: AVAudioPCMBuffer, owned: Bool)
    func endAudio()
    func cancel()
}

final class SystemRecognitionSession: RecognitionSession {
    private let request: SFSpeechAudioBufferRecognitionRequest
    private var task: SFSpeechRecognitionTask?

    init(recognizer: SFSpeechRecognizer?, request: SFSpeechAudioBufferRecognitionRequest, onEvent: @escaping (DictationRecognitionEvent) -> Void) {
        self.request = request
        task = recognizer?.recognitionTask(with: request) { result, error in
            guard let event = DictationRecognitionEvent(result: result, error: error) else { return }
            // Serialize with cancellation and the generation check, as SpeechAnalyzer does.
            DispatchQueue.main.async { onEvent(event) }
        }
    }

    func append(_ buffer: AVAudioPCMBuffer, owned: Bool) {
        request.append(buffer)
    }

    func endAudio() {
        request.endAudio()
    }

    func cancel() {
        request.endAudio()
        task?.cancel()
        task = nil
    }
}

struct AnalyzerTarget {
    let locale: Locale
    let format: AVAudioFormat

    private static let lock = NSLock()
    private static var prepared: [String: AnalyzerTarget] = [:]

    static func cached(for locale: Locale) -> AnalyzerTarget? {
        lock.withLock { prepared[locale.identifier] }
    }

    static func remember(_ target: AnalyzerTarget, for locale: Locale) {
        lock.withLock { prepared[locale.identifier] = target }
    }
}

@available(macOS 26, *)
final class AnalyzerRecognitionSession: RecognitionSession, @unchecked Sendable {
    let streaming: StreamingSpeech?
    private let analyzer: SpeechAnalyzer
    private let input: AsyncStream<AnalyzerInput>.Continuation
    private let format: AVAudioFormat
    private var converter: AVAudioConverter?
    private var results: Task<Void, Never>?
    private let deliver: (DictationRecognitionEvent) async -> Void
    private var reportedDroppedAudio = false
    private let ended = OSAllocatedUnfairLock(initialState: false)

    init(target: AnalyzerTarget, words: [String], inputFormat: AVAudioFormat? = nil, fastResults: Bool = false, onEvent: @escaping (DictationRecognitionEvent) -> Void) {
        let transcriber = Self.transcriber(for: target.locale, fastResults: fastResults)
        let (stream, input) = AsyncStream<AnalyzerInput>.makeStream()
        let context = AnalysisContext()
        if !words.isEmpty {
            context.contextualStrings[.general] = words
        }
        let analyzer = SpeechAnalyzer(
            inputSequence: stream,
            modules: [transcriber],
            options: .init(priority: .userInitiated, modelRetention: .lingering),
            analysisContext: context
        )
        self.analyzer = analyzer
        self.input = input
        format = target.format
        if let inputFormat, inputFormat != target.format {
            converter = AVAudioConverter(from: inputFormat, to: target.format)
        }
        let deliver: (DictationRecognitionEvent) async -> Void = { event in
            guard !Task.isCancelled else { return }
            await MainActor.run { onEvent(event) }
        }
        self.deliver = deliver
        streaming = fastResults && words.isEmpty && target.locale.language.languageCode?.identifier == "en"
            ? StreamingSpeech { text in Task { await deliver(.streamed(text)) } } : nil
        results = Task(priority: .userInitiated) {
            var settled = ""
            var settledWords: [SpokenWord] = []
            do {
                for try await result in transcriber.results {
                    let heard: String
                    let words: [SpokenWord]
                    if result.isFinal {
                        PerfMark.mark("talk.stt.segment")
                        settled += String(result.text.characters)
                        settledWords += Self.words(in: result.text)
                        heard = settled
                        words = settledWords
                    } else {
                        heard = settled + String(result.text.characters)
                        words = settledWords + Self.words(in: result.text)
                    }
                    await deliver(.transcript(heard.trimmingCharacters(in: .whitespacesAndNewlines), isFinal: false, words: words))
                }
                PerfMark.mark("talk.stt.analyzer_done")
                await deliver(.transcript(settled.trimmingCharacters(in: .whitespacesAndNewlines), isFinal: true, words: settledWords))
            } catch {
                await deliver(.failure(error))
            }
        }
    }

    static func transcriber(for locale: Locale, fastResults: Bool = false) -> SpeechTranscriber {
        SpeechTranscriber(locale: locale, transcriptionOptions: [], reportingOptions: fastResults ? [.volatileResults, .fastResults] : [.volatileResults], attributeOptions: [.audioTimeRange])
    }

    @MainActor private static var preparing: [String: Task<AnalyzerTarget?, Never>] = [:]

    @MainActor static func readyTarget(for locale: Locale) async -> AnalyzerTarget? {
        if let cached = AnalyzerTarget.cached(for: locale) { return cached }
        let key = locale.identifier
        if let pending = preparing[key] { return await pending.value }
        let task = Task { await prepare(locale: locale) }
        preparing[key] = task
        let target = await task.value
        preparing[key] = nil
        if let target { AnalyzerTarget.remember(target, for: locale) }
        return target
    }

    static func prepare(locale: Locale) async -> AnalyzerTarget? {
        guard SpeechTranscriber.isAvailable,
              let supported = await SpeechTranscriber.supportedLocale(equivalentTo: locale) else { return nil }
        let modules = [transcriber(for: supported)]
        do {
            try await AssetInventory.assetInstallationRequest(supporting: modules)?.downloadAndInstall()
        } catch {
            return nil
        }
        guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: modules) else { return nil }
        let analyzer = SpeechAnalyzer(modules: modules, options: .init(priority: .userInitiated, modelRetention: .lingering))
        try? await analyzer.prepareToAnalyze(in: format)
        return AnalyzerTarget(locale: supported, format: format)
    }

    static func words(in text: AttributedString) -> [SpokenWord] {
        text.runs.compactMap { run in
            guard let range = run.audioTimeRange else { return nil }
            let word = String(text[run.range].characters).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !word.isEmpty else { return nil }
            return SpokenWord(text: word, start: range.start.seconds, duration: range.duration.seconds)
        }
    }

    func append(_ buffer: AVAudioPCMBuffer, owned: Bool) {
        guard buffer.frameLength > 0 else { return }
        guard let converted = convert(buffer, owned: owned) else {
            reportDroppedAudio()
            return
        }
        streaming?.append(converted)
        input.yield(AnalyzerInput(buffer: converted))
    }

    /// The analyzer reads buffers after `append` returns, so a buffer the caller may reuse must be copied first.
    static func ownedBuffer(_ buffer: AVAudioPCMBuffer, owned: Bool) -> AVAudioPCMBuffer? {
        owned ? buffer : MicCapture.copy(buffer)
    }

    private func reportDroppedAudio() {
        guard !reportedDroppedAudio else { return }
        reportedDroppedAudio = true
        let deliver = deliver
        Task { await deliver(.failure(DictationController.DictationError.unavailable)) }
    }

    func endAudio() {
        guard ended.withLock({ end in
            defer { end = true }
            return !end
        }) else { return }
        streaming?.finish()
        input.finish()
        let analyzer = analyzer
        let deliver = deliver
        Task(priority: .userInitiated) {
            do { try await analyzer.finalizeAndFinishThroughEndOfInput() }
            catch { await deliver(.failure(error)) }
        }
    }

    func cancel() {
        streaming?.cancel()
        input.finish()
        results?.cancel()
        results = nil
        let analyzer = analyzer
        Task { await analyzer.cancelAndFinishNow() }
    }

    private func convert(_ buffer: AVAudioPCMBuffer, owned: Bool) -> AVAudioPCMBuffer? {
        if buffer.format == format { return Self.ownedBuffer(buffer, owned: owned) }
        if converter?.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: format)
        }
        let capacity = AVAudioFrameCount(Double(buffer.frameLength) * format.sampleRate / buffer.format.sampleRate) + 1
        guard let converter, let output = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: capacity) else { return nil }
        var supplied = false
        var error: NSError?
        converter.convert(to: output, error: &error) { _, status in
            if supplied {
                status.pointee = .noDataNow
                return nil
            }
            supplied = true
            status.pointee = .haveData
            return buffer
        }
        return error == nil && output.frameLength > 0 ? output : nil
    }
}
