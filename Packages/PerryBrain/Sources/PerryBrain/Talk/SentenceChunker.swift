import Foundation

public struct SentenceChunker: Sendable {
    private var buffer = ""
    private var started = false

    public init() {}

    private static let terminators: Set<Character> = [".", "?", "!", "…"]
    private static let immediateTerminators: Set<Character> = ["\n", "。", "！", "？"]
    private static let clauseMarks: Set<Character> = [",", ";", ":", "—", "，", "；", "："]

    public mutating func feed(_ text: String) -> [String] {
        // Appending can extend the final grapheme and change the preceding mark's lookahead.
        let tail = buffer.index(buffer.endIndex, offsetBy: -2, limitedBy: buffer.startIndex) ?? buffer.startIndex
        let offset = buffer.utf8.distance(from: buffer.startIndex, to: tail)
        buffer += text
        let scanStart = buffer.utf8.index(buffer.startIndex, offsetBy: offset)
        guard let cut = cutPoint(from: scanStart) else { return [] }
        started = true
        var sentences: [String] = []
        var start = buffer.startIndex
        var index = buffer.startIndex
        while index < cut {
            let next = buffer.index(after: index)
            if isBoundary(in: buffer, at: index, next: next) {
                emit(buffer[start..<next], into: &sentences)
                start = next
            }
            index = next
        }
        emit(buffer[start..<cut], into: &sentences)
        buffer = String(buffer[cut...])
        return sentences
    }

    public mutating func finish() -> String? {
        defer { buffer = "" }
        let rest = buffer.trimmingCharacters(in: .whitespacesAndNewlines)
        return rest.isEmpty ? nil : rest
    }

    private func cutPoint(from start: String.Index) -> String.Index? {
        var lastBoundary: String.Index?
        var firstClause: String.Index?
        var index = start
        while index < buffer.endIndex {
            let next = buffer.index(after: index)
            if isBoundary(in: buffer, at: index, next: next) {
                lastBoundary = next
            } else if !started, lastBoundary == nil, firstClause == nil,
                      Self.clauseMarks.contains(buffer[index]),
                      readyToSpeak(through: next) {
                firstClause = next
            }
            index = next
        }
        return lastBoundary ?? firstClause
    }

    private func readyToSpeak(through end: String.Index) -> Bool {
        let prefix = buffer[..<end]
        if let last = prefix.last, "，；：".contains(last) { return prefix.count >= 8 }
        guard end < buffer.endIndex, buffer[end].isWhitespace else { return false }
        if prefix.index(prefix.startIndex, offsetBy: 28, limitedBy: end) != nil { return true }
        return prefix.count >= 12 && prefix.split(maxSplits: 2, whereSeparator: \.isWhitespace).count == 3
    }

    private func isBoundary(in text: String, at index: String.Index, next: String.Index) -> Bool {
        let ch = text[index]
        if Self.immediateTerminators.contains(ch) { return true }
        guard Self.terminators.contains(ch), next < text.endIndex else { return false }
        return text[next].isWhitespace
    }

    private func emit(_ slice: Substring, into sentences: inout [String]) {
        let trimmed = slice.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty {
            sentences.append(trimmed)
        }
    }
}
