import AVFoundation
import os
import Speech
import PerryCore
import PerryGuide

struct WakeWordMatcher {
    private var recent: [Double] = []
    private var capture: (detector: EndOfTurnDetector, command: String)?

    mutating func tap(rms: Double) -> Bool {
        if capture == nil { record(rms) }
        return capture != nil
    }

    mutating func inspect(_ transcript: String, at now: TimeInterval) -> Bool {
        if var current = capture {
            current.command = Self.remainder(of: transcript)
            _ = current.detector.transcript(at: now, text: current.command, lastWordEnd: 0)
            capture = current
            return false
        }
        guard WakeWordGate(enabled: true).match(inTranscript: transcript) != nil else { return false }
        let command = Self.remainder(of: transcript)
        var detector = EndOfTurnDetector(startedAt: now, noiseFloor: floor)
        if !command.isEmpty {
            _ = detector.transcript(at: now, text: command, lastWordEnd: 0)
        }
        capture = (detector, command)
        return true
    }

    mutating func hear(rms: Double, at time: TimeInterval) -> String? {
        guard var current = capture else {
            record(rms)
            return nil
        }
        let event = current.detector.frame(at: time, rms: rms)
        capture = current
        switch event {
        case .commit?, .abort?:
            capture = nil
            return current.command
        default:
            return nil
        }
    }

    mutating func takeCommand() -> String? {
        defer { capture = nil }
        return capture?.command
    }

    mutating func reset() {
        self = WakeWordMatcher()
    }

    static func remainder(of transcript: String) -> String {
        let phraseWords = WakeWordGate.defaultPhrase.split(separator: " ").count
        return transcript.split(whereSeparator: \.isWhitespace).dropFirst(phraseWords).joined(separator: " ")
    }

    private var floor: Double? {
        guard !recent.isEmpty else { return nil }
        return recent.sorted()[recent.count / 5]
    }

    private mutating func record(_ rms: Double) {
        recent.append(rms)
        if recent.count > 75 { recent.removeFirst(recent.count - 75) }
    }
}

@MainActor
final class WakeWordListener {
    private let onWake: (String) -> Void
    private let onHeard: () -> Void
    private let onFailure: (String) -> Void
    private let onStarted: () -> Void
    private let mic = MicCapture()
    private let recognizer = SFSpeechRecognizer(locale: Locale(identifier: "en-US"))
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private var wantsToListen = false
    private var generation: UInt64 = 0
    private var activeGeneration: UInt64?
    private var pendingRestartGeneration: UInt64?
    private var retryChain: UInt64 = 0
    private let matcher = OSAllocatedUnfairLock(initialState: WakeWordMatcher())
    var retryDelays: [TimeInterval] = [0.5, 1.5, 3]
    lazy var beginListening: () throws -> Void = { [unowned self] in try self.startListening() }

    init(
        onWake: @escaping (String) -> Void,
        onHeard: @escaping () -> Void = {},
        onFailure: @escaping (String) -> Void = { _ in },
        onStarted: @escaping () -> Void = {}
    ) {
        self.onWake = onWake
        self.onHeard = onHeard
        self.onFailure = onFailure
        self.onStarted = onStarted
    }

    func start() {
        wantsToListen = true
        guard !isRunning else { return }
        pendingRestartGeneration = nil
        listenAfresh()
    }

    func stop() {
        wantsToListen = false
        retryChain &+= 1
        stopEngine()
    }

    var isRunning: Bool {
        activeGeneration != nil || mic.isRunning || request != nil || task != nil
    }

    private func startListening() throws {
        generation &+= 1
        let generation = generation
        activeGeneration = generation
        guard let recognizer, recognizer.isAvailable, recognizer.supportsOnDeviceRecognition else {
            throw ListenerError.unavailable
        }
        let recognitionRequest = SFSpeechAudioBufferRecognitionRequest()
        recognitionRequest.shouldReportPartialResults = true
        recognitionRequest.contextualStrings = ["hey", "Perry"]
        recognitionRequest.requiresOnDeviceRecognition = true
        request = recognitionRequest
        let matcher = matcher
        try mic.start(deviceID: nil) { buffer, when in
            recognitionRequest.append(buffer)
            let rms = MicCapture.rms(buffer)
            let time = AVAudioTime.seconds(forHostTime: when.hostTime)
            guard let command = matcher.withLock({ $0.hear(rms: rms, at: time) }) else { return }
            Task { @MainActor [weak self] in self?.finishFromAudio(command, generation: generation) }
        }
        task = recognizer.recognitionTask(with: recognitionRequest) { result, error in
            if let result {
                let transcript = result.bestTranscription.formattedString
                let isFinal = result.isFinal
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.inspect(transcript)
                    if isFinal { self.restartAfterTerminal(for: generation) }
                }
            } else if error != nil {
                Task { @MainActor [weak self] in
                    self?.restartAfterTerminal(for: generation)
                }
            }
        }
    }

    private func inspect(_ transcript: String) {
        guard wantsToListen else { return }
        let now = ProcessInfo.processInfo.systemUptime
        if matcher.withLock({ $0.inspect(transcript, at: now) }) {
            onHeard()
        }
    }

    private func finishFromAudio(_ command: String, generation: UInt64) {
        guard wantsToListen, activeGeneration == generation else { return }
        finish(with: command)
    }

    private func finish(with command: String) {
        stop()
        onWake(command)
    }

    private func restartAfterTerminal(for generation: UInt64) {
        if activeGeneration == generation, let command = matcher.withLock({ $0.takeCommand() }) {
            finish(with: command)
            return
        }
        guard wantsToListen else {
            stopEngine()
            return
        }
        guard activeGeneration == generation else { return }
        guard pendingRestartGeneration == nil else { return }
        pendingRestartGeneration = generation
        stopEngine()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
            guard let self,
                  self.wantsToListen,
                  self.pendingRestartGeneration == generation else { return }
            self.pendingRestartGeneration = nil
            self.listenAfresh()
        }
    }

    private func listenAfresh() {
        retryChain &+= 1
        listen(retrying: retryDelays[...], chain: retryChain)
    }

    private func listen(retrying delays: ArraySlice<TimeInterval>, chain: UInt64) {
        do {
            try beginListening()
            onStarted()
        } catch {
            stopEngine()
            guard let delay = delays.first else {
                onFailure(error.localizedDescription)
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                guard let self, self.retryChain == chain, self.wantsToListen, !self.isRunning else { return }
                self.listen(retrying: delays.dropFirst(), chain: chain)
            }
        }
    }

    private func stopEngine() {
        activeGeneration = nil
        matcher.withLock { $0.reset() }
        mic.stop()
        request?.endAudio()
        task?.cancel()
        request = nil
        task = nil
    }

    private enum ListenerError: LocalizedError {
        case unavailable

        var errorDescription: String? {
            "on-device wake-word recognition is unavailable"
        }
    }
}
