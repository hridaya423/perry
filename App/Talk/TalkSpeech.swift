import AppKit
import AVFoundation
import PerryBrain
import PerryCore
import Speech
import os

@MainActor
protocol TalkSpeechInput: AnyObject {
    func startIfReady() throws -> Bool
    func start() async throws
    func finalize() async -> (transcript: String, words: [SpokenWord])
    func cancel()
    func drainAfterRelease(whileWaiting: () -> Void) async throws
    func prepare()
    var needsLabels: Bool { get }
    var preparedSpeech: VerifiedPlanCompiler.Compiled? { get }
    var allowsSpeechPlan: Bool { get }
    var onHeard: ((String) -> Void)? { get set }
    /// Rougher words, sooner. Good enough to match against names on screen, never to be shown or sent.
    var onStreamed: ((String) -> Void)? { get set }
    /// How loud each piece of sound was. Called on the audio thread.
    var onLevel: (@Sendable (TimeInterval, Double) -> Void)? { get set }
    /// When voice last reached the recognizer this turn, on the `ProcessInfo.systemUptime` clock.
    var lastVoicedUptime: TimeInterval? { get }
    /// The user has said something and then stopped for a moment.
    var isPausing: Bool { get }
}

extension TalkSpeechInput {
    func startIfReady() throws -> Bool { false }
    func drainAfterRelease(whileWaiting: () -> Void) async throws { try await Task.sleep(for: .milliseconds(250)) }
    func prepare() {}
    var needsLabels: Bool { false }
    var preparedSpeech: VerifiedPlanCompiler.Compiled? { nil }
    var allowsSpeechPlan: Bool { false }
    var onHeard: ((String) -> Void)? { get { nil } set {} }
    var onStreamed: ((String) -> Void)? { get { nil } set {} }
    var onLevel: (@Sendable (TimeInterval, Double) -> Void)? { get { nil } set {} }
    var lastVoicedUptime: TimeInterval? { nil }
    var isPausing: Bool { false }
}

@MainActor
protocol TalkSpeechOutput: AnyObject {
    var isSpeaking: Bool { get }
    func speak(_ sentence: String)
    func shutUp()
    func prewarm()
    func waitUntilFinished(limit: Duration) async
}

extension TalkSpeechOutput {
    func prewarm() {}

    func waitUntilFinished(limit: Duration) async {
        let clock = ContinuousClock()
        let deadline = clock.now + limit
        while isSpeaking, !Task.isCancelled, clock.now < deadline {
            try? await Task.sleep(for: .milliseconds(25))
        }
    }
}

/// What counts as quiet here. A room is never silent, so it is measured before the user speaks and between their words.
struct SpeechLevel {
    static let silence = 0.001
    private static let smoothing = 0.03
    private var loudest = 0.0
    private var room: Double?
    private var sinceVoice: Double?
    private var average: Double?
    private var quietSince: TimeInterval?
    private var last: TimeInterval?

    mutating func record(time: TimeInterval, rms: Double) {
        guard time.isFinite, rms.isFinite else { return }
        loudest = max(loudest, rms)
        if rms >= max(0.01, loudest * 0.25) {
            // Only now is it known that what came before was the room, and not the user trailing off.
            if let sinceVoice { room = min(room ?? .infinity, sinceVoice) }
            (sinceVoice, average, quietSince, last) = (nil, nil, nil, nil)
            return
        }
        let share = last.map { min(max(time - $0, 0) / Self.smoothing, 1) } ?? 1
        let smooth = average.map { $0 + (rms - $0) * share } ?? rms
        (average, last) = (smooth, time)
        if quietSince == nil { quietSince = time }
        if let quietSince, time - quietSince >= Self.smoothing { sinceVoice = min(sinceVoice ?? .infinity, smooth) }
    }

    var quiet: Double { room.map { max(Self.silence, min($0 * 3, loudest * 0.08)) } ?? Self.silence }
}

struct SpeechReleaseTail {
    /// Longer than the gaps inside words. Whoever lets go after this much quiet has finished.
    static let finished: TimeInterval = 0.12
    private var level = SpeechLevel()
    var updates: AsyncStream<Void>.Continuation?
    private var lastBuffer: TimeInterval?
    private var lastVoice: TimeInterval?
    private var consecutiveQuiet: Int?

    /// Longer than any release tail, so the tail still counts and a number left over from an earlier turn does not.
    static let maximumVoiceAge: TimeInterval = 2

    mutating func record(time: TimeInterval, rms: Double) {
        guard time.isFinite, rms.isFinite else {
            updates?.finish()
            self = Self()
            return
        }
        if let lastBuffer, time <= lastBuffer || time - lastBuffer > 0.08 { lastVoice = nil }
        level.record(time: time, rms: rms)
        if rms > level.quiet, rms >= 0.01 || lastVoice != nil {
            lastVoice = time
            consecutiveQuiet = 0
        } else if let lastBuffer, time > lastBuffer, time - lastBuffer <= 0.0081 {
            consecutiveQuiet? += 1
        } else {
            consecutiveQuiet = nil
        }
        lastBuffer = time
        updates?.yield()
    }

    func pad(now: TimeInterval, latency: TimeInterval) -> Duration {
        guard latency.isFinite, latency >= 0 else { return .milliseconds(350) }
        let full = min(max(0.12 + latency, 0.15), 0.35)
        guard latency <= 0.035, let lastBuffer, let lastVoice, (0...0.08).contains(now - lastBuffer) else {
            return .milliseconds(Int((full * 1000).rounded()))
        }
        // Count only delivered quiet audio. Leave time for another tap and the device pipeline.
        let remaining = Self.finished - (lastBuffer - lastVoice)
        guard remaining > 0 else { return .zero }
        return .milliseconds(Int((min(full, max(remaining, latency + 0.025)) * 1000).rounded(.up)))
    }

    func hasRecentVoice(at release: TimeInterval) -> Bool {
        guard let lastBuffer, let lastVoice, lastVoice <= lastBuffer else { return false }
        return (0...0.08).contains(release - lastBuffer)
    }

    func receivedQuiet(after release: TimeInterval, now: TimeInterval, agreedClick: Bool = false) -> Bool {
        guard let lastBuffer, let lastVoice, lastVoice <= release, lastBuffer >= release + 0.020,
              (0...0.04).contains(now - lastBuffer) else { return false }
        if agreedClick, let consecutiveQuiet, consecutiveQuiet >= 4, now - lastBuffer <= 0.012,
           lastBuffer >= lastVoice + 0.024 { return true }
        return lastBuffer >= lastVoice + 0.04
    }

    var quiet: Double { level.quiet }

    func canPrepare(after release: TimeInterval) -> Bool {
        guard let lastBuffer, let lastVoice else { return false }
        return lastVoice <= release && lastBuffer >= release && hasPredictivePause
    }

    var hasPredictivePause: Bool {
        guard let lastBuffer, let lastVoice else { return false }
        return lastBuffer >= lastVoice + 0.016
    }

    func lastVoicedUptime(hostNow: TimeInterval, uptimeNow: TimeInterval) -> TimeInterval? {
        guard hostNow.isFinite, uptimeNow.isFinite, let lastBuffer, let lastVoice,
              lastVoice <= lastBuffer, hostNow >= lastBuffer, hostNow - lastBuffer <= Self.maximumVoiceAge
        else { return nil }
        return uptimeNow - (hostNow - lastVoice)
    }
}

/// Only the second decoder may finish during a pause. Apple still receives the entire utterance.
struct ClickPrediction {
    private var tail = SpeechReleaseTail()
    private var previous: TimeInterval?
    private var candidate: String?
    private(set) var flushed: String?
    private(set) var invalidated = false

    mutating func partial(_ click: String?) {
        if let flushed, click != flushed,
           click.map({ VerifiedPlanCompiler.completesSpokenClick(flushed, with: $0) }) != true {
            invalidated = true
        }
        candidate = click
    }

    mutating func shouldFlush(time: TimeInterval, rms: Double) -> Bool {
        defer { previous = time }
        if flushed != nil {
            guard let previous, time.isFinite, rms.isFinite, rms <= tail.quiet,
                  time > previous, time - previous <= 0.08 else {
                invalidated = true
                return false
            }
            return false
        }
        tail.record(time: time, rms: rms)
        guard let candidate, tail.hasPredictivePause else { return false }
        flushed = candidate
        return true
    }
}

struct SpeechPlanPreparation {
    private var candidate: VerifiedPlanCompiler.Compiled?
    var hasCandidate: Bool { candidate != nil }
    var clickCandidate: String? {
        guard let candidate, candidate.intent.edits.isEmpty, candidate.intent.click != nil else { return nil }
        return candidate.goal
    }
    private(set) var usable: VerifiedPlanCompiler.Compiled?
    private(set) var confirmed = false

    private(set) var anticipatingClick = false

    mutating func partial(_ text: String) {
        candidate = nil
        anticipatingClick = false
        guard text.utf8.count <= VerifiedPlanCompiler.maxGoalBytes else { return }
        let goal = text.trimmingCharacters(in: .whitespacesAndNewlines)
        switch goal.prefix(while: { !$0.isWhitespace }).lowercased() {
        case "click", "tap":
            anticipatingClick = true
            candidate = VerifiedPlanCompiler.compile(goal)
        case "set", "change": candidate = VerifiedPlanCompiler.compile(goal)
        default: break
        }
    }

    mutating func end(_ text: String, confirmed: Bool) {
        anticipatingClick = false
        defer { candidate = nil }
        let goal = text.trimmingCharacters(in: .whitespacesAndNewlines)
        self.confirmed = confirmed && !goal.isEmpty
        usable = self.confirmed && candidate?.goal.utf8.elementsEqual(goal.utf8) == true ? candidate : nil
    }
}

@MainActor
final class SFSpeechInput: TalkSpeechInput {
    private let tail = OSAllocatedUnfairLock(initialState: SpeechReleaseTail())
    private let levels = OSAllocatedUnfairLock<(@Sendable (TimeInterval, Double) -> Void)?>(initialState: nil)
    var onLevel: (@Sendable (TimeInterval, Double) -> Void)? {
        get { levels.withLock { $0 } }
        set { levels.withLock { $0 = newValue } }
    }
    private lazy var dictation: DictationController = {
        let controller = DictationController(
            onTranscript: { [weak self] in self?.finish(transcript: $0, confirmed: true) },
            onUnconfirmed: { [weak self] in self?.finish(transcript: $0) },
            onPartial: { [weak self] in self?.receivePartial($0) },
            onLevel: { [tail, levels] time, rms in
                tail.withLock { $0.record(time: time, rms: rms) }
                levels.withLock { $0 }?(time, rms)
            },
            onFailure: { [weak self] _ in self?.finish(transcript: nil) },
            onWords: { [weak self] in self?.latestWords = $0 }
        )
        controller.fastResults = true
        controller.onDrainingFinal = { [tail] in tail.withLock { _ = $0.updates?.yield() } }
        controller.onStreamed = { [weak self] in self?.receiveStreamed($0) }
        return controller
    }()
    var preferences: () -> DictationPreferences = { .default }
    var onPlanCandidate: (() -> Void)?
    var onHeard: ((String) -> Void)?
    var onStreamed: ((String) -> Void)?
    private var plan = SpeechPlanPreparation()
    private var checkedPartial: String?
    private var latestWords: [SpokenWord] = []
    private var latestTranscript = ""
    private var settled = false
    private var recording = false
    private var permissionRequest: UUID?
    private var finalization: CheckedContinuation<Void, Never>?

    func warmUp() {
        StreamingSpeech.prepare()
        _ = dictation
    }

#if DEBUG
    var replayTarget: AnalyzerTarget?

    func appendReplay(_ buffer: AVAudioPCMBuffer, at time: TimeInterval) {
        guard replayTarget != nil, recording else { return }
        dictation.appendReplay(buffer, at: time)
    }
#endif

    func startIfReady() throws -> Bool {
#if DEBUG
        if #available(macOS 26, *), let replayTarget {
            resetTurn()
            try dictation.startReplay(target: replayTarget)
            recording = true
            return true
        }
#endif
        guard DictationController.permissionGranted else { return false }
        try begin()
        return true
    }

    func start() async throws {
        if try startIfReady() { return }
        latestWords = []
        latestTranscript = ""
        settled = false
        let request = UUID()
        permissionRequest = request
        let granted = await DictationController.ensurePermission()
        guard permissionRequest == request else { return }
        permissionRequest = nil
        guard granted else { throw DictationController.DictationError.permissionDenied }
        try begin()
    }

    private func resetTurn() {
        permissionRequest = nil
        checkedPartial = nil
        latestWords = []
        latestTranscript = ""
        settled = false
        plan = SpeechPlanPreparation()
        tail.withLock { $0 = SpeechReleaseTail() }
        stability.reset()
    }

    private func begin() throws {
        resetTurn()
        dictation.configure(preferences())
        try dictation.start()
        recording = true
    }

    func finalize() async -> (transcript: String, words: [SpokenWord]) {
        guard !settled else { return (latestTranscript, latestWords) }
        guard recording else {
            permissionRequest = nil
            finish(transcript: nil, confirmed: false)
            return (latestTranscript, latestWords)
        }
        dictation.finish(checkedPartial: checkedPartial, interruptOnResumption: true) {
            latestTranscript = ""
            latestWords = []
            plan = SpeechPlanPreparation()
            stability.reset()
        }
        scheduleSettlement(afterRelease: true)
        await withCheckedContinuation { continuation in
            if settled {
                continuation.resume()
            } else {
                finalization = continuation
            }
        }
        return (latestTranscript, latestWords)
    }

    func prepare() {
        guard !recording, DictationController.permissionGranted else { return }
        dictation.configure(preferences())
        dictation.prepare()
    }

    func drainAfterRelease(whileWaiting: () -> Void) async throws {
        let clock = ContinuousClock()
        let start = clock.now
        let release = AVAudioTime.seconds(forHostTime: mach_absolute_time())
        let latency = dictation.inputLatency
        let full = tail.withLock { $0.pad(now: release, latency: latency) }
        guard full > .zero else {
            if !latestTranscript.isEmpty, !stability.endsRisky(now: ProcessInfo.processInfo.systemUptime) {
                checkedPartial = latestTranscript
            }
            return
        }
        let deadline = start + full
        if (0...0.035).contains(latency), tail.withLock({ $0.hasRecentVoice(at: release) }) {
            let initiallyEmpty = latestTranscript.isEmpty
            let risky = stability.endsRisky(now: ProcessInfo.processInfo.systemUptime)
            let overlapping = dictation.beginRelease()
            let stream = overlapping && latency <= 0.012 && (plan.anticipatingClick || initiallyEmpty)
                ? dictation.drainingStream : nil
            guard !risky, overlapping || !initiallyEmpty else {
                try await clock.sleep(until: deadline, tolerance: .zero)
                return
            }
            let (updates, signal) = AsyncStream<Void>.makeStream(bufferingPolicy: .bufferingNewest(1))
            tail.withLock { $0.updates = signal }
            defer {
                tail.withLock { $0.updates = nil }
                signal.finish()
            }
            signal.yield()
            var decoded: String?
            let decoder = stream.map { stream in
                Task { @MainActor in
                    guard let text = await stream.final(), !Task.isCancelled else { return }
                    decoded = text
                    signal.yield()
                }
            }
            defer { decoder?.cancel() }
            let timeout = Task {
                try await clock.sleep(until: deadline, tolerance: .zero)
                signal.finish()
            }
            defer { timeout.cancel() }
            var prepared = false
            for await _ in updates {
                if !prepared, !Task.isCancelled, tail.withLock({ $0.canPrepare(after: release) }) {
                    prepared = true
                    whileWaiting()
                }
                let final = dictation.drainingTranscript
                guard final != nil || !latestTranscript.isEmpty, overlapping || plan.anticipatingClick else { continue }
                let agreed: Bool
                if let stream, let decoded, let candidate = plan.clickCandidate {
                    agreed = dictation.agreesWithDrainingStream(stream, final: decoded, candidate: candidate)
                } else {
                    agreed = false
                }
                guard !initiallyEmpty || agreed || final != nil else { continue }
                let now = AVAudioTime.seconds(forHostTime: mach_absolute_time())
                if tail.withLock({ $0.receivedQuiet(after: release, now: now, agreedClick: agreed) }),
                   !stability.endsRisky(now: ProcessInfo.processInfo.systemUptime) {
                    if let final {
                        guard !TranscriptStability.hasRiskyEnding(final), !SpokenSteps.takesBack(final) else { continue }
                        PerfMark.mark("talk.stt.confirmed_quiet")
                    } else {
                        if agreed { PerfMark.mark("talk.stt.agreed_click") }
                        checkedPartial = latestTranscript
                    }
                    PerfMark.mark("talk.stt.quiet_after_release")
                    try Task.checkCancellation()
                    return
                }
            }
        }
        try await clock.sleep(until: deadline, tolerance: .zero)
        try Task.checkCancellation()
    }

    var needsLabels: Bool { plan.hasCandidate && plan.clickCandidate == nil }
    var preparedSpeech: VerifiedPlanCompiler.Compiled? { plan.usable }

    var allowsSpeechPlan: Bool { plan.confirmed }

    var lastVoicedUptime: TimeInterval? {
        let uptimeNow = ProcessInfo.processInfo.systemUptime
        let hostNow = AVAudioTime.seconds(forHostTime: mach_absolute_time())
        return tail.withLock { $0.lastVoicedUptime(hostNow: hostNow, uptimeNow: uptimeNow) }
    }

    var firstBufferNS: UInt64? { dictation.firstBufferNS }
    var isPausing: Bool { dictation.isPausing }

    func waitForPause(within limit: Duration) async {
        let mark = dictation.pauses.revision
        if !isPausing { await dictation.pauses.wait(after: mark, within: limit) }
    }

    private var settlement: Task<Void, Never>?
    private var stability = TranscriptStability()

    private func receiveStreamed(_ text: String) {
        guard !settled else { return }
        onStreamed?(text)
    }

    private func receivePartial(_ text: String) {
        guard !settled else { return }
        stability.record(text, at: ProcessInfo.processInfo.systemUptime)
        guard text != latestTranscript else { return }
        latestTranscript = text
        plan.partial(text)
        dictation.updateClickPrediction(plan.clickCandidate)
        if needsLabels { onPlanCandidate?() }
        onHeard?(text)
        if finalization != nil { scheduleSettlement(afterRelease: false) }
    }

    private func scheduleSettlement(afterRelease: Bool) {
        settlement?.cancel()
        // The recognizer's own timeout bounds this wait. A partial may answer a question,
        // but cancelling recognition here forfeits confirmation for a prepared action.
        guard !settled, !latestTranscript.isEmpty, !plan.hasCandidate else { return }
        let delay = Duration.seconds(stability.settleDelay(afterRelease: afterRelease, now: ProcessInfo.processInfo.systemUptime))
        settlement = Task { @MainActor [weak self] in
            do { try await Task.sleep(for: delay) } catch { return }
            guard let self, !Task.isCancelled, !self.settled else { return }
            PerfMark.mark("talk.stt.partial_settled")
            self.dictation.cancel()
            self.finish(transcript: self.latestTranscript, confirmed: false)
        }
    }

    func cancel() {
        permissionRequest = nil
        plan = SpeechPlanPreparation()
        dictation.cancel()
        finish(transcript: nil, confirmed: false)
    }

    private func finish(transcript: String?, confirmed: Bool = false) {
        guard !settled else { return }
        settled = true
        settlement?.cancel()
        settlement = nil
        recording = false
        guard let transcript, !transcript.isEmpty else {
            latestTranscript = ""
            latestWords = []
            plan = SpeechPlanPreparation()
            finalization?.resume()
            finalization = nil
            return
        }
        latestTranscript = transcript
        plan.end(transcript, confirmed: confirmed)
        finalization?.resume()
        finalization = nil
    }
}

@MainActor
final class SharedTalkOutput: TalkSpeechOutput {
    private let voice: VoiceController

    init(voice: VoiceController) { self.voice = voice }

    var isSpeaking: Bool { voice.isSpeaking }

    func speak(_ sentence: String) {
        SpeechTrace.current?.first("speech.requested")
        voice.enqueueSpeech(sentence)
    }

    func shutUp() { voice.shutUp() }

    func prewarm() { voice.prewarmSpeech() }

    func waitUntilFinished(limit: Duration) async { await voice.waitUntilSpeechFinished(limit: limit) }
}

#if DEBUG
enum TalkLabInput {
    @MainActor
    static func makeInput(arguments: [String]) -> (any TalkSpeechInput)? {
        if let index = arguments.firstIndex(of: "--perry-talk-audio"),
           arguments.indices.contains(index + 1) {
            return WAVSpeechInput(url: URL(fileURLWithPath: arguments[index + 1]))
        }
        if let index = arguments.firstIndex(of: "--perry-talk-script"),
           arguments.indices.contains(index + 1) {
            return ScriptedSpeechInput(transcript: arguments[index + 1])
        }
        return nil
    }
}

@MainActor
final class ScriptedSpeechInput: TalkSpeechInput {
    private let transcript: String
    private var words: [SpokenWord] = [], heard = "", speaking: Task<Void, Never>?
    var onHeard: ((String) -> Void)?
    let allowsSpeechPlan = true

    init(transcript: String) { self.transcript = transcript }

    func start() async throws {
        var t: TimeInterval = 0
        words = transcript.split(separator: " ").map { part in
            defer { t += 0.4 }
            return SpokenWord(text: String(part), start: t, duration: 0.35)
        }
        // At the pace people talk, and heard as late as the recognizer hears it.
        speaking = Task { [weak self] in
            for word in self?.words ?? [] {
                guard (try? await Task.sleep(for: .milliseconds(350))) != nil, let self else { return }
                heard += (heard.isEmpty ? "" : " ") + word.text
                onHeard?(heard)
            }
        }
    }

    func finalize() async -> (transcript: String, words: [SpokenWord]) {
        speaking?.cancel()
        return (transcript, words)
    }

    func cancel() { speaking?.cancel() }
}

@MainActor
final class WAVSpeechInput: TalkSpeechInput {
    private let url: URL
    private var task: SFSpeechRecognitionTask?
    private var transcript = ""
    private var words: [SpokenWord] = []
    private var settled = false
    private var finalization: CheckedContinuation<Void, Never>?

    init(url: URL) { self.url = url }

    func start() async throws {
        guard await DictationController.ensurePermission() else {
            throw DictationController.DictationError.permissionDenied
        }
        guard let recognizer = SFSpeechRecognizer() else {
            throw DictationController.DictationError.unavailable
        }
        let request = SFSpeechURLRecognitionRequest(url: url)
        request.requiresOnDeviceRecognition = true
        task = recognizer.recognitionTask(with: request) { [weak self] result, error in
            Task { @MainActor in
                guard let self, !self.settled else { return }
                if let result {
                    self.transcript = result.bestTranscription.formattedString
                    self.words = result.bestTranscription.segments.map {
                        SpokenWord(text: $0.substring, start: $0.timestamp, duration: $0.duration)
                    }
                    if result.isFinal { self.settle() }
                }
                if error != nil { self.settle() }
            }
        }
    }

    func finalize() async -> (transcript: String, words: [SpokenWord]) {
        if !settled {
            await withCheckedContinuation { finalization = $0 }
        }
        return (transcript, words)
    }

    func cancel() {
        task?.cancel()
        settle()
    }

    private func settle() {
        guard !settled else { return }
        settled = true
        finalization?.resume()
        finalization = nil
    }
}
#endif
