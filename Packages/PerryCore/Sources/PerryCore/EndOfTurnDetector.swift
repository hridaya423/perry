import Foundation

public struct EndOfTurnDetector: Sendable {
    public enum Event: Equatable, Sendable {
        case speechStarted
        case silence(since: TimeInterval, progress: Double)
        case pending(since: TimeInterval)
        case resumed
        case commit(CommitReason)
        case abort(AbortReason)
    }

    public enum CommitReason: Equatable, Sendable {
        case silence, hardCap, turnCap
    }

    public enum AbortReason: Equatable, Sendable {
        case noSpeech
    }

    public struct Parameters: Sendable {
        public var onsetDecibels = 9.0
        public var voicedDecibels = 6.0
        public var onsetDuration: TimeInterval = 0.12
        public var baseSilence: TimeInterval = 0.7
        public var unpunctuatedSilence: TimeInterval = 1.0
        public var continuationSilence: TimeInterval = 1.2
        public var clearEndSilence: TimeInterval = 0.5
        public var hardCap: TimeInterval = 2.5
        public var noSpeechAbort: TimeInterval = 8
        public var turnCap: TimeInterval = 60
        /// Sound that brings no new words for this long is the room, not the user.
        public var wordlessLimit: TimeInterval = 2
        public var widening: TimeInterval = 0.3
        public var maxWidenings = 3
        public var nearMiss = 0.6
        public var pendingFraction = 0.55
        public var pendingMinimum: TimeInterval = 0.25

        public init() {}
    }

    public static let continuationWords: Set<String> = [
        "and", "but", "so", "or", "um", "uh", "er", "like", "then", "because",
        "to", "the", "a", "an", "of", "for", "with", "my", "your", "in", "on", "at", "is", "are", "i",
        "that", "which", "who", "if", "when", "while", "from", "by", "as", "into", "than", "about", "also", "after", "before"
    ]

    public let parameters: Parameters
    public private(set) var finished = false
    public private(set) var widenings = 0
    private let startedAt: TimeInterval
    private var floor: Double?
    /// The quietest moment of each quarter second lately. Speech has gaps, so the lowest of them is the room.
    private var quietest: [(slot: Int, level: Double)] = []
    private var wordsChangedAt: TimeInterval?
    private var loudSince: TimeInterval?
    private var speaking = false
    private var lastVoiceAt: TimeInterval = 0
    private var lastWordEnd: TimeInterval = 0
    private var transcript = ""
    private var silenceProgress = 0.0
    private var pendingAnnounced = false

    public init(startedAt: TimeInterval, noiseFloor: Double? = nil, parameters: Parameters = Parameters()) {
        self.startedAt = startedAt
        self.parameters = parameters
        floor = noiseFloor.map(Self.decibels)
    }

    public var isPending: Bool { pendingAnnounced }

    public var isUnfinished: Bool {
        let text = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let last = text.split(whereSeparator: \.isWhitespace).last else { return false }
        let word = last.lowercased().trimmingCharacters(in: .punctuationCharacters)
        let terminated = text.hasSuffix(".") || text.hasSuffix("?") || text.hasSuffix("!")
        return text.hasSuffix(",") || text.hasSuffix("-") || text.hasSuffix("\u{2014}") || text.hasSuffix("\u{2026}")
            || text.hasSuffix("..") || (!terminated && Self.continuationWords.contains(word))
    }

    public var requiredSilence: TimeInterval {
        let text = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        let words = text.split(whereSeparator: \.isWhitespace)
        let ended = text.hasSuffix(".") || text.hasSuffix("?") || text.hasSuffix("!")
        let base: TimeInterval
        if isUnfinished {
            base = parameters.continuationSilence
        } else if ended {
            base = words.count >= 4 ? parameters.clearEndSilence : parameters.baseSilence
        } else {
            base = text.isEmpty ? parameters.baseSilence : parameters.unpunctuatedSilence
        }
        return min(base + parameters.widening * Double(widenings), parameters.hardCap)
    }

    public mutating func frame(at t: TimeInterval, rms: Double) -> Event? {
        guard !finished else { return nil }
        let level = Self.decibels(rms)
        let floor = max(self.floor ?? level, roomLevel(at: t, hearing: level))
        let loud = level > floor + parameters.onsetDecibels
        let voiced = level > floor + parameters.voicedDecibels
        if !voiced {
            self.floor = floor + (level - floor) * (level < floor ? 0.3 : 0.02)
        }

        guard speaking else {
            if loud {
                let since = loudSince ?? t
                loudSince = since
                if t - since >= parameters.onsetDuration {
                    return startSpeech(at: t)
                }
            } else {
                loudSince = nil
            }
            if t - startedAt >= parameters.noSpeechAbort { return finish(.abort(.noSpeech)) }
            return nil
        }

        if t - startedAt >= parameters.turnCap { return finish(.commit(.turnCap)) }
        if voiced {
            if let wordsChangedAt, t - max(wordsChangedAt, lastWordEnd) >= parameters.wordlessLimit { return finish(.commit(.silence)) }
            return heardVoice(at: t)
        }
        let since = max(lastVoiceAt, lastWordEnd)
        let elapsed = t - since
        if elapsed >= parameters.hardCap { return finish(.commit(.hardCap)) }
        let required = requiredSilence
        if elapsed >= required { return finish(.commit(.silence)) }
        silenceProgress = max(silenceProgress, elapsed / required)
        if !pendingAnnounced, !isUnfinished, !transcript.isEmpty,
           elapsed >= min(max(parameters.pendingMinimum, required * parameters.pendingFraction), required) {
            pendingAnnounced = true
            return .pending(since: since)
        }
        return .silence(since: since, progress: elapsed / required)
    }

    public mutating func transcript(at t: TimeInterval, text: String, lastWordEnd: TimeInterval) -> Event? {
        guard !finished, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        let changed = text != transcript
        transcript = text
        if changed { wordsChangedAt = t }
        if lastWordEnd > self.lastWordEnd {
            self.lastWordEnd = lastWordEnd
        }
        guard speaking else { return startSpeech(at: t) }
        if changed, pendingAnnounced {
            pendingAnnounced = false
            return .resumed
        }
        return nil
    }

    /// No microphone is quieter than this. One that has just started sends zeros.
    private static func decibels(_ rms: Double) -> Double { 20 * log10(max(rms, 1e-4)) }

    private mutating func roomLevel(at t: TimeInterval, hearing level: Double) -> Double {
        let slot = Int(t * 4)
        if let last = quietest.last, last.slot == slot {
            quietest[quietest.count - 1].level = min(last.level, level)
        } else {
            quietest.removeAll { slot - $0.slot > 8 }
            quietest.append((slot, level))
        }
        return quietest.count > 8 ? quietest.map(\.level).min() ?? level : -.infinity
    }

    private mutating func startSpeech(at t: TimeInterval) -> Event {
        speaking = true
        lastVoiceAt = t
        return .speechStarted
    }

    private mutating func heardVoice(at t: TimeInterval) -> Event? {
        if silenceProgress >= parameters.nearMiss, widenings < parameters.maxWidenings {
            widenings += 1
        }
        silenceProgress = 0
        lastVoiceAt = t
        guard pendingAnnounced else { return nil }
        pendingAnnounced = false
        return .resumed
    }

    private mutating func finish(_ event: Event) -> Event {
        finished = true
        return event
    }
}
