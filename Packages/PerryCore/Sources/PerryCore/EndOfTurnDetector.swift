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
    public private(set) var isUnfinished = false
    private var pause: TimeInterval?
    private var secondsPerWord: TimeInterval?
    private var wordCount = 0

    public init(startedAt: TimeInterval, noiseFloor: Double? = nil, parameters: Parameters = Parameters()) {
        self.startedAt = startedAt
        self.parameters = parameters
        floor = noiseFloor.map(Self.decibels)
    }

    public var isPending: Bool { pendingAnnounced }

    public var requiredSilence: TimeInterval {
        min((pause ?? parameters.baseSilence) + parameters.widening * Double(widenings), parameters.hardCap)
    }

    private mutating func updatePause(_ text: String, at time: TimeInterval) {
        let words = text.split(whereSeparator: \.isWhitespace)
        if let changed = wordsChangedAt, words.count > wordCount, text.hasPrefix(transcript + " ") {
            let interval = (time - changed) / Double(words.count - wordCount)
            if (0.1...0.8).contains(interval) {
                secondsPerWord = secondsPerWord.map { ($0 + interval) / 2 } ?? interval
            }
        } else if !text.hasPrefix(transcript) {
            secondsPerWord = nil
        }
        wordCount = words.count
        let last = words.last?.lowercased().trimmingCharacters(in: .punctuationCharacters) ?? ""
        let ended = text.hasSuffix(".") || text.hasSuffix("?") || text.hasSuffix("!")
        let trailing = Self.continuationWords.contains(last)
        isUnfinished = text.hasSuffix(",") || text.hasSuffix("-") || text.hasSuffix("\u{2014}") || text.hasSuffix("\u{2026}")
            || text.hasSuffix("..") || (!ended && trailing)
        if isUnfinished {
            pause = parameters.continuationSilence
        } else if !ended {
            pause = parameters.unpunctuatedSilence
        } else if words.count < 4 {
            pause = parameters.baseSilence
        } else if text.hasSuffix("?"), !trailing, let pace = secondsPerWord, widenings == 0,
                  let first = words.first?.lowercased(), ["what", "where", "when", "who", "why", "how"].contains(first),
                  !text.contains(where: \.isNumber),
                  !words.contains(where: { ["and", "or", "no", "not", "wait", "actually", "instead"].contains($0.lowercased().trimmingCharacters(in: .punctuationCharacters)) }) {
            pause = min(parameters.clearEndSilence, max(0.32, pace * 1.8))
        } else {
            pause = parameters.clearEndSilence
        }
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
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !finished, !text.isEmpty else { return nil }
        let changed = text != transcript
        if changed {
            updatePause(text, at: t)
            transcript = text
            wordsChangedAt = t
        }
        if lastWordEnd > self.lastWordEnd {
            self.lastWordEnd = lastWordEnd
        }
        guard speaking else { return startSpeech(at: t) }
        if changed, pendingAnnounced {
            self.lastWordEnd = max(self.lastWordEnd, t)
            silenceProgress = 0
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
