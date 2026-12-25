import CoreGraphics
import Foundation

/// A web page's own text in reading order, with what can be pressed marked where it stands in it.
struct PageText {
    struct Piece {
        /// What of it may stand in the text, the likeliest first.
        let said: [String]
        /// How it is shown, for what can be pressed or filled.
        let mark: String?
        let isOnScreen: Bool
    }

    private struct Place { let line: Int, character: Int }

    private let lines: [[Character]]
    private var keys: [Unicode.Scalar] = []
    private var places: [Place] = []
    private var isSeen: [Bool]
    private var marked: [(range: Range<Int>, text: String)] = []
    private var cursor = 0
    /// What is left of the piece just found: what stands in a link comes after it as pieces of its own.
    private var inside = 0..<0
    private var parentFrame = CGRect.null
    private var wholeLength = 0
    private var isInsideMark = false

    init(_ said: [String]) {
        lines = said.map(Array.init)
        for (line, text) in lines.enumerated() {
            for (character, letter) in text.enumerated() { for key in Self.keys(String(letter)) { keys.append(key); places.append(Place(line: line, character: character)) } }
        }
        isSeen = Array(repeating: false, count: keys.count)
    }

    private static func keys(_ text: String) -> [Unicode.Scalar] {
        text.unicodeScalars.filter { $0.properties.isAlphabetic || $0.properties.numericType != nil }
            .map { $0.isASCII ? Unicode.Scalar($0.value | (0x41...0x5A ~= $0.value ? 0x20 : 0)) ?? $0 : $0 }
    }

    /// Pieces come in the order they were written.
    mutating func add(_ piece: Piece, frame: CGRect = .null) {
        for said in piece.said {
            let wanted = Self.keys(said)
            guard !wanted.isEmpty else { continue }
            // A short name can stand anywhere. Far off, it is somebody else's.
            let far = wanted.count >= 12 ? 20_000 : 300
            let ahead = cursor..<min(keys.count, cursor + far)
            let nested = first(wanted, in: inside)
            // A second control can repeat the whole label. Children can repeat just part of it.
            let contained = !frame.isEmpty && !parentFrame.isInfinite && parentFrame.contains(frame)
            let repeated = nested != nil && wanted.count == wholeLength && piece.mark != nil && !contained
            let next = nested == nil || repeated ? first(wanted, in: ahead) : nil
            if let found = nested, next == nil {
                inside = found.upperBound..<inside.upperBound
                if let mark = piece.mark, !piece.isOnScreen {
                    if isInsideMark { marked[marked.count - 1].text += " " + mark } else { marked.append((found, mark)) }
                }
                return
            }
            guard let found = next else { continue }
            parentFrame = frame
            wholeLength = found.count
            (cursor, inside, isInsideMark) = (found.upperBound, found, false)
            if piece.isOnScreen { for index in found { isSeen[index] = true } } else if let mark = piece.mark { marked.append((found, mark)); isInsideMark = true }
            return
        }
        if let mark = piece.mark, !piece.isOnScreen { marked.append((cursor..<cursor, mark)); inside = 0..<0 }
    }

    private func first(_ wanted: [Unicode.Scalar], in range: Range<Int>) -> Range<Int>? {
        guard range.count >= wanted.count else { return nil }
        return keys.withUnsafeBufferPointer { keys in
            for start in range.lowerBound...(range.upperBound - wanted.count) where keys[start] == wanted[0] {
                if (1..<wanted.count).allSatisfy({ keys[start + $0] == wanted[$0] }) { return start..<(start + wanted.count) }
            }
            return nil
        }
    }

    /// Every line that has more than what is on screen. After a gap, what it stands below says what it belongs to.
    func beyondScreen(maxBytes: Int) -> (lines: [String], isCut: Bool) {
        var out: [String] = [], bytes = 0, key = 0, mark = 0, above: Int?, isGap = false, next = Place(line: 0, character: 0)
        for (index, line) in lines.enumerated() {
            let start = key
            while key < places.count, places[key].line == index { key += 1 }
            var text = "", isNew = (start..<key).contains { !isSeen[$0] }
            // A link of several lines swallows those after its first.
            if next.line < index { next = Place(line: index, character: 0) } else if next.line > index { continue }
            while mark < marked.count, next.line == index {
                let (range, name) = marked[mark]
                var from = range.isEmpty ? end(before: range.lowerBound) : places[range.lowerBound]
                if range.isEmpty { while from.character < lines[from.line].count, lines[from.line][from.character].isPunctuation { from = Place(line: from.line, character: from.character + 1) } }
                guard from.line <= index else { break }
                mark += 1
                isNew = true
                if from.line == index, from.character > next.character { text += String(line[next.character..<from.character]); next = from }
                text += (range.isEmpty && !text.isEmpty && text.last != " " ? " " : "") + name + (range.isEmpty ? " " : "")
                if !range.isEmpty { next = end(before: range.upperBound) }
            }
            if next.line == index, next.character < line.count { text += String(line[next.character...]) }
            guard isNew else { (above, isGap) = (index, true); continue }
            text = text.trimmingCharacters(in: .whitespaces)
            if isGap, let above { text = "(below “\(String(lines[above].prefix(60)))”)\n" + text }
            isGap = false
            bytes += text.utf8.count + 1
            guard bytes <= maxBytes else { return (out, true) }
            out.append(text)
        }
        return (out, false)
    }

    private func end(before key: Int) -> Place {
        key == 0 ? Place(line: 0, character: 0) : Place(line: places[key - 1].line, character: places[key - 1].character + 1)
    }
}
