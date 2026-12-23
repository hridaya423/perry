import PerryBrain

struct AskSpeechGate {
    private struct Held {
        let text: String
        let claimsAction: Bool
    }

    private var chunker = SentenceChunker()
    private var held: [Held] = []
    private var pendingTools: Set<String> = []
    private var toolFailed = false

    static func claimsAction(_ sentence: String) -> Bool {
        sentence.contains(claim)
    }

    private static let claim = #/(?i)(?:\b(?:i|we)(?:[’']ve|\s+have)?\s+(?:just\s+|already\s+|now\s+|successfully\s+)*(?:clicked|pressed|typed|opened|closed|selected|filled|submitted|sent|saved|deleted|moved|dragged|scrolled|created|changed|updated|set|turned|enabled|disabled|toggled|installed|launched|ran|circled|highlighted|marked|pointed|drew|drawn|fixed|finished|completed)\b|\b(?:it|that)(?:[’']s|\s+is|\s+has\s+been)\s+(?:done|saved|sent|fixed|finished)\b|\ball\s+set\b|\bdone[.!]?\s*$)/#

    mutating func feed(_ delta: String) -> [String] {
        for sentence in chunker.feed(delta) { hold(sentence) }
        return drain()
    }

    mutating func toolStarted(id: String) -> [String] {
        pendingTools.insert(id)
        return []
    }

    mutating func toolFinished(id: String, failed: Bool) -> [String] {
        pendingTools.remove(id)
        if failed { toolFailed = true }
        return drain()
    }

    mutating func finish(completed: Bool) -> [String] {
        if let rest = chunker.finish() { hold(rest) }
        pendingTools.removeAll()
        defer { held.removeAll() }
        guard completed else { return [] }
        return held.compactMap { $0.claimsAction && toolFailed ? nil : $0.text }
    }

    private mutating func hold(_ sentence: String) {
        held.append(Held(text: sentence, claimsAction: Self.claimsAction(sentence)))
    }

    private mutating func drain() -> [String] {
        guard pendingTools.isEmpty else { return [] }
        var released: [String] = []
        while let first = held.first, !first.claimsAction {
            released.append(first.text)
            held.removeFirst()
        }
        return released
    }
}
