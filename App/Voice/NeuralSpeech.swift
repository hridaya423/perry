import Accelerate
import AVFoundation
import Foundation
import os
import PerryBrain
import PerryCore

protocol KeyDeleting {
    func deleteChecked(account: String) throws
}

extension KeychainStore: KeyDeleting {}

protocol NeuralVoice: Sendable {
    var spellsNumbers: Bool { get }
    func audio(for text: String, previous: String?) -> AsyncThrowingStream<Data, Error>
    func prewarm()
}

extension NeuralVoice {
    func prewarm() {}
}

struct NeuralSpeechError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

struct PCMChunker {
    static let firstBytes = 960
    static let steadyBytes = 4_800

    private var carry = Data()

    mutating func append(_ data: Data, minimum: Int) -> Data? {
        carry.append(data)
        let usable = carry.count - carry.count % 2
        guard usable >= minimum, usable > 0 else { return nil }
        defer { carry.removeFirst(usable) }
        return Data(carry.prefix(usable))
    }

    mutating func finish() -> Data? {
        let usable = carry.count - carry.count % 2
        defer { carry.removeAll() }
        return usable > 0 ? Data(carry.prefix(usable)) : nil
    }
}

struct PCMBufferTuner {
    private var firstBytes = PCMChunker.firstBytes

    func minimum(scheduledFrames: Int) -> Int {
        guard scheduledFrames > 0 else { return firstBytes }
        // Completion trails rendering. Never wait for a full packet while the queue is shallow.
        return min(PCMChunker.steadyBytes, max(384, scheduledFrames / 3))
    }

    mutating func recordUnderrun() {
        firstBytes = min(firstBytes * 2, 4_800)
    }

    mutating func recordSmoothPlayback() {
        firstBytes = max(PCMChunker.firstBytes, firstBytes / 2)
    }

    mutating func reset() { self = PCMBufferTuner() }
}

@MainActor
final class SpeechCompletionSignal {
    static let shared = SpeechCompletionSignal()

    private var waiters: [UUID: CheckedContinuation<Void, Never>] = [:]

    func fire() {
        let pending = waiters
        waiters.removeAll()
        for waiter in pending.values { waiter.resume() }
    }

    func wait(limit: Duration, until isDone: @MainActor () -> Bool) async {
        let clock = ContinuousClock()
        let deadline = clock.now + limit
        while !isDone(), !Task.isCancelled, clock.now < deadline {
            let id = UUID()
            let failsafe = Task { @MainActor [weak self] in
                try? await Task.sleep(until: deadline, clock: clock)
                self?.resume(id)
            }
            await withTaskCancellationHandler {
                await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                    if Task.isCancelled { continuation.resume() } else { waiters[id] = continuation }
                }
            } onCancel: {
                Task { @MainActor [weak self] in self?.resume(id) }
            }
            failsafe.cancel()
        }
    }

    private func resume(_ id: UUID) {
        waiters.removeValue(forKey: id)?.resume()
    }
}

/// Asking for device completion on every packet makes AVAudioPlayerNode.stop block
/// on every pending packet. Only the end of the queue needs a device acknowledgement.
@MainActor
final class SpeechPlayout {
    private var last: UUID?
    var isDraining: Bool { last != nil }

    func cancel() { last = nil }

    func drain(_ player: AVAudioPlayerNode, format: AVAudioFormat, finished: @escaping @MainActor @Sendable () -> Void) {
        guard let end = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1) else { return finished() }
        end.frameLength = 1
        if let sample = end.floatChannelData?[0] { sample[0] = 0 }
        else if let sample = end.int16ChannelData?[0] { sample[0] = 0 }
        else { return finished() }
        let id = UUID()
        last = id
        // Offline rendering has no output device to acknowledge playback.
        let completion: AVAudioPlayerNodeCompletionCallbackType = player.engine?.isInManualRenderingMode == true ? .dataRendered : .dataPlayedBack
        player.scheduleBuffer(end, completionCallbackType: completion) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, last == id else { return }
                last = nil
                finished()
            }
        }
    }
}

@MainActor
final class NeuralSpeechPlayer {
    nonisolated static let maxScheduledAheadFrames = 24_000 * 5
    /// Short enough that a piece played again after the sound moves to another device isn't noticed as a repeat.
    private static let pieceBytes = 9_600
    /// How long after the last sentence a cloud voice that failed is left alone.
    private static let failedRest: Duration = .seconds(30)

    static let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 24_000, channels: 1, interleaved: false)!

    var onIdle: () -> Void = {}
    var onScheduled: () -> Void = {}
    var onError: (String) -> Void = { _ in }
    var onFailure: (String, Error) -> Void = { _, _ in }

    let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let playout = SpeechPlayout()
    private var renderProbe: SpeechRenderProbe?
    private var generation = 0
    private var chain: Task<Void, Never>?
    private var queuedSentences = 0
    private var unplayed: [AVAudioPCMBuffer] = []
    private var playback = 0
    private var changes: Task<Void, Never>?
    private var roomWaiter: CheckedContinuation<Void, Never>?
    private var tuner = PCMBufferTuner()
    private var previousText: String?
    private var shutdown: DispatchWorkItem?
    private var failed: (error: Error, until: ContinuousClock.Instant)?

    private var active: (voice: any NeuralVoice, routeKey: String?)?

    init() {
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: Self.format)
        renderProbe = SpeechRenderProbe(player)
        let notices = NotificationCenter.default.notifications(named: .AVAudioEngineConfigurationChange, object: engine)
        changes = Task { [weak self] in
            for await _ in notices.map({ _ in () }) { self?.resumeAfterRouteChange() }
        }
    }

    deinit { changes?.cancel() }

    private var pendingBuffers: Int { unplayed.count }
    private var scheduledFrames: Int { unplayed.reduce(0) { $0 + Int($1.frameLength) } }

    var isSpeaking: Bool { queuedSentences > 0 || pendingBuffers > 0 || playout.isDraining }

    func prewarm(voice: (any NeuralVoice)? = nil, routeKey: String? = nil) {
        guard !isSpeaking else { return }
        if let voice, let routeKey { active = (voice, routeKey) }
        if !engine.isRunning {
            PerfMark.mark("tts.engine_start.begin")
            engine.prepare()
            let started = (try? engine.start()) != nil
            PerfMark.mark("tts.engine_start.end")
            guard started else { return }
        }
        if !player.isPlaying { player.play() }
        scheduleShutdown(after: 15)
    }

    func activeVoice(forRouteKey key: String) -> (any NeuralVoice)? {
        active?.routeKey == key ? active?.voice : nil
    }

    func enqueue(_ text: String, voice: any NeuralVoice, routeKey: String? = nil) {
        if let routeKey, let current = active?.routeKey, current != routeKey { tuner.reset() }
        active = (voice, routeKey)
        SpeechTrace.current?.first("speech.neural")
        let previous = previousText
        previousText = text
        let generation = generation
        let prior = chain
        queuedSentences += 1
        shutdown?.cancel()
        chain = Task { [weak self] in
            await withTaskCancellationHandler { await prior?.value } onCancel: { prior?.cancel() }
            guard let self, self.generation == generation, !Task.isCancelled else { return }
            await self.waitForRoom(generation: generation)
            guard self.generation == generation, !Task.isCancelled else { return }
            var skipped: AsyncThrowingStream<Data, Error>?
            if voice is CloudVoice, let failed = self.failed, failed.until > .now {
                self.failed?.until = .now + Self.failedRest
                skipped = AsyncThrowingStream { $0.finish(throwing: failed.error) }
            }
            let stream = skipped ?? voice.audio(for: text, previous: previous)
            self.warmAudioEngineIfNeeded()
            do {
                var chunker = PCMChunker()
                var sawFirstChunk = false
                var scheduled = false
                var underrun = false
                for try await chunk in stream {
                    guard self.generation == generation else { return }
                    if !sawFirstChunk, !chunk.isEmpty {
                        sawFirstChunk = true
                        SpeechTrace.current?.first("speech.packet")
                        PerfMark.mark("tts.first_chunk", runID: SpeechTrace.current?.id)
                    }
                    if scheduled, self.pendingBuffers == 0, !underrun, !chunk.isEmpty {
                        underrun = true
                        self.tuner.recordUnderrun()
                        PerfMark.mark("tts.underrun", runID: SpeechTrace.current?.id)
                    }
                    let minimum = self.tuner.minimum(scheduledFrames: self.scheduledFrames)
                    if let pcm = chunker.append(chunk, minimum: minimum) {
                        self.schedule(pcm, generation: generation)
                        scheduled = true
                    }
                }
                guard self.generation == generation else { return }
                if let tail = chunker.finish() { self.schedule(tail, generation: generation) }
                if scheduled, !underrun { self.tuner.recordSmoothPlayback() }
            } catch {
                guard self.generation == generation else { return }
                // The player cannot hear the system voice, so a later cloud sentence would talk over it.
                if skipped == nil, voice is CloudVoice { self.failed = (error, .now + Self.failedRest) }
                // The next sentence is fetched while this voice is still talking; the fallback must not talk over it.
                await self.waitForRoom(generation: generation, frames: 0)
                guard self.generation == generation else { return }
                self.onFailure(text, error)
            }
            guard self.generation == generation else { return }
            self.queuedSentences -= 1
            self.settleIfIdle()
        }
    }

    private func waitForRoom(generation: Int, frames: Int = maxScheduledAheadFrames) async {
        while self.generation == generation, scheduledFrames > frames || (frames == 0 && playout.isDraining), !Task.isCancelled {
            await withCheckedContinuation { roomWaiter = $0 }
        }
    }

    private func releaseRoomWaiter() {
        let waiter = roomWaiter
        roomWaiter = nil
        waiter?.resume()
    }

    func stop() {
        generation += 1
        chain?.cancel()
        chain = nil
        queuedSentences = 0
        unplayed = []
        playback += 1
        previousText = nil
        active = nil
        failed = nil
        renderProbe?.cancel()
        playout.cancel()
        if player.isPlaying { player.stop() }
        releaseRoomWaiter()
        scheduleShutdown()
        SpeechCompletionSignal.shared.fire()
    }

    private func warmAudioEngineIfNeeded() {
        guard !engine.isRunning else { return }
        PerfMark.mark("tts.engine_start.begin")
        engine.prepare()
        _ = try? engine.start()
        PerfMark.mark("tts.engine_start.end")
    }

    nonisolated static func convertInt16PCMToFloat32(
        _ pcm: Data,
        into output: UnsafeMutablePointer<Float>,
        frames: Int
    ) {
        guard frames > 0 else { return }
        pcm.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return }
            #if _endian(little)
            if Int(bitPattern: base) % MemoryLayout<Int16>.alignment == 0 {
                let samples = base.assumingMemoryBound(to: Int16.self)
                vDSP_vflt16(samples, 1, output, 1, vDSP_Length(frames))
                var scale: Float = 1.0 / 32_768.0
                vDSP_vsmul(output, 1, &scale, output, 1, vDSP_Length(frames))
                return
            }
            #endif
            for index in 0..<frames {
                let sample = Int16(littleEndian: raw.loadUnaligned(fromByteOffset: index * 2, as: Int16.self))
                output[index] = Float(sample) / 32_768.0
            }
        }
    }

    private func schedule(_ pcm: Data, generation: Int) {
        guard self.generation == generation else { return }
        shutdown?.cancel()
        if !engine.isRunning {
            do { try engine.start() } catch { return onError(error.localizedDescription) }
        }
        let starting = pendingBuffers == 0
        for start in stride(from: 0, to: pcm.count, by: Self.pieceBytes) {
            let piece = pcm.dropFirst(start).prefix(Self.pieceBytes)
            let frames = AVAudioFrameCount(piece.count / 2)
            guard frames > 0, let buffer = AVAudioPCMBuffer(pcmFormat: Self.format, frameCapacity: frames) else { return }
            buffer.frameLength = frames
            Self.convertInt16PCMToFloat32(piece, into: buffer.floatChannelData![0], frames: Int(frames))
            unplayed.append(buffer)
            play(buffer)
            if starting, start == 0 { renderProbe?.arm(SpeechTrace.current) }
        }
        if !player.isPlaying { player.play() }
        if starting { onScheduled() }
    }

    private func play(_ buffer: AVAudioPCMBuffer) {
        let playback = playback
        let id = ObjectIdentifier(buffer)
        player.scheduleBuffer(buffer, completionCallbackType: .dataRendered) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.playback == playback, let index = self.unplayed.firstIndex(where: { ObjectIdentifier($0) == id }) else { return }
                // A stopped engine reports everything it still held as played.
                guard self.engine.isRunning else { return self.resumeAfterRouteChange() }
                self.unplayed.remove(at: index)
                if self.unplayed.isEmpty {
                    self.playout.drain(self.player, format: Self.format) { [weak self] in
                        self?.releaseRoomWaiter()
                        self?.settleIfIdle()
                    }
                }
                if self.scheduledFrames <= Self.maxScheduledAheadFrames { self.releaseRoomWaiter() }
            }
        }
    }

    /// macOS stops the engine when the sound moves to another device, or when a headset changes mode, and forgets what it was given to play.
    private func resumeAfterRouteChange(attempt: Int = 0) {
        guard isSpeaking else { return }
        playback += 1
        playout.cancel()
        player.stop()
        guard !unplayed.isEmpty else { settleIfIdle(); releaseRoomWaiter(); return }
        do {
            engine.prepare()
            try engine.start()
        } catch {
            guard attempt < 10 else {
                unplayed = []
                releaseRoomWaiter()
                settleIfIdle()
                return onError(error.localizedDescription)
            }
            let playback = playback
            Task { [weak self] in
                try? await Task.sleep(for: .milliseconds(200))
                guard let self, self.playback == playback else { return }
                self.resumeAfterRouteChange(attempt: attempt + 1)
            }
            return
        }
        PerfMark.mark("tts.route_resumed")
        unplayed.forEach(play)
        player.play()
    }

    private func settleIfIdle() {
        guard !isSpeaking else { return }
        previousText = nil
        active = nil
        onIdle()
        scheduleShutdown()
        SpeechCompletionSignal.shared.fire()
    }

    private func scheduleShutdown(after delay: TimeInterval = 3) {
        shutdown?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self, !self.isSpeaking else { return }
            self.active = nil
            self.player.stop()
            self.engine.stop()
        }
        shutdown = work
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
    }
}

enum SpeechEngineChoice: Hashable, Sendable {
    case system
    case kokoro
    case cloud(CloudVoiceProvider)

    init?(rawValue: String) {
        switch rawValue {
        case "system": self = .system
        case "kokoro": self = .kokoro
        default:
            guard let provider = CloudVoiceProvider(rawValue: rawValue) else { return nil }
            self = .cloud(provider)
        }
    }

    var rawValue: String {
        switch self {
        case .system: "system"
        case .kokoro: "kokoro"
        case .cloud(let provider): provider.rawValue
        }
    }

    static var current: SpeechEngineChoice {
        SpeechEngineChoice(rawValue: PerryPreferences.speechEngine) ?? .system
    }
}

typealias CloudVoiceProvider = VoiceService

extension VoiceService: Identifiable {
    public var id: String { rawValue }

    var name: String {
        switch self {
        case .elevenLabs: "ElevenLabs"
        case .openAI: "OpenAI"
        case .cartesia: "Cartesia"
        }
    }

    var keyAccount: String { "voice.\(rawValue)" }

    var voicePreferenceKey: String { "perry.speech.cloudVoice.\(rawValue)" }

    var keysPage: URL {
        switch self {
        case .elevenLabs: URL(string: "https://elevenlabs.io/app/settings/api-keys")!
        case .openAI: URL(string: "https://platform.openai.com/api-keys")!
        case .cartesia: URL(string: "https://play.cartesia.ai/keys")!
        }
    }

    var defaultVoice: CloudVoiceOption {
        switch self {
        case .elevenLabs: CloudVoiceOption(id: "21m00Tcm4TlvDq8ikWAM", name: "Rachel")
        case .openAI: CloudVoiceOption(id: "marin", name: "Marin")
        case .cartesia: CloudVoiceOption(id: "db6b0ed5-d5d3-463d-ae85-518a07d3c2b4", name: "Cartesia default")
        }
    }

    static func provider(forKey key: String) -> CloudVoiceProvider? {
        let key = key.trimmingCharacters(in: .whitespacesAndNewlines)
        if key.wholeMatch(of: #/sk_car_[A-Za-z0-9_\-]{16,}/#) != nil { return .cartesia }
        if key.wholeMatch(of: #/sk_[0-9a-f]{40,64}/#) != nil { return .elevenLabs }
        if key.wholeMatch(of: #/sk-(?:proj-|svcacct-)?[A-Za-z0-9_\-]{32,}/#) != nil { return .openAI }
        return nil
    }

    func speechRequest(text: String, voiceID: String, key: String, previous: String?, speed: Double) -> URLRequest {
        var body: [String: Any]
        var request: URLRequest
        switch self {
        case .elevenLabs:
            request = URLRequest(url: URL(string: "https://api.elevenlabs.io/v1/text-to-speech/\(voiceID)/stream?output_format=pcm_24000")!)
            request.setValue(key, forHTTPHeaderField: "xi-api-key")
            body = ["text": text, "model_id": "eleven_flash_v2_5",
                    "voice_settings": ["stability": 0.45, "similarity_boost": 0.8, "speed": min(max(speed, 0.7), 1.2)]]
            if let previous { body["previous_text"] = previous }
        case .openAI:
            request = URLRequest(url: URL(string: "https://api.openai.com/v1/audio/speech")!)
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            body = ["model": "gpt-4o-mini-tts", "voice": voiceID, "input": text, "response_format": "pcm",
                    "speed": min(max(speed, 0.5), 2),
                    "instructions": "Speak like a warm, relaxed friend. Natural pace, light and conversational."]
        case .cartesia:
            request = URLRequest(url: URL(string: "https://api.cartesia.ai/tts/bytes")!)
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            request.setValue("2026-08-14", forHTTPHeaderField: "Cartesia-Version")
            body = ["model_id": "sonic-3.6", "transcript": text, "voice": ["id": voiceID], "language": "en",
                    "output_format": ["container": "raw", "encoding": "pcm_s16le", "sample_rate": 24_000]]
        }
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        request.timeoutInterval = 20
        request.networkServiceType = .responsiveData
        return request
    }

    private static let connectionWarmth = OSAllocatedUnfairLock(initialState: [String: Date]())

    func warmConnection(session: URLSession = .shared, now: Date = Date()) {
        let due = Self.connectionWarmth.withLock { warmed -> Bool in
            if let last = warmed[rawValue], now.timeIntervalSince(last) < 20 { return false }
            warmed[rawValue] = now
            return true
        }
        guard due else { return }
        var request = URLRequest(url: apiHost)
        request.httpMethod = "HEAD"
        request.timeoutInterval = 5
        request.cachePolicy = .reloadIgnoringLocalCacheData
        request.networkServiceType = .responsiveData
        session.dataTask(with: request).resume()
    }

    private var apiHost: URL {
        switch self {
        case .elevenLabs: URL(string: "https://api.elevenlabs.io/")!
        case .openAI: URL(string: "https://api.openai.com/")!
        case .cartesia: URL(string: "https://api.cartesia.ai/")!
        }
    }

    func voicesRequest(key: String) -> URLRequest? {
        var request: URLRequest
        switch self {
        case .elevenLabs:
            request = URLRequest(url: URL(string: "https://api.elevenlabs.io/v2/voices?page_size=100")!)
            request.setValue(key, forHTTPHeaderField: "xi-api-key")
        case .openAI:
            request = URLRequest(url: URL(string: "https://api.openai.com/v1/models/gpt-4o-mini-tts")!)
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        case .cartesia:
            request = URLRequest(url: URL(string: "https://api.cartesia.ai/voices?limit=100")!)
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            request.setValue("2026-08-14", forHTTPHeaderField: "Cartesia-Version")
        }
        return request
    }

    func parseVoices(_ data: Data) -> [CloudVoiceOption] {
        switch self {
        case .openAI:
            return ["marin", "cedar", "coral", "sage", "ash", "ballad", "verse", "alloy"].map {
                CloudVoiceOption(id: $0, name: $0.capitalized)
            }
        case .elevenLabs, .cartesia:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let rows = (object["voices"] ?? object["data"]) as? [[String: Any]] else { return [] }
            return rows.compactMap { row in
                guard let id = (row["voice_id"] ?? row["id"]) as? String, let name = row["name"] as? String else { return nil }
                let labels = row["labels"] as? [String: Any]
                let detail = [labels?["accent"], labels?["description"] ?? row["description"]].compactMap { $0 as? String }.first
                return CloudVoiceOption(id: id, name: name, detail: detail)
            }
        }
    }

    func preferredVoice(in voices: [CloudVoiceOption]) -> CloudVoiceOption? {
        let favourites = ["Jessica", "Sarah", "Laura", "Alice", "Matilda", "Aria", "Rachel", "Katie", "Brooke"]
        switch self {
        case .openAI: return defaultVoice
        case .elevenLabs:
            return favourites.lazy.compactMap { name in voices.first { $0.name.hasPrefix(name) } }.first ?? voices.first
        case .cartesia:
            return voices.first { $0.id == defaultVoice.id } ?? voices.first
        }
    }

    var hasKey: Bool { storedKey() != nil }

    func storedKey(keychain: KeychainStore = KeychainStore()) -> String? {
        if let key = try? keychain.readChecked(account: keyAccount) { return key }
        guard self == .openAI else { return nil }
        return try? keychain.readChecked(account: RealtimeProvider(.openAI).keychainAccount)
    }

    func removeStoredKey(keychain: any KeyDeleting = KeychainStore()) throws {
        try keychain.deleteChecked(account: keyAccount)
        Self.noteKeyChanged()
    }

    static func noteKeyChanged() {
        keyEpochLock.withLock { $0 += 1 }
    }

    private static let keyEpochLock = OSAllocatedUnfairLock(initialState: 0)

    static var keyEpoch: Int { keyEpochLock.withLock { $0 } }

    func verify(key: String, session: URLSession = .shared) async throws -> [CloudVoiceOption] {
        guard let request = voicesRequest(key: key) else { return [] }
        let (data, response) = try await session.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw NeuralSpeechError(message: status == 401 || status == 403
                ? "\(name) did not accept that key."
                : "\(name) answered with error \(status).")
        }
        return parseVoices(data)
    }
}

struct CloudVoiceOption: Identifiable, Hashable, Codable, Sendable {
    let id: String
    let name: String
    var detail: String? = nil
}

struct CloudVoice: NeuralVoice {
    let provider: CloudVoiceProvider
    let voiceID: String
    let key: String
    var speed: Double = 1
    var session: URLSession = .shared
    var patience: TimeInterval?

    var spellsNumbers: Bool { provider == .elevenLabs }

    /// Limits only the wait for the first audio; a stream that has started may be as slow as it likes.
    /// OpenAI's slowest healthy starts come close to four seconds; the others answer within one.
    var firstAudioLimit: TimeInterval { patience ?? (provider == .openAI ? 5 : 3) }

    func prewarm() {
        provider.warmConnection(session: session)
    }

    func audio(for text: String, previous: String?) -> AsyncThrowingStream<Data, Error> {
        let request = provider.speechRequest(text: text, voiceID: voiceID, key: key, previous: previous, speed: speed)
        let provider = provider
        let session = session
        let limit = firstAudioLimit
        return AsyncThrowingStream(bufferingPolicy: .unbounded) { continuation in
            let task = session.dataTask(with: request)
            let delegate = SpeechStreamDelegate(provider: provider, continuation: continuation)
            task.delegate = delegate
            continuation.onTermination = { _ in task.cancel() }
            task.resume()
            DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + limit) { [weak delegate] in
                delegate?.giveUpIfSilent()
            }
        }
    }
}

private final class SpeechStreamDelegate: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let provider: CloudVoiceProvider
    private let continuation: AsyncThrowingStream<Data, Error>.Continuation
    private let heard = OSAllocatedUnfairLock<Bool?>(initialState: nil)

    func giveUpIfSilent() {
        let silent = heard.withLock { heard in
            guard heard == nil else { return false }
            heard = false
            return true
        }
        if silent { continuation.finish(throwing: URLError(.timedOut)) }
    }

    init(provider: CloudVoiceProvider, continuation: AsyncThrowingStream<Data, Error>.Continuation) {
        self.provider = provider
        self.continuation = continuation
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            continuation.finish(throwing: NeuralSpeechError(message: status == 401 || status == 403
                ? "\(provider.name) did not accept the voice key."
                : "\(provider.name) couldn’t speak that (error \(status)). Try again."))
            return completionHandler(.cancel)
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        let wanted = heard.withLock { heard in
            if heard == nil { heard = true }
            return heard == true
        }
        if wanted { continuation.yield(data) }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if let error { continuation.finish(throwing: error) } else { continuation.finish() }
    }
}
