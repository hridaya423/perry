import Foundation
import os

struct KokoroVoice: NeuralVoice {
    static let defaultVoice = "af_heart"
    static let voices: [CloudVoiceOption] = [
        CloudVoiceOption(id: "af_heart", name: "Heart", detail: "Warm, American"),
        CloudVoiceOption(id: "af_bella", name: "Bella", detail: "Bright, American"),
        CloudVoiceOption(id: "am_michael", name: "Michael", detail: "Calm, American"),
        CloudVoiceOption(id: "bf_emma", name: "Emma", detail: "Clear, British"),
        CloudVoiceOption(id: "bm_george", name: "George", detail: "Low, British"),
    ]

    let voice: String
    let speed: Double

    var spellsNumbers: Bool { false }

    static var modelsDirectory: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Perry/Voices/Kokoro", isDirectory: true)
    }

    static var usesLegacyRoute: Bool { ProcessInfo.processInfo.operatingSystemVersion.majorVersion >= 27 }

    static var helperArguments: [String] {
        let voice = PerryPreferences.kokoroVoice ?? defaultVoice
        return ["--models", modelsDirectory.path, "--voice", voice] + (usesLegacyRoute ? ["--legacy"] : [])
    }

    private static var marker: URL {
        modelsDirectory.appendingPathComponent(usesLegacyRoute ? ".installed-ane" : ".installed")
    }

    static var isInstalled: Bool {
        FileManager.default.fileExists(atPath: marker.path)
    }

    static func installed(speed: Double) -> KokoroVoice? {
        guard isInstalled, !KokoroHelper.shared.crashed else { return nil }
        let voice = PerryPreferences.kokoroVoice ?? defaultVoice
        return KokoroVoice(voice: voice, speed: speed)
    }

    func audio(for text: String, previous: String?) -> AsyncThrowingStream<Data, Error> {
        let request = KokoroHelper.Request(text: text, voice: voice, speed: Float(speed))
        let abandoned = OSAllocatedUnfairLock(initialState: false)
        return AsyncThrowingStream { continuation in
            continuation.onTermination = { _ in abandoned.withLock { $0 = true } }
            KokoroHelper.shared.synthesizeStream(
                request,
                isCancelled: { abandoned.withLock { $0 } },
                onChunk: { chunk in
                    guard !abandoned.withLock({ $0 }) else { return }
                    continuation.yield(chunk)
                },
                completion: { result in
                    switch result {
                    case .success:
                        continuation.finish()
                    case .failure(let error):
                        continuation.finish(throwing: error)
                    }
                }
            )
        }
    }

    func prewarm() {
        KokoroHelper.shared.warm()
    }

    /// macOS compiles the voice again for every new copy of Perry or of itself, which takes about ten seconds.
    /// Doing that once at launch keeps the first spoken word from waiting for it.
    @MainActor static func prepareAfterUpdate() {
        guard isInstalled, SpeechEngineChoice.current == .kokoro, let copy = thisCopy, PerryPreferences.kokoroPreparedFor != copy,
              ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil else { return }
        KokoroHelper.shared.warm { Task { @MainActor in PerryPreferences.kokoroPreparedFor = copy } }
    }

    private static var thisCopy: String? {
        guard let helper = Bundle.main.url(forAuxiliaryExecutable: "perry-voice"),
              let built = try? FileManager.default.attributesOfItem(atPath: helper.path)[.modificationDate] as? Date else { return nil }
        return "\(Int(built.timeIntervalSince1970)) \(ProcessInfo.processInfo.operatingSystemVersionString)"
    }

    static func install(progress: @escaping @Sendable (String) -> Void) async throws {
        try FileManager.default.createDirectory(at: modelsDirectory, withIntermediateDirectories: true)
        guard let helper = Bundle.main.url(forAuxiliaryExecutable: "perry-voice") else {
            throw NeuralSpeechError(message: "The local voice helper is missing from this build.")
        }
        let process = Process()
        process.executableURL = helper
        process.arguments = ["--install"] + helperArguments
        let output = Pipe()
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        progress("Downloading the voice…")
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            process.terminationHandler = { process in
                if process.terminationStatus == 0 {
                    continuation.resume()
                } else {
                    continuation.resume(throwing: NeuralSpeechError(message: "The local voice did not finish installing. Check the network and try again."))
                }
            }
            do { try process.run() } catch { continuation.resume(throwing: error) }
        }
        FileManager.default.createFile(atPath: marker.path, contents: Data())
        if usesLegacyRoute {
            try? FileManager.default.removeItem(at: modelsDirectory.appendingPathComponent("kokoro-82m-coreml/ANE-v3"))
            try? FileManager.default.removeItem(at: modelsDirectory.appendingPathComponent(".installed"))
        }
        progress("Ready")
    }
}

@MainActor
final class KokoroInstaller: ObservableObject {
    static let shared = KokoroInstaller()

    @Published private(set) var downloading = false
    @Published private(set) var failure: String?

    func start() {
        guard !downloading, !KokoroVoice.isInstalled,
              ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil else { return }
        downloading = true
        failure = nil
        Task {
            do {
                try await KokoroVoice.install { _ in }
            } catch {
                failure = error.localizedDescription
            }
            downloading = false
        }
    }
}

struct KokoroKeepAlive {
    static let afterWarm: TimeInterval = 60
    static let afterSpeech: TimeInterval = 180
    static let shortestReuse: TimeInterval = 90
    static let longestReuse: TimeInterval = 600
    static let reuseMargin = 1.5
    static let gapsKept = 5

    private(set) var deadline: TimeInterval = -.infinity
    private var lastSpoke: TimeInterval?
    private var gaps: [TimeInterval] = []

    mutating func extend(now: TimeInterval, spoke: Bool) -> TimeInterval {
        if spoke {
            if let lastSpoke, now > lastSpoke, now - lastSpoke < Self.longestReuse * 2 {
                gaps.append(now - lastSpoke)
                if gaps.count > Self.gapsKept { gaps.removeFirst() }
            }
            lastSpoke = now
        }
        deadline = max(deadline, now + (spoke ? speechWindow : Self.afterWarm))
        return deadline - now
    }

    var speechWindow: TimeInterval {
        guard gaps.count >= 2, let longest = gaps.max() else { return Self.afterSpeech }
        return min(max(longest * Self.reuseMargin, Self.shortestReuse), Self.longestReuse)
    }

    func isExpired(now: TimeInterval) -> Bool { now >= deadline }

    mutating func reset() {
        deadline = -.infinity
        lastSpoke = nil
        gaps.removeAll()
    }
}

struct KokoroLineBuffer {
    private var buffer = Data()

    mutating func append(_ chunk: Data) {
        buffer.append(chunk)
    }

    mutating func nextLine() -> Data? {
        guard let newline = buffer.firstIndex(of: 0x0A) else { return nil }
        let line = Data(buffer[buffer.startIndex..<newline])
        let after = buffer.index(after: newline)
        if after < buffer.endIndex {
            buffer = buffer[after...]
        } else {
            buffer.removeAll(keepingCapacity: true)
        }
        return line
    }

    mutating func takeBytes(upTo maxCount: Int) -> Data? {
        guard maxCount > 0, !buffer.isEmpty else { return nil }
        let take = min(maxCount, buffer.count)
        let end = buffer.index(buffer.startIndex, offsetBy: take)
        let out = Data(buffer[buffer.startIndex..<end])
        if end < buffer.endIndex {
            buffer = buffer[end...]
        } else {
            buffer.removeAll(keepingCapacity: true)
        }
        return out
    }

    mutating func clear() {
        buffer.removeAll(keepingCapacity: false)
    }
}

final class KokoroHelper: @unchecked Sendable {
    struct Request: Encodable {
        let text: String
        let voice: String
        let speed: Float
    }

    static let shared = KokoroHelper()

    private let queue = DispatchQueue(label: "dev.perry.kokoro", qos: .userInitiated)
    private var process: Process?
    private var input: FileHandle?
    private var output: FileHandle?
    private var readBuffer = KokoroLineBuffer()
    private var idleTimer: DispatchWorkItem?
    private var keepAlive = KokoroKeepAlive()
    private let crashFlag = OSAllocatedUnfairLock(initialState: false)
    private var pressure: DispatchSourceMemoryPressure?
    private static let logger = Logger(subsystem: "ai.perry.talk", category: "kokoro")

    init() {
        let source = DispatchSource.makeMemoryPressureSource(eventMask: [.warning, .critical], queue: queue)
        source.setEventHandler { [weak self] in
            guard let self, process != nil else { return }
            PerfMark.mark("tts.kokoro.memory_pressure_exit")
            idleTimer?.cancel()
            terminate()
        }
        pressure = source
        source.resume()
    }

    deinit { pressure?.cancel() }

    var crashed: Bool { crashFlag.withLock { $0 } }

    func warm(onReady: (@Sendable () -> Void)? = nil) {
        guard !crashed else { return }
        queue.async { [self] in
            let ready = (try? started(prewarm: true)) != nil
            scheduleIdleExit(spoke: false)
            if ready { onReady?() }
        }
    }

    /// One crash keeps replies off this voice. Asking to hear it is a reason to try it again.
    func forgiveCrash() { crashFlag.withLock { $0 = false } }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    private func scheduleIdleExit(spoke: Bool) {
        idleTimer?.cancel()
        let delay = keepAlive.extend(now: Self.now, spoke: spoke)
        let timer = DispatchWorkItem { [weak self] in
            guard let self, keepAlive.isExpired(now: Self.now) else { return }
            terminate()
        }
        idleTimer = timer
        queue.asyncAfter(deadline: .now() + delay, execute: timer)
    }

    func synthesizeStream(
        _ request: Request,
        isCancelled: @escaping @Sendable () -> Bool = { false },
        onChunk: @escaping (Data) -> Void,
        completion: @escaping (Result<Void, Error>) -> Void
    ) {
        queue.async { [self] in
            guard !isCancelled() else { return completion(.failure(CancellationError())) }
            idleTimer?.cancel()
            completion(Result { try run(request, onChunk: onChunk) })
            scheduleIdleExit(spoke: true)
        }
    }

    private func run(_ request: Request, onChunk: (Data) -> Void) throws {
        let (input, output) = try started(prewarm: false)
        var line = try JSONEncoder().encode(request)
        line.append(0x0A)
        try input.write(contentsOf: line)
        let header = try readHeader(output)
        if let error = header["error"] as? String, (header["bytes"] as? Int ?? 0) == 0 {
            throw NeuralSpeechError(message: "The local voice failed: \(error)")
        }
        var remaining = header["bytes"] as? Int ?? 0
        var sawFirstChunk = false
        while remaining > 0 {
            if let buffered = readBuffer.takeBytes(upTo: remaining) {
                remaining -= buffered.count
                if !sawFirstChunk { sawFirstChunk = true; PerfMark.mark("tts.kokoro.first_pcm") }
                onChunk(buffered)
                continue
            }
            guard let chunk = try output.read(upToCount: min(remaining, 8_192)), !chunk.isEmpty else {
                crashFlag.withLock { $0 = true }
                terminate()
                throw NeuralSpeechError(message: "The local voice stopped unexpectedly.")
            }
            remaining -= chunk.count
            if !sawFirstChunk { sawFirstChunk = true; PerfMark.mark("tts.kokoro.first_pcm") }
            onChunk(chunk)
        }
    }

    private func started(prewarm: Bool) throws -> (FileHandle, FileHandle) {
        if let process, process.isRunning, let input, let output { return (input, output) }
        guard let helper = Bundle.main.url(forAuxiliaryExecutable: "perry-voice") else {
            throw NeuralSpeechError(message: "The local voice helper is missing from this build.")
        }
        let process = Process()
        process.executableURL = helper
        process.arguments = KokoroVoice.helperArguments + (prewarm ? ["--warm"] : [])
        process.qualityOfService = .userInitiated
        let stdin = Pipe(), stdout = Pipe()
        process.standardInput = stdin
        process.standardOutput = stdout
        process.standardError = FileHandle.nullDevice
        _ = fcntl(stdin.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
        PerfMark.mark("tts.kokoro.spawn")
        try process.run()
        self.process = process
        input = stdin.fileHandleForWriting
        output = stdout.fileHandleForReading
        readBuffer.clear()
        let ready = try readHeader(stdout.fileHandleForReading)
        guard ready["ready"] as? Bool == true else {
            terminate()
            throw NeuralSpeechError(message: "The local voice could not start.")
        }
        PerfMark.mark("tts.kokoro.ready")
        if let phases = ready["phases"] as? [String: Any] {
            Self.logger.info("kokoro cold phases ms: \(String(describing: phases), privacy: .public)")
        }
        return (stdin.fileHandleForWriting, stdout.fileHandleForReading)
    }

    private func readHeader(_ handle: FileHandle) throws -> [String: Any] {
        while true {
            if let line = readBuffer.nextLine() {
                return (try JSONSerialization.jsonObject(with: line) as? [String: Any]) ?? [:]
            }
            // The helper waits for a request after its short ready line. A full-size read can deadlock.
            let chunk = handle.availableData
            guard !chunk.isEmpty else {
                crashFlag.withLock { $0 = true }
                terminate()
                throw NeuralSpeechError(message: "The local voice stopped unexpectedly.")
            }
            readBuffer.append(chunk)
        }
    }

    private func terminate() {
        process?.terminate()
        process = nil
        input = nil
        output = nil
        readBuffer.clear()
        keepAlive.reset()
    }
}
