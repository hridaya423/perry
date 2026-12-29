import AppKit
import PerryCore

/// A table for Numbers, which takes a pasted one in one go and leaves its cells selected, ready for a chart. Typed, each formula opens a window of
/// its own, and the first one stops the app for seconds.
struct SheetTable: Equatable {
    /// Tab-separated, with quotes the way a spreadsheet reads them, and formulas that count from the table's own first cell. Numbers moves them
    /// along to wherever the table lands.
    let pasted: String
    let rowCount: Int, hasFormulas: Bool

    private struct Reference { let range: Range<String.Index>, column: Int, row: Int }

    private static let word = #/[$A-Za-z0-9_.]+/#
    private static let cell = #/\$?([A-Za-z]{1,2})\$?([1-9][0-9]{0,4})/#
    private static let exponent = #/[0-9.]+[eE][0-9]+/#

    /// Nil unless every formula is about cells of the table itself. Only then does it not matter which cell the table starts in.
    init?(_ text: String) {
        var rows = text.split(separator: "\n", omittingEmptySubsequences: false).map { $0.split(separator: "\t", omittingEmptySubsequences: false).map(String.init) }
        while rows.last?.allSatisfy(\.isEmpty) == true { rows.removeLast() }
        guard rows.count > 1 || rows.first?.count ?? 0 > 1 else { return nil }
        guard rows.joined().contains(where: { $0.hasPrefix("=") }) else {
            guard rows.count > 1, rows.contains(where: { $0.count > 1 }) else { return nil }
            (rowCount, hasFormulas, pasted) = (rows.count, false, Self.quoted(rows))
            return
        }
        var references: [(row: Int, column: Int, found: [Reference])] = []
        for (y, row) in rows.enumerated() {
            for (x, cell) in row.enumerated() where cell.hasPrefix("=") {
                guard let found = Self.references(in: cell) else { return nil }
                references.append((y, x, found))
            }
        }
        let all = references.flatMap(\.found)
        guard let lowestColumn = all.map(\.column).min(), let lowestRow = all.map(\.row).min() else { return nil }
        /// How well the formulas make sense if the table begins there. Nil when one is about itself, a row below or a cell outside.
        func fit(_ column: Int, _ row: Int) -> Int? {
            var points = 0
            for (y, x, found) in references {
                for (index, reference) in found.enumerated() {
                    let (toX, toY) = (reference.column - column, reference.row - row)
                    guard rows.indices.contains(toY), rows[toY].indices.contains(toX), toY < y || (toY == y && toX != x) else { return nil }
                    let target = rows[toY][toX].trimmingCharacters(in: .whitespaces)
                    points += target.hasPrefix("=") || target.contains(where: \.isNumber) ? 2 : -1
                    if toY == y { points += 1 }
                    // A sum that takes in its own cell.
                    if index > 0, rows[y][x][found[index - 1].range.upperBound..<reference.range.lowerBound] == ":" {
                        let from = found[index - 1]
                        if (from.column - column...max(from.column - column, toX)).contains(x), (from.row - row...max(from.row - row, toY)).contains(y) { return nil }
                    }
                }
            }
            return points > 0 ? points : nil
        }
        // Even the furthest reference must fit inside the table's height and widest row.
        let width = rows.lazy.map(\.count).max()!
        let firstColumn = max(1, all.lazy.map(\.column).max()! - width + 1)
        let firstRow = max(1, all.lazy.map(\.row).max()! - rows.count + 1)
        guard firstColumn <= lowestColumn, firstRow <= lowestRow else { return nil }

        var best: (column: Int, row: Int, points: Int)?
        // A new sheet has a header row and column, so its first plain cell is B2.
        if lowestColumn > 1, lowestRow > 1, let points = fit(2, 2) { best = (2, 2, points) }
        for column in firstColumn...lowestColumn {
            for row in firstRow...lowestRow {
                if let points = fit(column, row), points > best?.points ?? .min { best = (column, row, points) }
            }
        }
        guard let best else { return nil }
        for (y, x, found) in references {
            for reference in found.reversed() { rows[y][x].replaceSubrange(reference.range, with: Self.letters(reference.column - best.column + 1) + "\(reference.row - best.row + 1)") }
        }
        (rowCount, hasFormulas, pasted) = (rows.count, true, Self.quoted(rows))
    }

    private static func quoted(_ rows: [[String]]) -> String {
        rows.map { $0.map { $0.contains("\"") ? "\"\($0.replacing("\"", with: "\"\""))\"" : $0 }.joined(separator: "\t") }.joined(separator: "\n")
    }

    /// Nil when the formula names something other than plain cells: a whole column, another table.
    private static func references(in formula: String) -> [Reference]? {
        var found: [Reference] = [], index = formula.startIndex
        while index < formula.endIndex {
            if formula[index] == "\"" {
                index = formula[formula.index(after: index)...].firstIndex(of: "\"").map(formula.index(after:)) ?? formula.endIndex
            } else if let word = formula[index...].prefixMatch(of: Self.word) {
                let after = formula[word.range.upperBound...].first { $0 != " " }
                if let cell = word.0.wholeMatch(of: Self.cell), after != "(", let row = Int(cell.2) {
                    found.append(Reference(range: word.range, column: cell.1.uppercased().utf8.reduce(0) { $0 * 26 + Int($1) - 64 }, row: row))
                } else if after != "(", word.0.contains(where: \.isLetter), !["TRUE", "FALSE"].contains(word.0.uppercased()), word.0.wholeMatch(of: Self.exponent) == nil {
                    return nil
                }
                index = word.range.upperBound
            } else {
                if "'!#@{".contains(formula[index]) || formula[index...].hasPrefix("::") { return nil }
                index = formula.index(after: index)
            }
        }
        return found
    }

    private static func letters(_ column: Int) -> String {
        column > 26 ? letters((column - 1) / 26) + letters((column - 1) % 26 + 1) : String(UnicodeScalar(UInt8(64 + column)))
    }

    static func takes(_ bundleID: String) -> Bool { ["com.apple.iWork.Numbers", "com.apple.Numbers"].contains(bundleID) }

    /// False when Numbers never took it. `texts` are what the window says besides its cells, which includes all of the cell being worked on.
    @MainActor func paste(into pid: pid_t, texts: () async -> [String]) async throws -> Bool {
        guard try await give(to: pid) else { return false }
        // A second click on a cell puts the cursor in it, and then all of the table goes into that one cell.
        let rows = pasted.split(separator: "\n").prefix(2).map { PreparedText.key(String($0)) }
        if rows.count == 2, await texts().map(PreparedText.key).contains(where: { text in rows.allSatisfy(text.contains) }) {
            PerfMark.mark("do.pasted_in_a_cell")
            _ = Keys.send(Keys.Press(name: "z", flags: CGEventFlags.maskCommand.rawValue), to: pid)
            _ = Keys.send(Keys.Press(name: "escape", flags: 0), to: pid)
            await Keys.awaken(pid, within: .seconds(5))
            guard try await give(to: pid) else { return false }
        }
        return true
    }

    static let selected = "The cells it filled are selected now, so a chart made next shows them."

    /// From the table's first cell to the one below its last row, where typing would have ended up.
    static func leave(_ rows: Int, _ pid: pid_t) { for _ in 0..<rows { _ = Keys.send(Keys.Press(name: "down", flags: 0), to: pid) } }

    @MainActor private func give(to pid: pid_t) async throws -> Bool {
        try await Clipboard.lend([[.string: pasted, NSPasteboard.PasteboardType("public.utf8-tab-separated-values-text"): pasted]], to: pid, within: .seconds(5))
    }
}
