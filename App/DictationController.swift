import AVFoundation
import CoreAudio
import Speech
import PerryBrain
import PerryCore

final class DictationController {
    private let onTranscript: (String) -> Void
    private let onUnconfirmed: (String) -> Void
    private let onPartial: (String) -> Void
    private let onLevel: (TimeInterval, Double) -> Void
    private let onFailure: (Error) -> Void
    private let onFallback: () -> Void
    private let onLanguageDetected: (String?) -> Void
    private let onWords: ([SpokenWord]) -> Void
    private let mic = MicCapture()
    private var recognizer: SFSpeechRecognizer?
    private var recognizerLanguage: DictationLanguageMode?
    private var analyzerTarget: AnalyzerTarget?
    private var fallbackAttempted = false
    private var customWords: [String] = []
    private var inputDeviceID: AudioDeviceID?
    private let audioBufferLock = NSLock()
    private var bufferedAudio: [AVAudioPCMBuffer] = []
    private var bufferedFrameCount = 0
    private var receivedAudioFrames = 0
    private var replayIntact = true
    static let maximumOverlapSeconds = 6.0
    private var releaseIndex: Int?
    private var prediction = ClickPrediction()
    private var pause = SpeechPause()
    private var level = SpeechLevel()
    private var pendingFinal: DictationRecognitionEvent?
    private let maximumBufferedFrames = 30 * 48_000
    private var finishCancellationWorkItem: DispatchWorkItem?
    private var awaitingClick: (final: String, checked: String, generation: Int, stream: StreamingSpeech)?
    private var latestPartial: String?
    private var partialWords: [SpokenWord] = []
    var finalizationTimeout: TimeInterval = 2.5
    var session: RecognitionSession?
    var languageMode: DictationLanguageMode = .automatic
    var allowsDeviceFallback = true
    var fastResults = false
    var onStreamed: ((String) -> Void)?
    var recognitionGate = DictationRecognitionGate()
    var isRunning: Bool { mic.isRunning }
    var inputLatency: TimeInterval { mic.inputLatency }
    var firstBufferNS: UInt64? { mic.firstBufferNS }
    var isPausing: Bool { audioBufferLock.withLock { pause.isOn } }
    let pauses = SurfaceChanges()

    init(
        onTranscript: @escaping (String) -> Void,
        onUnconfirmed: ((String) -> Void)? = nil,
        onPartial: @escaping (String) -> Void = { _ in },
        onLevel: @escaping (TimeInterval, Double) -> Void = { _, _ in },
        onFailure: @escaping (Error) -> Void = { _ in },
        onFallback: @escaping () -> Void = {},
        onLanguageDetected: @escaping (String?) -> Void = { _ in },
        onWords: @escaping ([SpokenWord]) -> Void = { _ in }
    ) {
        self.onTranscript = onTranscript
        self.onUnconfirmed = onUnconfirmed ?? onTranscript
        self.onPartial = onPartial
        self.onLevel = onLevel
        self.onFailure = onFailure
        self.onFallback = onFallback
        self.onLanguageDetected = onLanguageDetected
        self.onWords = onWords
        recognizer = Self.makeRecognizer(for: .automatic)
        recognizerLanguage = .automatic
        prepareAnalyzer()
    }

    func configure(_ preferences: DictationPreferences) {
        guard !isRunning else { return }
        languageMode = preferences.language
        customWords = preferences.customWords
        inputDeviceID = preferences.inputDeviceID.map { AudioDeviceID($0) }
        guard recognizer == nil || recognizerLanguage != preferences.language else {
            if analyzerTarget == nil { prepareAnalyzer() }
            return
        }
        recognizer = Self.makeRecognizer(for: preferences.language)
        recognizerLanguage = preferences.language
        prepareAnalyzer()
    }

    private func prepareAnalyzer() {
        guard #available(macOS 26, *), let locale = recognizer?.locale else {
            analyzerTarget = nil
            return
        }
        analyzerTarget = AnalyzerTarget.cached(for: locale)
        guard analyzerTarget == nil, SFSpeechRecognizer.authorizationStatus() == .authorized else { return }
        Task { @MainActor [weak self] in
            guard let target = await AnalyzerRecognitionSession.readyTarget(for: locale),
                  let self, self.recognizer?.locale == locale else { return }
            self.analyzerTarget = target
        }
    }

    static func availableInputDevices() -> [DictationInputDevice] {
        MicrophoneDeviceSelector.inputDevices().map { deviceID in
            let name = MicrophoneDeviceSelector.name(for: deviceID)
            return DictationInputDevice(
                id: deviceID,
                name: name.isEmpty ? "Unknown microphone" : name,
                isBuiltIn: MicrophoneDeviceSelector.isBuiltIn(name: name)
            )
        }
    }

    func activeInputDeviceName() -> String {
        let resolved = inputDeviceID ?? MicrophoneDeviceSelector.preferredDeviceID()
        guard let resolved else { return "microphone" }
        let name = MicrophoneDeviceSelector.name(for: resolved)
        return name.isEmpty ? "microphone" : name
    }

    private static let supportedLocales = SFSpeechRecognizer.supportedLocales()

    private static let supportedIdentifiers = supportedLocales
        .map(\.identifier)
        .sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }

    static func supportedLanguageIdentifiers() -> [String] { supportedIdentifiers }

    static func languageName(for identifier: String) -> String {
        Locale(identifier: identifier).localizedString(forIdentifier: identifier) ?? identifier
    }

    static func requestPermission() async -> Bool {
        let micGranted = await AVCaptureDevice.requestAccess(for: .audio)
        guard micGranted else { return false }
        return await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: status == .authorized)
            }
        }
    }

    private(set) static var permissionGranted = false

    static func warmPermissionCache() {
        guard AVCaptureDevice.authorizationStatus(for: .audio) == .authorized,
              SFSpeechRecognizer.authorizationStatus() == .authorized else { return }
        permissionGranted = true
    }

    static func ensurePermission() async -> Bool {
        if permissionGranted { return true }
        let granted = await requestPermission()
        if granted { permissionGranted = true }
        return granted
    }

    func start() throws {
        guard !isRunning else { return }
        abortRecognition()
        _ = recognitionGate.advance()
        fallbackAttempted = false
        guard analyzerTarget != nil || recognizer?.supportsOnDeviceRecognition == true else {
            throw DictationError.onDeviceUnavailable
        }
        do {
            try startCapture(deviceID: inputDeviceID)
        } catch {
            abortRecognition()
            if case DictationError.permissionDenied = error { throw error }
            guard allowsDeviceFallback, let fallback = MicrophoneDeviceSelector.preferredDeviceID() else { throw error }
            fallbackAttempted = true
            do {
                try startCapture(deviceID: fallback)
                onFallback()
            } catch {
                abortRecognition()
                throw error
            }
        }
    }

    /// Readies the microphone route and converter before capture is requested. It never captures.
    func prepare() {
        guard !isRunning, session == nil else { return }
        mic.prepareInBackground(deviceID: inputDeviceID)
    }

    func updateClickPrediction(_ candidate: String?) {
        guard #available(macOS 26, *), recognitionGate.inputOpen, !fallbackAttempted,
              let stream = (session as? AnalyzerRecognitionSession)?.streaming else { return }
        let dropped = audioBufferLock.withLock {
            guard releaseIndex == nil, !prediction.invalidated else { return false }
            prediction.partial(candidate)
            return prediction.invalidated
        }
        if dropped {
            stream.cancel()
            PerfMark.mark("speech.stream.invalidate")
        }
    }

    /// Decode while the microphone drains. Hold the final until finish() checks every later buffer.
    @discardableResult
    func beginRelease() -> Bool {
        guard #available(macOS 26, *), fastResults, !fallbackAttempted, recognitionGate.inputOpen,
              let analyzer = session as? AnalyzerRecognitionSession else { return false }
        let started = audioBufferLock.withLock {
            guard releaseIndex == nil, replayIntact, let first = bufferedAudio.first,
                  first.format.channelCount == 1, first.floatChannelData != nil,
                  Double(bufferedFrameCount) <= first.format.sampleRate * Self.maximumOverlapSeconds else { return false }
            releaseIndex = bufferedAudio.count
            return true
        }
        if started {
            PerfMark.mark("talk.stt.overlap")
            analyzer.endAudio()
        }
        return started
    }

    var onDrainingFinal: (() -> Void)?

    /// Only finish() may deliver this text, after checking the rest of the microphone buffers.
    var drainingTranscript: String? {
        guard recognitionGate.inputOpen, !fallbackAttempted,
              case .transcript(let text, isFinal: true, _)? = pendingFinal, !text.isEmpty,
              audioBufferLock.withLock({ releaseIndex != nil && replayIntact }) else { return nil }
        return text
    }

    var drainingStream: StreamingSpeech? {
        guard #available(macOS 26, *), recognitionGate.inputOpen, !fallbackAttempted,
              audioBufferLock.withLock({ releaseIndex != nil && replayIntact && !prediction.invalidated })
        else { return nil }
        return (session as? AnalyzerRecognitionSession)?.streaming
    }

    func agreesWithDrainingStream(_ stream: StreamingSpeech, final: String, candidate: String) -> Bool {
        guard drainingStream === stream, latestPartial == candidate, pendingFinal == nil else { return false }
        return StreamingSpeech.confirmedText(final, matching: candidate) != nil
    }

    func finish() { finish(onReplay: {}) }

    func finish(checkedPartial: String? = nil, interruptOnResumption: Bool = false, onReplay: () -> Void) {
        recognitionGate.finishInput()
        guard isRunning || session != nil else { return }
        mic.stop()
        if let index = audioBufferLock.withLock({ () -> Int? in
            defer { releaseIndex = nil }
            return releaseIndex
        }) {
            let result = pendingFinal
            pendingFinal = nil
            guard let replay = bufferedAudioSnapshot(), index > 0, index <= replay.count else {
                abortRecognition()
                onFailure(DictationError.unavailable)
                return
            }
            let quiet = audioBufferLock.withLock { level.quiet }
            let resumed = replay[index...].firstIndex {
                $0.format != replay[0].format || !(MicCapture.rms($0) <= quiet)
            }
            if interruptOnResumption, let resumed,
               Self.interrupted(replay[index...], at: resumed, quiet: quiet) {
                PerfMark.mark("talk.stt.interrupted")
                abortRecognition()
                onFailure(DictationError.unavailable)
            } else if index >= replay.count || resumed != nil {
                onReplay()
                replayAfterRelease(replay)
            } else if let result {
                handleRecognition(result, generation: recognitionGate.generation)
            } else {
                scheduleFinalizationTimeout()
                if #available(macOS 26, *), let checkedPartial, !prediction.invalidated,
                   let stream = (session as? AnalyzerRecognitionSession)?.streaming {
                    acceptStreamWhenReady(stream, checkedPartial: checkedPartial, generation: recognitionGate.generation)
                }
            }
            return
        }
        session?.endAudio()
        scheduleFinalizationTimeout()
        if #available(macOS 26, *), let checkedPartial, prediction.flushed != nil,
           replayIntact, !prediction.invalidated, !fallbackAttempted,
           let stream = (session as? AnalyzerRecognitionSession)?.streaming {
            acceptStreamWhenReady(stream, checkedPartial: checkedPartial, generation: recognitionGate.generation)
        }
    }

    /// A correction can start on the very first tap after release. Replaying a clipped word
    /// can make the recognizer confirm the original command as if the user never took it back.
    private static func interrupted(_ tail: ArraySlice<AVAudioPCMBuffer>, at onset: Int, quiet: Double) -> Bool {
        let format = tail[onset].format
        let minimum = Int((format.sampleRate * 0.012).rounded(.up))
        if tail[..<onset].reduce(0, { $0 + Int($1.frameLength) }) >= minimum { return true }
        var trailing = 0
        for buffer in tail[onset...].reversed() {
            guard buffer.format == format, MicCapture.rms(buffer) <= quiet else { return true }
            trailing += Int(buffer.frameLength)
            if trailing >= minimum { return false }
        }
        return true
    }

    @available(macOS 26, *)
    private func acceptStreamWhenReady(_ stream: StreamingSpeech, checkedPartial: String, generation: Int) {
        Task { @MainActor [weak self] in
            guard let final = await stream.final(), let self else { return }
            matchStream(final, checked: checkedPartial, generation: generation, stream: stream)
        }
    }

    @available(macOS 26, *)
    private func matchStream(_ final: String, checked: String, generation: Int, stream: StreamingSpeech) {
        guard recognitionGate.accepts(generation), !recognitionGate.inputOpen,
              let analyzer = session as? AnalyzerRecognitionSession, analyzer.streaming === stream,
              let latestPartial, latestPartial == checked || VerifiedPlanCompiler.completesSpokenClick(checked, with: latestPartial)
        else { return }
        guard let text = StreamingSpeech.confirmedText(final, matching: latestPartial) else {
            // The full streaming result can precede Apple's last word. Only wait for an extension of the expected label.
            if VerifiedPlanCompiler.completesSpokenClick(latestPartial.lowercased(), with: final.lowercased()) {
                awaitingClick = (final, checked, generation, stream)
            }
            return
        }
        PerfMark.mark("speech.stream.accepted")
        analyzer.cancel()
        handleRecognition(.transcript(text, isFinal: true, words: partialWords), generation: generation)
    }

    private func replayAfterRelease(_ replay: [AVAudioPCMBuffer]) {
        PerfMark.mark("talk.stt.release_replay")
        let generation = recognitionGate.advance()
        recognitionGate.finishInput()
        session?.cancel()
        latestPartial = nil
        do {
            let next = try makeSession(inputFormat: replay.first?.format) { [weak self] event in
                self?.handleRecognition(event, generation: generation)
            }
            session = next
            for buffer in replay { next.append(buffer, owned: true) }
            next.endAudio()
            scheduleFinalizationTimeout()
        } catch {
            abortRecognition()
            onFailure(error)
        }
    }

    func cancel() {
        abortRecognition()
    }

#if DEBUG
    func simulateInputFailure() {
        if isRunning {
            recoverFromInputFailure()
        } else {
            onFallback()
            onFailure(DictationError.unavailable)
        }
    }
#endif

    private func scheduleFinalizationTimeout() {
        let generation = recognitionGate.generation
        let heardAudio = latestPartial != nil || audioBufferLock.withLock { receivedAudioFrames > 0 }
        let delay = heardAudio ? finalizationTimeout : min(finalizationTimeout, Self.missingAudioTimeout)
        finishCancellationWorkItem?.cancel()
        let workItem = DispatchWorkItem { [weak self] in
            guard let self, self.recognitionGate.generation == generation else { return }
            PerfMark.mark(self.latestPartial == nil ? "speech.timeout.empty" : "speech.timeout.partial")
            if let partial = self.latestPartial {
                self.deliverTranscript(partial, generation: generation, confirmed: false)
            } else {
                self.abortRecognition()
                self.onFailure(DictationError.unavailable)
            }
        }
        finishCancellationWorkItem = workItem
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: workItem)
    }

    private static let missingAudioTimeout: TimeInterval = 0.25

    private func startCapture(deviceID: AudioDeviceID?) throws {
        let generation = recognitionGate.generation
        let inputFormat = try? mic.prepare(deviceID: deviceID)
        let recognitionSession = try makeSession(inputFormat: inputFormat) { [weak self] event in
            self?.handleRecognition(event, generation: generation)
        }
        do {
            let canOverlap = fastResults && inputFormat?.channelCount == 1 && inputFormat?.commonFormat == .pcmFormatFloat32
            let keepsReplay = languageMode == .automatic || canOverlap
            let frames = canOverlap ? MicCapture.speechTapFrames : MicCapture.defaultTapFrames
            try mic.start(deviceID: deviceID, frames: frames) { [weak self] buffer, when in
                self?.consume(buffer, at: AVAudioTime.seconds(forHostTime: when.hostTime),
                              session: recognitionSession, keepsReplay: keepsReplay)
            }
        } catch {
            recognitionSession.cancel()
            throw error
        }
        session = recognitionSession
    }

    private func consume(_ buffer: AVAudioPCMBuffer, at time: TimeInterval, session: RecognitionSession, keepsReplay: Bool) {
        let rms = MicCapture.rms(buffer)
        let paused = audioBufferLock.withLock {
            if buffer.frameLength > 0 { receivedAudioFrames += Int(buffer.frameLength) }
            level.record(time: time, rms: rms)
            return pause.record(time: time, rms: rms)
        }
        if paused { pauses.signal() }
        if keepsReplay && buffer.frameLength > 0 {
            audioBufferLock.withLock {
                let owned = replayIntact ? MicCapture.copy(buffer) : nil
                if replayIntact { retainAudio(owned) }
                if releaseIndex == nil { session.append(owned ?? buffer, owned: owned != nil) }
                if #available(macOS 26, *), !prediction.invalidated, releaseIndex == nil,
                   let stream = (session as? AnalyzerRecognitionSession)?.streaming {
                    if paused { stream.pause() }
                    let sameFormat = replayIntact && buffer.format.channelCount == 1 && buffer.floatChannelData != nil
                        && bufferedAudio.first?.format == buffer.format
                    if prediction.shouldFlush(time: time, rms: sameFormat ? rms : .nan) {
                        stream.finish()
                        PerfMark.mark("speech.stream.predict")
                    } else if prediction.invalidated {
                        stream.cancel()
                        PerfMark.mark("speech.stream.invalidate")
                    }
                }
            }
        } else {
            session.append(buffer, owned: false)
        }
        onLevel(time, rms)
    }

#if DEBUG
    func startReplay(target: AnalyzerTarget) throws {
        cancel()
        languageMode = .fixed(identifier: "en-US")
        analyzerTarget = target
        let generation = recognitionGate.advance()
        session = try makeSession(inputFormat: nil) { [weak self] event in
            self?.handleRecognition(event, generation: generation)
        }
    }

    func appendReplay(_ buffer: AVAudioPCMBuffer, at time: TimeInterval) {
        guard recognitionGate.inputOpen, let session else { return }
        consume(buffer, at: time, session: session, keepsReplay: true)
    }
#endif

    private func makeSession(inputFormat: AVAudioFormat?, onEvent: @escaping (DictationRecognitionEvent) -> Void) throws -> RecognitionSession {
        if #available(macOS 26, *), let analyzerTarget {
            PerfMark.mark("speech.analyzer.start")
            return AnalyzerRecognitionSession(target: analyzerTarget, words: customWords, inputFormat: inputFormat, fastResults: fastResults, onEvent: onEvent)
        }
        guard let recognizer, recognizer.isAvailable else {
            throw DictationError.unavailable
        }
        return SystemRecognitionSession(
            recognizer: recognizer,
            request: try Self.makeOnDeviceRequest(supported: recognizer.supportsOnDeviceRecognition, customWords: customWords),
            onEvent: onEvent
        )
    }

    private func recoverFromInputFailure() {
        guard recognitionGate.inputOpen, !fallbackAttempted, allowsDeviceFallback else {
            abortRecognition()
            onFailure(DictationError.unavailable)
            return
        }
        abortRecognition()
        _ = recognitionGate.advance()
        guard let fallback = MicrophoneDeviceSelector.preferredDeviceID() else {
            abortRecognition()
            onFailure(DictationError.deviceUnavailable)
            return
        }
        fallbackAttempted = true
        do {
            try startCapture(deviceID: fallback)
            onFallback()
        } catch {
            onFailure(error)
            abortRecognition()
        }
    }

    func handleRecognition(_ event: DictationRecognitionEvent, generation: Int, reroutedTo: String? = nil) {
        guard recognitionGate.accepts(generation) else { return }
        if releaseIndex != nil {
            switch event {
            case .transcript(_, isFinal: false, _), .streamed: break
            case .transcript(_, isFinal: true, _), .failure:
                if pendingFinal == nil {
                    pendingFinal = event
                    onDrainingFinal?()
                }
                return
            }
        }
        switch event {
        case .streamed(let text): onStreamed?(text)
        case .transcript(let transcript, isFinal: true, let words):
            onWords(words)
            guard !transcript.isEmpty else {
                abortRecognition()
                onFailure(DictationError.unavailable)
                return
            }
            let detected = reroutedTo ?? (languageMode == .automatic
                ? SpeechLanguageDetector.localeIdentifier(
                    for: transcript,
                    supportedIdentifiers: Self.supportedLanguageIdentifiers()
                )
                : nil)
            onLanguageDetected(detected)
            if reroutedTo == nil, let detected, shouldReroute(to: detected, transcript: transcript) {
                do {
                    try rerouteRecognition(to: detected)
                } catch {
                    abortRecognition()
                    onFailure(error)
                }
                return
            }
            let confirmed = !recognitionGate.inputOpen && !fallbackAttempted && reroutedTo == nil
            if #available(macOS 26, *), session is AnalyzerRecognitionSession {
                session = nil
            }
            deliverTranscript(transcript, generation: generation, confirmed: confirmed)
        case .transcript(let transcript, isFinal: false, let words):
            onWords(words)
            if !transcript.isEmpty {
                latestPartial = transcript
                partialWords = words
                onPartial(transcript)
                if #available(macOS 26, *), let match = awaitingClick {
                    awaitingClick = nil
                    matchStream(match.final, checked: match.checked, generation: match.generation, stream: match.stream)
                }
            }
        case .failure(let error):
            if reroutedTo == nil {
                recoverFromInputFailure()
            } else {
                abortRecognition()
                onFailure(error)
            }
        }
    }

    private func shouldReroute(to detectedIdentifier: String, transcript: String) -> Bool {
        guard let activeLocale = recognizer?.locale.language.languageCode,
              let detectedLanguage = Locale(identifier: detectedIdentifier).language.languageCode,
              activeLocale.identifier.caseInsensitiveCompare(detectedLanguage.identifier) != .orderedSame else { return false }
        return SpeechLanguageDetector.warrantsReplay(
            transcript: transcript,
            activeLanguageCode: activeLocale.identifier,
            detectedLanguageCode: detectedLanguage.identifier
        )
    }

    private func rerouteRecognition(to identifier: String) throws {
        guard let locale = Self.supportedLocales.first(where: {
            $0.identifier.caseInsensitiveCompare(identifier) == .orderedSame
                || $0.language.languageCode?.identifier.caseInsensitiveCompare(Locale(identifier: identifier).language.languageCode?.identifier ?? "") == .orderedSame
        }),
        let nextRecognizer = SFSpeechRecognizer(locale: locale),
        nextRecognizer.isAvailable else { throw DictationError.unavailable }
        let nextRequest = try Self.makeOnDeviceRequest(
            supported: nextRecognizer.supportsOnDeviceRecognition,
            customWords: customWords
        )
        guard let replay = bufferedAudioSnapshot(), !replay.isEmpty else { throw DictationError.unavailable }

        session?.cancel()
        latestPartial = nil
        recognizer = nextRecognizer
        recognizerLanguage = nil
        prepareAnalyzer()
        let generation = recognitionGate.advance()
        recognitionGate.finishInput()
        let nextSession = SystemRecognitionSession(recognizer: nextRecognizer, request: nextRequest) { [weak self] event in
            self?.handleRecognition(event, generation: generation, reroutedTo: identifier)
        }
        session = nextSession
        for buffer in replay {
            nextSession.append(buffer, owned: true)
        }
        nextSession.endAudio()
        scheduleFinalizationTimeout()
    }

    private func deliverTranscript(_ transcript: String, generation: Int, confirmed: Bool) {
        guard recognitionGate.claim(generation) else { return }
        finishCancellationWorkItem?.cancel()
        finishCancellationWorkItem = nil
        (confirmed ? onTranscript : onUnconfirmed)(transcript)
        abortRecognition()
    }

    private func abortRecognition() {
        recognitionGate.invalidate()
        awaitingClick = nil
        finishCancellationWorkItem?.cancel()
        finishCancellationWorkItem = nil
        mic.stop()
        session?.cancel()
        session = nil
        latestPartial = nil
        partialWords = []
        clearAudioBuffer()
    }

    private func retainAudio(_ buffer: AVAudioPCMBuffer?) {
        guard let buffer,
              bufferedFrameCount + Int(buffer.frameLength) <= maximumBufferedFrames,
              languageMode == .automatic || releaseIndex != nil ||
                Double(bufferedFrameCount) <= buffer.format.sampleRate * Self.maximumOverlapSeconds else {
            replayIntact = false
            bufferedAudio.removeAll()
            return
        }
        bufferedAudio.append(buffer)
        bufferedFrameCount += Int(buffer.frameLength)
    }

    private func bufferedAudioSnapshot() -> [AVAudioPCMBuffer]? {
        audioBufferLock.lock()
        defer { audioBufferLock.unlock() }
        return replayIntact ? bufferedAudio : nil
    }

    private func clearAudioBuffer() {
        audioBufferLock.lock()
        bufferedAudio.removeAll(keepingCapacity: true)
        bufferedFrameCount = 0
        receivedAudioFrames = 0
        prediction = ClickPrediction()
        pause = SpeechPause()
        level = SpeechLevel()
        releaseIndex = nil
        pendingFinal = nil
        replayIntact = true
        audioBufferLock.unlock()
    }

    static func makeOnDeviceRequest(
        supported: Bool,
        customWords: [String]
    ) throws -> SFSpeechAudioBufferRecognitionRequest {
        guard supported else { throw DictationError.onDeviceUnavailable }
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        request.addsPunctuation = true
        request.contextualStrings = customWords
        return request
    }

    enum DictationError: LocalizedError {
        case unavailable
        case permissionDenied
        case deviceUnavailable
        case onDeviceUnavailable

        var errorDescription: String? {
            switch self {
            case .permissionDenied:
                "I need microphone and speech recognition access to hear you."
            case .unavailable:
                "Speech recognition isn’t available. Type your message instead."
            case .deviceUnavailable:
                "That microphone isn’t available. Choose another one in Settings > Voice."
            case .onDeviceUnavailable:
                "Speech recognition on this Mac doesn’t support this language. Choose another language or type your message."
            }
        }
    }

    private static func makeRecognizer(for language: DictationLanguageMode) -> SFSpeechRecognizer? {
        let supported = supportedLocales
        switch language {
        case .fixed(let identifier):
            guard let locale = supported.first(where: { $0.identifier.caseInsensitiveCompare(identifier) == .orderedSame }) else {
                return nil
            }
            return SFSpeechRecognizer(locale: locale)
        case .automatic:
            let preferred = Locale.preferredLanguages + [Locale.current.identifier, "en-US"]
            for identifier in preferred {
                if let locale = supported.first(where: { $0.identifier.caseInsensitiveCompare(identifier) == .orderedSame }) {
                    return SFSpeechRecognizer(locale: locale)
                }
                if let languageCode = Locale(identifier: identifier).language.languageCode,
                   let locale = supported.first(where: { $0.language.languageCode == languageCode }) {
                    return SFSpeechRecognizer(locale: locale)
                }
            }
            guard let locale = supported.first else { return nil }
            return SFSpeechRecognizer(locale: locale)
        }
    }
}
