import Foundation
import PerryCore

/// Keeps listening until the user turns it off. Each thing they say becomes a turn of its own, and what they say during a turn
/// steers it. Everything heard stays on this Mac until it is a request.
@MainActor
final class VoiceMode {
    /// What the notch, the panel and Settings show. Someone who can't see that Perry is listening reaches for the keys.
    @MainActor
    final class Status: ObservableObject {
        @Published fileprivate(set) var isOn = false
        /// The words as they are heard, or how to begin.
        @Published fileprivate(set) var line: String?
        @Published fileprivate(set) var isHearing = false
    }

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
        /// A task or a typed chat is under way, and what is said goes to it.
        var direct: (() -> ((String) -> Void)?) = { nil }
        var changed: (Bool) -> Void = { _ in }
        var cue: (Bool) -> Void = { _ in }
        var failed: (Error) -> Void = { _ in }
        var requestPermission: () async -> Bool = { await DictationController.ensurePermission() }
    }

    private struct Ear {
        let input: any TalkSpeechInput
        let generation: Int
        var heard = ""
        /// Everything the microphone picked up, Perry's own voice included.
        var words = ""
        /// The talk session has it, and is acting on what it hears.
        var isTaken = false
        var hasEnded = false
    }

    let status: Status
    var isOn: Bool { status.isOn }
    private let talk: TalkSession
    private let hooks: Hooks
    private let parameters: EndOfTurnDetector.Parameters
    private let endpointer = ClickEndpointer()
    private var ear: Ear?
    private var generation = 0
    private var failures = 0
    private var listensAgainAt = -TimeInterval.infinity
    private var isLocked = false
    private var pending: Task<Void, Never>?
    private var lineEnds: Task<Void, Never>?
    private var tending: Task<Void, Never>?
    private var spokeAt = -TimeInterval.infinity
    private var locking: [any NSObjectProtocol] = []

    private static let maxFailures = 6
    private static let echoTime: TimeInterval = 1.5

    static let parameters: EndOfTurnDetector.Parameters = {
        var parameters = EndOfTurnDetector.Parameters()
        // The recognizer starts afresh after this much quiet. Nobody is told.
        parameters.noSpeechAbort = 30
        return parameters
    }()

    init(talk: TalkSession, hooks: Hooks, status: Status? = nil, parameters: EndOfTurnDetector.Parameters = VoiceMode.parameters) {
        self.talk = talk
        self.status = status ?? Status()
        self.hooks = hooks
        self.parameters = parameters
    }

    func start(quietly: Bool = false) {
        guard !isOn else { return }
        (status.isOn, failures, listensAgainAt, isLocked, talk.isAlwaysOn) = (true, 0, -.infinity, false, true)
        talk.onWords = { [weak self] in self?.note($0) }
        hooks.changed(true)
        if !quietly { hooks.cue(true) }
        show(Self.invitation)
        locking = [true, false].map { locks in
            DistributedNotificationCenter.default().addObserver(forName: Notification.Name(locks ? "com.apple.screenIsLocked" : "com.apple.screenIsUnlocked"), object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.lock(locks) }
            }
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
        locking.forEach(DistributedNotificationCenter.default().removeObserver)
        locking = []
        if ear?.isTaken == true { talk.holdCancelled() }
        drop()
        (status.isOn, talk.isAlwaysOn, talk.onWords) = (false, false, nil)
        hooks.changed(false)
        if !quietly { hooks.cue(false) }
        show(quietly ? nil : "Not listening", for: .milliseconds(1600))
    }

    private func lock(_ locks: Bool) {
        isLocked = locks
        guard locks else { return }
        if ear?.isTaken == true { talk.holdCancelled() }
        drop()
    }

    /// The talk keys, pressed out of habit. The microphone is already on, so letting go only ends the sentence sooner.
    func pressed() {
        if talk.phase == .speaking { hooks.hush() }
        if ear?.heard.isEmpty != false { show(Self.invitation) }
    }

    func released() {
        if ear?.isTaken == true { release() }
    }

    // MARK: What the user sees

    static let invitation = "Listening. Just talk."

    private func show(_ line: String?, isHearing: Bool = false, for time: Duration? = .seconds(5)) {
        lineEnds?.cancel()
        (status.line, status.isHearing) = (line, isHearing)
        guard line != nil, let time else { return }
        lineEnds = Task { [weak self] in
            guard (try? await Task.sleep(for: time)) != nil, let self else { return }
            (status.line, status.isHearing) = (isOn ? "Listening" : nil, false)
        }
    }

    private func fail(_ error: Error) {
        stop(quietly: true)
        hooks.failed(error)
    }

    private func tend() {
        if hooks.isSpeaking() { spokeAt = ProcessInfo.processInfo.systemUptime }
        guard !isLocked, hooks.canListen() else { return drop() }
        guard let ear else {
            if !talk.isHearing, ProcessInfo.processInfo.systemUptime >= listensAgainAt { listen() }
            return
        }
        if ear.isTaken {
            if talk.phase != .listening { drop() }
        } else if !ear.heard.isEmpty, talk.phase == .idle, hooks.direct() == nil {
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
            guard let outcome = endpointer.frame(rms: rms, at: time, generation: generation) else { return }
            if case .meter = outcome { return }
            Task { @MainActor in self?.receive(outcome, generation: generation) }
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
        listensAgainAt = ProcessInfo.processInfo.systemUptime + 0.25 * pow(2, Double(failures))
        if failures >= Self.maxFailures { fail(error) }
    }

    private func receive(_ outcome: ClickEndpointer.Outcome, generation: Int) {
        guard let ear, ear.generation == generation else { return }
        pending?.cancel()
        pending = nil
        switch outcome {
        case .pending where ear.isTaken:
            PerfMark.mark("talk.end.pending")
            pending = Task { [weak self] in
                guard let target = await self?.talk.pendingTarget(ear.heard), !Task.isCancelled,
                      let self, self.ear?.generation == generation, self.ear?.heard == ear.heard else { return }
                show("Click \(target)?", isHearing: true, for: .seconds(2))
            }
        case .resumed where ear.isTaken:
            PerfMark.mark("talk.end.resumed")
            talk.resumedSpeaking()
            show(ear.heard, isHearing: true, for: .seconds(3))
        case .abort, .commit: ended(generation: generation)
        default: break
        }
    }

    private func drop() {
        pending?.cancel()
        pending = nil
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
        case .idle: if hooks.direct() == nil { take() }
        case .speaking where said.split(separator: " ").count > 1: hooks.hush()
        default: break
        }
    }

    private func note(_ text: String) {
        guard let ear else { return }
        // Two recognizers listen. The slower one repeats words that were heard before, and the faster one leaves out the punctuation.
        let new = Self.words(text), known = Self.words(ear.words)
        guard new.count > known.count || !known.starts(with: new) || new == known && text.count > ear.words.count else { return }
        self.ear?.words = text
        if ear.isTaken { self.ear?.heard = text }
        let said = withoutEcho(text)
        if !said.isEmpty { show(said, isHearing: true, for: .seconds(3)) }
        if let event = endpointer.transcript(text, at: ProcessInfo.processInfo.systemUptime, generation: ear.generation) {
            receive(event, generation: ear.generation)
        }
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
        pending?.cancel()
        pending = nil
        endpointer.disarm()
        ear?.input.onLevel = nil
        ear = nil
        talk.keyUp()
    }

    private func ended(generation: Int) {
        guard let ear, ear.generation == generation else { return }
        let said = ear.heard
        if Self.turnsOff(said) { return stop() }
        if !ear.isTaken, let direct = hooks.direct() {
            drop()
            // Perry may be talking about the task, and must not steer it with its own words.
            if Self.isStop(said) || !Self.isNothing(said) && !isPerrysVoice { direct(Self.isStop(said) ? "stop" : said) }
            return
        }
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

    private var isPerrysVoice: Bool { hooks.isSpeaking() || ProcessInfo.processInfo.systemUptime - spokeAt < 0.5 }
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
