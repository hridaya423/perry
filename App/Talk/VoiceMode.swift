import Foundation
import PerryCore

/// Keeps listening until the user turns it off. Each thing they say becomes a turn of its own, and what they say during a turn
/// steers it. Everything heard stays on this Mac until it is a request.
@MainActor
final class VoiceMode: ObservableObject {
    struct Hooks {
        var makeInput: () -> any TalkSpeechInput
        /// False while something else has the microphone or the session.
        var canListen: () -> Bool = { true }
        var pin: () -> Void = {}
        /// Whether Perry's own voice may be in what the microphone hears.
        var isSpeaking: () -> Bool = { false }
        var hush: () -> Void = {}
        /// False when nothing is running yet that could take it.
        var steer: (String) -> Bool = { _ in false }
        var changed: (Bool) -> Void = { _ in }
        var cue: (Bool) -> Void = { _ in }
        var failed: (Error) -> Void = { _ in }
        var requestPermission: () async -> Bool = { await DictationController.ensurePermission() }
    }

    private struct Ear {
        let input: any TalkSpeechInput
        let generation: Int
        var heard = ""
        /// The talk session has it, and is acting on what it hears.
        var isTaken = false
        var hasEnded = false
    }

    @Published private(set) var isOn = false
    private let talk: TalkSession
    private let hooks: Hooks
    private let parameters: EndOfTurnDetector.Parameters
    private let endpointer = ClickEndpointer()
    private var ear: Ear?
    private var generation = 0
    private var failures = 0
    private var tending: Task<Void, Never>?
    private var spokeAt = -TimeInterval.infinity
    private var locking: (any NSObjectProtocol)?

    private static let maxFailures = 3
    private static let echoTime: TimeInterval = 1.5

    static let parameters: EndOfTurnDetector.Parameters = {
        var parameters = EndOfTurnDetector.Parameters()
        // The recognizer starts afresh after this much quiet. Nobody is told.
        parameters.noSpeechAbort = 30
        return parameters
    }()

    init(talk: TalkSession, hooks: Hooks, parameters: EndOfTurnDetector.Parameters = VoiceMode.parameters) {
        self.talk = talk
        self.hooks = hooks
        self.parameters = parameters
    }

    func start(quietly: Bool = false) {
        guard !isOn else { return }
        (isOn, failures, talk.isAlwaysOn) = (true, 0, true)
        talk.onWords = { [weak self] in self?.note($0) }
        hooks.changed(true)
        if !quietly { hooks.cue(true) }
        locking = DistributedNotificationCenter.default().addObserver(forName: Notification.Name("com.apple.screenIsLocked"), object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.stop() }
        }
        tending = Task { [weak self] in
            guard await self?.hooks.requestPermission() == true else {
                if !Task.isCancelled { self?.fail(DictationController.DictationError.permissionDenied) }
                return
            }
            while !Task.isCancelled {
                self?.tend()
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    func stop(quietly: Bool = false) {
        guard isOn else { return }
        tending?.cancel()
        tending = nil
        if let locking { DistributedNotificationCenter.default().removeObserver(locking) }
        locking = nil
        if ear?.isTaken == true { talk.holdCancelled() }
        drop()
        (isOn, talk.isAlwaysOn, talk.onWords) = (false, false, nil)
        hooks.changed(false)
        if !quietly { hooks.cue(false) }
    }

    private func fail(_ error: Error) {
        stop(quietly: true)
        hooks.failed(error)
    }

    private func tend() {
        if hooks.isSpeaking() { spokeAt = ProcessInfo.processInfo.systemUptime }
        guard hooks.canListen() else { return drop() }
        guard let ear else {
            if !talk.isHearing { listen() }
            return
        }
        if ear.isTaken {
            if talk.phase != .listening { drop() }
        } else if !ear.heard.isEmpty, talk.phase == .idle {
            take()
            if ear.hasEnded { release() }
        }
    }

    private func listen() {
        generation += 1
        let generation = generation, endpointer = endpointer, input = hooks.makeInput()
        input.onHeard = { [weak self] in self?.hear($0, generation: generation) }
        input.onStreamed = input.onHeard
        input.onLevel = { [weak self] time, rms in
            guard let outcome = endpointer.frame(rms: rms, at: time, generation: generation), outcome == .commit || outcome == .abort else { return }
            Task { @MainActor in self?.ended(generation: generation) }
        }
        endpointer.arm(generation: generation, startedAt: ProcessInfo.processInfo.systemUptime, parameters: parameters)
        ear = Ear(input: input, generation: generation)
        do {
            if try input.startIfReady() { return }
            Task { [weak self] in
                do { try await input.start() } catch { self?.couldNotListen(error, generation: generation) }
            }
        } catch { couldNotListen(error, generation: generation) }
    }

    /// A headset that connects takes the microphone away for a moment.
    private func couldNotListen(_ error: Error, generation: Int) {
        guard ear?.generation == generation else { return }
        drop()
        failures += 1
        if failures >= Self.maxFailures { fail(error) }
    }

    private func drop() {
        endpointer.disarm()
        ear?.input.onLevel = nil
        if ear?.isTaken == false { ear?.input.cancel() }
        ear = nil
    }

    private func hear(_ text: String, generation: Int) {
        guard ear?.generation == generation, ear?.isTaken == false else { return }
        failures = 0
        note(text)
        let said = withoutEcho(text)
        guard !said.isEmpty else { return }
        ear?.heard = said
        switch talk.phase {
        case .idle: take()
        case .speaking where said.split(separator: " ").count > 1: hooks.hush()
        default: break
        }
    }

    private func note(_ text: String) {
        guard let ear else { return }
        if ear.isTaken { self.ear?.heard = text }
        _ = endpointer.transcript(text, at: ProcessInfo.processInfo.systemUptime, generation: ear.generation)
    }

    private func take() {
        guard let ear else { return }
        hooks.pin()
        talk.keyDown()
        guard talk.phase == .listening else { return drop() }
        self.ear?.isTaken = true
        let echo = isNearSpeech ? talk.answerText : ""
        talk.holdCommitted(with: ear.input, saying: ear.heard) { Self.dropping(echo, from: $0) }
    }

    private func release() {
        ear?.input.onLevel = nil
        ear = nil
        talk.keyUp()
    }

    private func ended(generation: Int) {
        guard let ear, ear.generation == generation else { return }
        let said = ear.heard
        if Self.turnsOff(said) { return stop() }
        if Self.isNothing(said) || Self.isStop(said) {
            if ear.isTaken { talk.holdCancelled() } else if Self.isStop(said), talk.phase != .idle { talk.stopTurn() }
            return drop()
        }
        if ear.isTaken { return release() }
        if talk.phase == .idle {
            take()
            release()
        } else if hooks.steer(said) {
            drop()
        } else {
            self.ear?.hasEnded = true
        }
    }

    // MARK: What was heard

    private var isNearSpeech: Bool { hooks.isSpeaking() || ProcessInfo.processInfo.systemUptime - spokeAt < Self.echoTime }

    private func withoutEcho(_ text: String) -> String { isNearSpeech ? Self.dropping(talk.answerText, from: text) : text }

    /// Perry's own voice comes back through the microphone ahead of the user's.
    static func dropping(_ spoken: String, from heard: String) -> String {
        let spoken = Set(words(spoken))
        guard !spoken.isEmpty else { return heard }
        return heard.split(separator: " ").drop { word in words(word).allSatisfy(spoken.contains) }.joined(separator: " ")
    }

    private static func words(_ text: some StringProtocol) -> [String] {
        text.lowercased().split { !$0.isLetter && !$0.isNumber }.map(String.init)
    }

    static func turnsOff(_ said: String) -> Bool {
        said.lowercased().wholeMatch(of: #/\W*(?:(?:ok|okay|hey|perry|please)\W+)*(?:stop listening|voice mode off|turn off voice mode|go to sleep|goodbye)(?:\W+(?:perry|please|now))*\W*/#) != nil
    }

    static func isStop(_ said: String) -> Bool {
        said.lowercased().wholeMatch(of: #/\W*(?:(?:no|ok|okay|perry|please|wait)\W+)*(?:stop|cancel|never ?mind|wait|forget it)(?:\W+(?:it|that|perry|please|stop|now))*\W*/#) != nil
    }

    /// Sounds people make while they think or listen.
    static func isNothing(_ said: String) -> Bool {
        words(said).allSatisfy(["um", "uh", "umm", "uhh", "hmm", "hm", "mm", "mhm", "ah", "oh", "er", "ok", "okay", "yeah", "yep", "right", "so", "and", "the", "a", "i", "huh", "wow", "cool", "nice", "thanks", "thank", "you"].contains)
    }
}
