import Foundation

public struct SentenceChunker: Sendable {
    private var buffer = ""
    private var started = false

    public init() {}

    private static let terminators: Set<Character> = [".", "?", "!", "…", "。", "！", "？"]
    private static let clauseMarks: Set<Character> = [",", ";", ":", "—", "，", "；", "："]
    private static let firstClauseMinimum = 28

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
                      next < buffer.endIndex, buffer[next].isWhitespace,
                      buffer.index(buffer.startIndex, offsetBy: Self.firstClauseMinimum, limitedBy: next) != nil {
                firstClause = next
            }
            index = next
        }
        return lastBoundary ?? firstClause
    }

    private func isBoundary(in text: String, at index: String.Index, next: String.Index) -> Bool {
        let ch = text[index]
        if ch == "\n" { return true }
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
