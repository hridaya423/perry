import AppKit
import ApplicationServices
import AVFoundation
import os
import Speech
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay

final class PronunciationCache: @unchecked Sendable {
    private struct Stamp: Equatable {
        let fileNumber: NSNumber?
        let modified: Date?
        let size: Int?
    }

    private let lock = NSLock()
    private var directory: URL?
    private var stamp: Stamp?
    private var cached: [Pronunciation] = []
    private var rules: PronunciationRules?

    func entries(in directory: URL?) -> [Pronunciation] {
        guard let directory else { return [] }
        return lock.withLock {
            refresh(in: directory)
            return cached
        }
    }

    func respell(_ text: String, in directory: URL?) -> String {
        guard let directory else { return text }
        let snapshot = lock.withLock {
            refresh(in: directory)
            if let rules { return rules }
            let compiled = PronunciationRules(cached)
            rules = compiled
            return compiled
        }
        return snapshot.respell(text)
    }

    private func refresh(in directory: URL) {
        let attributes = try? FileManager.default.attributesOfItem(
            atPath: directory.appendingPathComponent("pronunciations.json").path
        )
        let current = Stamp(
            fileNumber: attributes?[.systemFileNumber] as? NSNumber,
            modified: attributes?[.modificationDate] as? Date,
            size: (attributes?[.size] as? NSNumber)?.intValue
        )
        if self.directory == directory, stamp == current { return }
        rules = nil
        cached = PronunciationStore(directory: directory).entries()
        self.directory = directory
        stamp = current
    }
}

extension Notification.Name {
    static let perryVoicesLoaded = Notification.Name("perry.voicesLoaded")
}

extension VoiceController {
    private static let pronunciations = PronunciationCache()

    private static var allVoicesCache: [AVSpeechSynthesisVoice]?
    private static var voiceCache: [String: AVSpeechSynthesisVoice?] = [:]
    private static var catalogGeneration = 0
    private static var catalogWarming = false
    private static let voiceCacheInvalidation: NSObjectProtocol = NotificationCenter.default.addObserver(
        forName: AVSpeechSynthesizer.availableVoicesDidChangeNotification, object: nil, queue: .main
    ) { _ in
        MainActor.assumeIsolated {
            clearVoiceCaches()
            warmVoiceCatalog()
        }
    }

    static func clearVoiceCaches() {
        catalogGeneration += 1
        allVoicesCache = nil
        voiceCache.removeAll()
    }

    static func warmVoiceCatalog() {
        _ = voiceCacheInvalidation
        guard allVoicesCache == nil, !catalogWarming else { return }
        catalogWarming = true
        let generation = catalogGeneration
        DispatchQueue.global(qos: .utility).async {
            let voices = AVSpeechSynthesisVoice.speechVoices()
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    catalogWarming = false
                    guard generation == catalogGeneration else { return warmVoiceCatalog() }
                    if allVoicesCache == nil {
                        allVoicesCache = voices
                        voiceCache.removeAll()
                    }
                    NotificationCenter.default.post(name: .perryVoicesLoaded, object: nil)
                }
            }
        }
    }

    static var voicesAreLoaded: Bool { allVoicesCache != nil }

    static func availableSpeechVoices() -> [AVSpeechSynthesisVoice] {
        _ = voiceCacheInvalidation
        if let cached = allVoicesCache { return cached }
        // macOS can take a minute to answer on a new Mac, and this runs on the main thread.
        if catalogWarming { return [] }
        let voices = AVSpeechSynthesisVoice.speechVoices()
        allVoicesCache = voices
        return voices
    }

    static func speakingVoice(for languageIdentifier: String? = nil) -> AVSpeechSynthesisVoice? {
        _ = voiceCacheInvalidation
        let preferences = currentSpeechPreferences()
        let key = "\(preferences.voiceIdentifier ?? "")\u{1F}\(languageIdentifier ?? "")"
        if let cached = voiceCache[key] { return cached }
        let resolved = resolveSpeakingVoice(for: languageIdentifier, preferences: preferences)
        voiceCache[key] = resolved
        return resolved
    }

    private static func resolveSpeakingVoice(for languageIdentifier: String?, preferences: SpeechPreferences) -> AVSpeechSynthesisVoice? {
        let natural = naturalVoices()
        if let identifier = preferences.voiceIdentifier,
           let selected = natural.first(where: { $0.identifier == identifier }) {
            return selected
        }
        let languageCode = languageIdentifier.flatMap { Locale(identifier: $0).language.languageCode?.identifier }
        return recommendedSpeechVoices(from: natural, languageCode: languageCode ?? "en", limit: 1).first
    }

    static var speakingVoice: AVSpeechSynthesisVoice? {
        speakingVoice(for: nil)
    }

    static func isNaturalVoice(_ voice: AVSpeechSynthesisVoice) -> Bool {
        isNatural(identifier: voice.identifier, quality: voice.quality)
    }

    static func isNatural(identifier: String, quality: AVSpeechSynthesisVoiceQuality) -> Bool {
        let identifier = identifier.lowercased()
        return (quality == .premium || quality == .enhanced)
            && !identifier.contains("siri") && !identifier.contains("eloquence")
            && !identifier.contains("speech.synthesis") && !identifier.contains("compact")
    }

    static func naturalVoices(from voices: [AVSpeechSynthesisVoice]? = nil) -> [AVSpeechSynthesisVoice] {
        (voices ?? availableSpeechVoices()).filter(isNaturalVoice)
    }

    static func recommendedSpeechVoices(
        from voices: [AVSpeechSynthesisVoice]? = nil,
        languageCode: String = Locale.current.language.languageCode?.identifier ?? "en",
        limit: Int = 5
    ) -> [AVSpeechSynthesisVoice] {
        let region = Locale.current.region?.identifier
        let candidates: [(voice: AVSpeechSynthesisVoice, isLocal: Bool)] = naturalVoices(from: voices).compactMap { voice in
            let locale = Locale(identifier: voice.language)
            guard locale.language.languageCode?.identifier == languageCode else { return nil }
            return (voice, locale.region?.identifier == region)
        }
        let ranked = candidates.sorted { left, right in
            if left.voice.quality != right.voice.quality { return left.voice.quality.rawValue > right.voice.quality.rawValue }
            if left.isLocal != right.isLocal { return left.isLocal }
            return left.voice.name.localizedCaseInsensitiveCompare(right.voice.name) == .orderedAscending
        }
        var seenNames = Set<String>()
        return Array(ranked.lazy.map(\.voice).filter { seenNames.insert($0.name).inserted }.prefix(limit))
    }

    enum SpeechRoute {
        case system(AVSpeechSynthesisVoice)
        case neural(any NeuralVoice)
        case silent
    }

    static func speechRoute(for languageIdentifier: String? = nil, engine: SpeechEngineChoice = .current, voiceID: String? = nil,
                            defaults: UserDefaults = .standard) -> SpeechRoute {
        let rate = currentSpeechPreferences(defaults: defaults).rateMultiplier
        switch engine {
        case .cloud(let provider):
            if let key = provider.storedKey() {
                let voiceID = voiceID ?? defaults.string(forKey: provider.voicePreferenceKey) ?? provider.defaultVoice.id
                return .neural(CloudVoice(provider: provider, voiceID: voiceID, key: key, speed: rate))
            }
        case .kokoro:
            if var kokoro = KokoroVoice.installed(speed: rate) {
                if let voiceID { kokoro = KokoroVoice(voice: voiceID, speed: rate) }
                return .neural(kokoro)
            }
        case .system:
            break
        }
        return speakingVoice(for: languageIdentifier).map(SpeechRoute.system) ?? .silent
    }

    static func speechRouteKey(for languageIdentifier: String?, engine: SpeechEngineChoice = .current,
                               defaults: UserDefaults = .standard) -> String {
        let voice: String? = switch engine {
        case .cloud(let provider): defaults.string(forKey: provider.voicePreferenceKey)
        case .kokoro: PerryPreferences.kokoroVoice
        case .system: nil
        }
        return [
            engine.rawValue, voice ?? "", languageIdentifier ?? "",
            String(currentSpeechPreferences(defaults: defaults).rateMultiplier),
            String(VoiceService.keyEpoch), String(KokoroHelper.shared.crashed),
        ].joined(separator: "\u{1F}")
    }

    static func speechIsAudible() -> Bool {
        currentSpeechPreferences().outputEnabled
            && AudioRouteMonitor.defaultOutputAvailable()
            && !AudioRouteMonitor.defaultOutputMuted()
    }

    static func currentSpeechPreferences(defaults: UserDefaults = .standard) -> SpeechPreferences {
        let enabled = defaults.object(forKey: PerryPreferences.$speechOutputEnabled.key) as? Bool ?? true
        let rate = defaults.object(forKey: PerryPreferences.$speechRate.key) as? Double ?? 1
        return SpeechPreferences(
            outputEnabled: enabled,
            rateMultiplier: rate,
            voiceIdentifier: defaults.string(forKey: PerryPreferences.$speechVoiceIdentifier.key)
        )
    }

    func currentDictationPreferences() throws -> DictationPreferences {
        let language: DictationLanguageMode
        let dictationLanguageRaw = PerryPreferences.dictationLanguage
        if !dictationLanguageRaw.isEmpty, dictationLanguageRaw != "automatic" {
            language = .fixed(identifier: dictationLanguageRaw)
        } else {
            language = .automatic
        }
        let dictionary = try VoiceDictionaryStore(supportDirectory: supportDirectory()).entries()
        let inputDeviceID = PerryPreferences.dictationInputDeviceID.map { UInt32(truncatingIfNeeded: $0) }
        return DictationPreferences(
            language: language,
            customWords: Array(dictionary.keys) + Array(dictionary.values)
                + Self.pronunciations.entries(in: supportDirectory()).map(\.written),
            inputDeviceID: inputDeviceID
        )
    }

    static func saveSpeechPreferences(
        _ preferences: SpeechPreferences,
        defaults: UserDefaults = .standard
    ) {
        defaults.set(preferences.outputEnabled, forKey: PerryPreferences.$speechOutputEnabled.key)
        defaults.set(preferences.rateMultiplier, forKey: PerryPreferences.$speechRate.key)
        if let voiceIdentifier = preferences.voiceIdentifier {
            defaults.set(voiceIdentifier, forKey: PerryPreferences.$speechVoiceIdentifier.key)
        } else {
            defaults.removeObject(forKey: PerryPreferences.$speechVoiceIdentifier.key)
        }
    }

    func updateSpeechPreferences(_ preferences: SpeechPreferences) {
        Self.saveSpeechPreferences(preferences)
    }

    func updateDictationPreferences(_ preferences: DictationPreferences) {
        switch preferences.language {
        case .automatic:
            PerryPreferences.dictationLanguage = "automatic"
        case .fixed(let identifier):
            PerryPreferences.dictationLanguage = identifier
        }
        PerryPreferences.dictationInputDeviceID = preferences.inputDeviceID.map { Int($0) }
        dictation.configure(preferences)
    }

    func voiceDictionaryEntries() throws -> [String: String] {
        try VoiceDictionaryStore(supportDirectory: supportDirectory()).entries()
    }

    func saveVoiceDictionaryEntry(spoken: String, replacement: String) throws {
        try VoiceDictionaryStore(supportDirectory: supportDirectory()).set(spoken: spoken, replacement: replacement)
    }

    func removeVoiceDictionaryEntry(spoken: String) throws {
        try VoiceDictionaryStore(supportDirectory: supportDirectory()).remove(spoken: spoken)
    }

    static func speechRate(for multiplier: Double) -> Float {
        let clamped = min(max(multiplier, 0.5), 1.5)
        return Float(0.42 + ((clamped - 0.5) / 1.0) * 0.24)
    }

    var isSpeaking: Bool { !systemSpeech.isEmpty || synthesizer.isSpeaking || neuralSpeech.isSpeaking }

    func shutUp() {
        stopSpeech()
        currentSpeechText = nil
    }

    func stopSpeech() {
        systemSpeech.removeAll()
        synthesizer.stopSpeaking(at: .immediate)
        neuralSpeech.stop()
        speechStream = SpeechText.Stream()
    }

    func neuralSpeechFinished() {
        SpeechCompletionSignal.shared.fire()
        if !dictation.isRunning { overlayState.voiceState = .idle }
        overlayState.expireTaskBubble(after: 1.5)
    }

    /// Nothing is spoken, so no end of speech takes the words away.
    static func readingTime(_ text: String) -> TimeInterval { min(12, 2.5 + Double(text.count) * 0.06) }

    func enqueueSpeech(_ text: String) {
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return }
        let preferences = Self.currentSpeechPreferences()
        guard preferences.outputEnabled else { return }
        if overlayState.panelScreenFrame == nil { overlayState.taskBubbleText = cleaned }
        let outputAvailable = AudioRouteMonitor.defaultOutputAvailable()
        guard outputAvailable, !AudioRouteMonitor.defaultOutputMuted() else {
            currentSpeechText = nil
            overlayState.expireTaskBubble(after: Self.readingTime(cleaned))
            overlayState.voiceState = .idle
            hooks.setStatus(outputAvailable ? "Audio output is muted." : "No audio output is available.")
            return
        }
        if !isSpeaking { speechStream = SpeechText.Stream() }
        let routeKey = Self.speechRouteKey(for: lastDictationLanguageIdentifier)
        let route = neuralSpeech.activeVoice(forRouteKey: routeKey).map(SpeechRoute.neural)
            ?? Self.speechRoute(for: lastDictationLanguageIdentifier)
        play(cleaned, route: route, rate: preferences.rateMultiplier, routeKey: routeKey)
    }

    func prewarmSpeech() {
        guard Self.speechIsAudible() else { return }
        let routeKey = Self.speechRouteKey(for: lastDictationLanguageIdentifier)
        let route = neuralSpeech.activeVoice(forRouteKey: routeKey).map(SpeechRoute.neural)
            ?? Self.speechRoute(for: lastDictationLanguageIdentifier)
        switch route {
        case .neural(let voice):
            voice.prewarm()
            neuralSpeech.prewarm(voice: voice, routeKey: routeKey)
        case .system(let voice):
            prewarmSystemVoice(voice, rate: Self.currentSpeechPreferences().rateMultiplier)
        case .silent:
            return
        }
    }

    func prewarmSystemVoice(
        _ voice: AVSpeechSynthesisVoice, rate: Double = 1,
        onReady: (@Sendable () -> Void)? = nil
    ) {
        if isSpeaking || systemWarmth.isWarm(voiceID: voice.identifier) {
            onReady?()
            return
        }

        // A silent write on the playback synthesizer can interfere with queued speech and its delegate.
        // Transfer the prepared instance only after its final buffer and only if playback is still idle.
        let standby = AVSpeechSynthesizer()
        warmingSynthesizer = standby
        let voiceID = voice.identifier
        systemWarmth.record(voiceID: voiceID)
        let utterance = AVSpeechUtterance(string: "a")
        utterance.voice = voice
        utterance.rate = Self.speechRate(for: rate)
        utterance.volume = 0
        let token = ObjectIdentifier(standby)
        standby.write(utterance) { [weak self] buffer in
            guard (buffer as? AVAudioPCMBuffer)?.frameLength == 0 else { return }
            Task { @MainActor [weak self] in
                defer { onReady?() }
                guard let self, let ready = self.warmingSynthesizer, ObjectIdentifier(ready) == token else { return }
                self.warmingSynthesizer = nil
                guard !self.isSpeaking else { return }
                self.synthesizer.delegate = nil
                self.synthesizer = ready
                self.systemWarmth.record(voiceID: voiceID)
                ready.delegate = self
            }
        }
    }

    nonisolated static let maxClauseCharacters = 180
    nonisolated static let maxLeadingClauseCharacters = 90
    nonisolated static let minLeadingClauseCharacters = 40

    /// `leadingLimit` shortens only the opening chunk, because synthesis time grows with its length
    /// and nothing is playing yet to cover the wait.
    nonisolated static func neuralSpeechChunks(from text: String, leadingLimit: Int? = nil) -> [String] {
        var chunker = SentenceChunker()
        var chunks = chunker.feed(text)
        if let rest = chunker.finish() {
            chunks.append(rest)
        }
        var bounded = chunks.flatMap { boundedClauses($0, limit: maxClauseCharacters) }
        if let leadingLimit, let first = bounded.first, let split = leadingClause(of: first, limit: leadingLimit) {
            bounded.replaceSubrange(0..<1, with: [split.head, split.rest])
        }
        return bounded
    }

    nonisolated static func leadingClause(
        of text: String,
        limit: Int,
        minimum: Int = minLeadingClauseCharacters
    ) -> (head: String, rest: String)? {
        guard limit > minimum, text.count > limit else { return nil }
        let window = text.prefix(limit)
        let tail = window[window.index(window.startIndex, offsetBy: minimum)...]
        guard let cut = tail.lastIndex(where: \.isWhitespace) else { return nil }
        let head = text[..<cut].trimmingCharacters(in: .whitespacesAndNewlines)
        let rest = text[cut...].trimmingCharacters(in: .whitespacesAndNewlines)
        guard head.count >= minimum, rest.count >= 12 else { return nil }
        return (head, rest)
    }

    nonisolated static func boundedClauses(_ text: String, limit: Int) -> [String] {
        var pieces: [String] = []
        var rest = Substring(text)
        precondition(limit > 0)
        while let end = rest.index(rest.startIndex, offsetBy: limit, limitedBy: rest.endIndex), end != rest.endIndex {
            let window = rest[..<end]
            let cut = window.lastIndex { ",;:—".contains($0) }.map { window.index(after: $0) }
                ?? window.lastIndex(where: \.isWhitespace)
                ?? window.endIndex
            let head = rest[..<cut].trimmingCharacters(in: .whitespacesAndNewlines)
            if !head.isEmpty { pieces.append(head) }
            rest = rest[cut...].drop(while: \.isWhitespace)
        }
        let tail = rest.trimmingCharacters(in: .whitespacesAndNewlines)
        if !tail.isEmpty { pieces.append(tail) }
        return pieces
    }

    func speakAndWait(_ text: String, limit: Duration = .seconds(15)) async {
        speak(text)
        await waitUntilSpeechFinished(limit: limit)
    }

    func waitUntilSpeechFinished(limit: Duration = .seconds(15)) async {
        await SpeechCompletionSignal.shared.wait(limit: limit) { !self.isSpeaking }
    }

    func speak(_ text: String, copiesReplyWhenMuted: Bool = false) {
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return }
        let preferences = Self.currentSpeechPreferences()
        if overlayState.panelScreenFrame == nil { overlayState.taskBubbleText = cleaned }
        guard preferences.outputEnabled else {
            currentSpeechText = nil
            overlayState.voiceState = .idle
            overlayState.expireTaskBubble(after: Self.readingTime(cleaned))
            return
        }
        let (outputAvailable, outputMuted) = outputRoute()
        guard outputAvailable, !outputMuted else {
            overlayState.expireTaskBubble(after: Self.readingTime(cleaned))
            if copiesReplyWhenMuted {
                PerfMark.mark("talk.muted_clipboard")
                copyReplyToClipboard(
                    cleaned,
                    status: outputAvailable
                        ? "Audio output is muted; the reply is on your clipboard."
                        : "No audio output is available; the reply is on your clipboard."
                )
            } else {
                PerfMark.mark("talk.speak.muted")
                currentSpeechText = nil
                hooks.setStatus(outputAvailable ? "Audio output is muted." : "No audio output is available.")
            }
            return
        }
        stopSpeech()
        currentSpeechText = cleaned
        let route = Self.speechRoute(for: lastDictationLanguageIdentifier)
        play(cleaned, route: route, rate: preferences.rateMultiplier)
        PerfMark.mark("talk.speak.start")
    }

    private func respelled(_ text: String) -> String {
        Self.pronunciations.respell(text, in: supportDirectory())
    }

    private func play(_ text: String, route: SpeechRoute, rate: Double, routeKey: String? = nil) {
        switch route {
        case .system(let voice):
            let spoken = respelled(speechStream.next(text))
            guard !spoken.isEmpty else { return }
            overlayState.voiceState = .responding
            speakWithSystem(spoken, voice: voice, rate: rate)
        case .neural(let voice):
            let spoken = respelled(speechStream.next(text, spellNumbers: voice.spellsNumbers))
            guard !spoken.isEmpty else { return }
            overlayState.voiceState = .responding
            // Cloud voices already stream. Splitting them would start a request per sentence.
            let leadingLimit = neuralSpeech.isSpeaking ? nil : Self.maxLeadingClauseCharacters
            let chunks = voice is KokoroVoice ? Self.neuralSpeechChunks(from: spoken, leadingLimit: leadingLimit) : [spoken]
            for chunk in chunks {
                neuralSpeech.enqueue(chunk, voice: voice, routeKey: routeKey)
            }
        case .silent:
            overlayState.voiceState = .idle
            hooks.setStatus(KokoroInstaller.shared.downloading
                ? "My voice is still downloading, so this reply is in text."
                : "Perry has no natural voice yet, so replies stay in text. Choose one in Settings > Voice.")
        }
    }

    func recover(_ text: String, from error: Error) {
        if let engine = voicePreview.waiting?.engine {
            return voicePreview.failed(Self.voiceFailureMessage(engine: engine, error: error, fallback: nil, isPreview: true))
        }
        let voice = Self.speakingVoice(for: lastDictationLanguageIdentifier)
        hooks.setStatus(Self.voiceFailureMessage(engine: .current, error: error, fallback: voice?.name))
        guard let voice else { return }
        speakWithSystem(text, voice: voice, rate: Self.currentSpeechPreferences().rateMultiplier)
    }

    static func voiceFailureMessage(engine: SpeechEngineChoice, error: Error, fallback: String?, isPreview: Bool = false) -> String {
        let failure = switch engine {
        case .cloud(let service): "\(service.name) couldn’t speak. \(service.voiceErrorMessage(error))"
        case .kokoro, .system: "The voice on this Mac stopped working."
        }
        if isPreview { return failure }
        return failure + (fallback.map { " I’m using \($0) for now." } ?? " This reply is in text.")
    }

    private func speakWithSystem(_ text: String, voice: AVSpeechSynthesisVoice, rate: Double) {
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = voice
        utterance.rate = Self.speechRate(for: rate)
        let trace = SpeechTrace.current
        systemSpeech[ObjectIdentifier(utterance)] = SystemUtterance(trace: trace)
        trace?.first("speech.system")
        synthesizer.speak(utterance)
    }

    func deliverVoiceReply(_ text: String) {
        deliver(text, copiesWhenMuted: false)
    }

    func deliverAnswer(_ text: String) {
        deliver(text, copiesWhenMuted: true)
    }

    private func deliver(_ text: String, copiesWhenMuted: Bool) {
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return }
        if let realtimeVoiceSession {
            switch realtimeVoiceSession.state {
            case .connecting, .listening, .responding:
                realtimeVoiceSession.speakText(cleaned)
                return
            case .idle, .failed:
                break
            }
        }
        speak(cleaned, copiesReplyWhenMuted: copiesWhenMuted)
    }

    func preview(_ text: String, engine: SpeechEngineChoice, voiceID: String? = nil) {
        guard previewIsAudible() else { return }
        if engine == .kokoro { KokoroHelper.shared.forgiveCrash() }
        stopSpeech()
        let route = Self.speechRoute(engine: engine, voiceID: voiceID)
        switch route {
        case .silent: return voicePreview.failed("That voice isn’t ready yet.")
        case .neural: voicePreview.began(engine, voiceID: voiceID)
        case .system: break
        }
        play(text, route: route, rate: Self.currentSpeechPreferences().rateMultiplier)
    }

    func previewSpeechVoice(_ voice: AVSpeechSynthesisVoice, text: String) {
        guard previewIsAudible() else { return }
        stopSpeech()
        speakWithSystem(text, voice: voice, rate: Self.currentSpeechPreferences().rateMultiplier)
    }

    private func previewIsAudible() -> Bool {
        voicePreview.ended()
        guard AudioRouteMonitor.defaultOutputAvailable() else { voicePreview.failed("No speaker or headphones are connected."); return false }
        guard !AudioRouteMonitor.defaultOutputMuted() else { voicePreview.failed("Your Mac is muted. Turn the sound up to hear the voice."); return false }
        return true
    }

    func copyReplyToClipboard(_ text: String, status: String) {
        shutUp()
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        hooks.setStatus(status)
        Task {
            await notifier.deliver(
                TaskNotification(kind: .stopped, title: "Perry reply copied", body: text)
            )
        }
    }
}

extension VoiceController: AVSpeechSynthesizerDelegate {
    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didStart utterance: AVSpeechUtterance) {
        let voiceID = utterance.voice?.identifier, id = ObjectIdentifier(utterance)
        let started = DispatchTime.now().uptimeNanoseconds
        Task { @MainActor [weak self] in
            guard let self, let current = self.systemSpeech[id] else { return }
            current.trace?.first("speech.system_started", at: started)
            if let voiceID { self.systemWarmth.record(voiceID: voiceID) }
        }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        let id = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in self?.finishSpeech(id, cancelled: false) }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        let id = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in self?.finishSpeech(id, cancelled: true) }
    }

    private func finishSpeech(_ id: ObjectIdentifier, cancelled: Bool) {
        guard let current = systemSpeech.removeValue(forKey: id) else { return }
        if !cancelled { PerfMark.mark("talk.speak.end", runID: current.trace?.id) }
        guard systemSpeech.isEmpty, !isSpeaking else { return }
        SpeechCompletionSignal.shared.fire()
        if !dictation.isRunning { overlayState.voiceState = .idle }
        overlayState.expireTaskBubble(after: 1.5)
    }
}

/// Remembers the one system voice Perry last prepared, so the many prewarm triggers around a turn load it once rather
/// than once per trigger. A different voice replaces the entry, and the entry lapses so an idle system can reclaim it.
struct SystemVoiceWarmth: Equatable {
    static let cooldown: Duration = .seconds(60)
    private(set) var voiceID: String?
    private(set) var preparedAt: ContinuousClock.Instant?

    func isWarm(voiceID: String, now: ContinuousClock.Instant = .now) -> Bool {
        guard self.voiceID == voiceID, let preparedAt else { return false }
        return preparedAt <= now && preparedAt.duration(to: now) < Self.cooldown
    }

    mutating func record(voiceID: String, now: ContinuousClock.Instant = .now) {
        self.voiceID = voiceID
        preparedAt = now
    }
}

/// What the play buttons in Settings show while a voice gets ready.
@MainActor
final class VoicePreview: ObservableObject {
    struct Voice: Equatable {
        let engine: SpeechEngineChoice
        let voiceID: String?
    }

    @Published private(set) var waiting: Voice?
    @Published private(set) var failure: String?

    func began(_ engine: SpeechEngineChoice, voiceID: String?) {
        failure = nil
        waiting = Voice(engine: engine, voiceID: voiceID)
    }

    func settled() {
        if waiting != nil { waiting = nil }
    }

    func ended() {
        settled()
        if failure != nil { failure = nil }
    }

    func failed(_ message: String) {
        waiting = nil
        failure = message
    }
}
