import Foundation

/// A live handle to one control Perry changed. Values it returns are private and must not be logged or stored.
public protocol AppUndoTarget: Sendable {
    /// Nil when the control is gone or is no longer the one Perry changed.
    func currentValue() async -> String?
    /// Compare again at the write, after any suspension. False means no input was sent.
    func restore(_ value: String, ifCurrent expected: String) async -> Bool
    func isSameControl(as other: any AppUndoTarget) -> Bool
}

public struct AppActionEntry: Sendable {
    public enum Change: Sendable {
        case value(before: String, after: String, target: any AppUndoTarget)
        case irreversible
    }

    public let id: UUID
    public let appName: String
    public let summary: String
    public let date: Date
    public var change: Change

    public init(appName: String, summary: String, change: Change, date: Date = Date()) {
        id = UUID()
        self.appName = appName
        self.summary = summary
        self.change = change
        self.date = date
    }

    public var name: String { appName.isEmpty ? summary : "\(summary) in \(appName)" }
    public var isReversible: Bool {
        if case .value = change { return true }
        return false
    }
}

public struct AppActionRun: Sendable {
    public let id: UUID
    public let goal: String
    public var entries: [AppActionEntry]
}

/// Memory only, by design: nothing here is ever encoded, and it is gone when the process exits.
public final class AppActionJournal: @unchecked Sendable {
    public static let maxRuns = 10
    public static let maxEntries = 50
    public static let maxValueLength = 2000

    private let lock = NSLock()
    private var runs: [AppActionRun] = []
    private var goals: [(id: UUID, goal: String)] = []

    public init() {}

    public func begin(run id: UUID, goal: String) {
        lock.withLock {
            goals.append((id, String(goal.prefix(300))))
            if goals.count > Self.maxRuns * 2 { goals.removeFirst() }
        }
    }

    public func record(_ entry: AppActionEntry, run id: UUID) {
        var entry = entry
        if case .value(let before, let after, _) = entry.change,
           max(before.utf16.count, after.utf16.count) > Self.maxValueLength {
            entry.change = .irreversible
        }
        lock.withLock {
            var run = runs.firstIndex { $0.id == id }.map { runs.remove(at: $0) }
                ?? AppActionRun(id: id, goal: goals.last { $0.id == id }?.goal ?? "", entries: [])
            run.entries.append(entry)
            if run.entries.count > Self.maxEntries { run.entries.removeFirst() }
            runs.append(run)
            if runs.count > Self.maxRuns { runs.removeFirst() }
        }
    }

    /// The newest run, or the newest one whose app or goal is named by `target`.
    public func run(matching target: String?) -> AppActionRun? {
        lock.withLock {
            guard let target else { return runs.last }
            let wanted = Self.words(target)
            return runs.last { run in
                run.entries.contains { Self.contains(Self.words($0.appName), wanted) }
                    || Self.contains(Self.words(run.goal), wanted)
            }
        }
    }

    public func matches(_ selected: AppActionRun) -> Bool {
        lock.withLock {
            runs.first { $0.id == selected.id }?.entries.map(\.id) == selected.entries.map(\.id)
        }
    }

    public func remove(_ ids: Set<UUID>, run id: UUID) {
        lock.withLock {
            guard let index = runs.firstIndex(where: { $0.id == id }) else { return }
            runs[index].entries.removeAll { ids.contains($0.id) }
            if runs[index].entries.isEmpty { runs.remove(at: index) }
        }
    }

    public func removeAll() {
        lock.withLock {
            runs = []
            goals = []
        }
    }

    private static func words(_ text: String) -> [String] {
        text.lowercased().split { !$0.isLetter && !$0.isNumber }.map(String.init)
    }

    private static func contains(_ words: [String], _ wanted: [String]) -> Bool {
        guard !wanted.isEmpty, words.count >= wanted.count else { return false }
        return (0...(words.count - wanted.count)).contains { Array(words[$0..<$0 + wanted.count]) == wanted }
    }
}

/// Matches a whole utterance that asks to undo Perry's work. Anything longer or different is left to the model.
public struct AppUndoRequest: Equatable, Sendable {
    public let target: String?

    private static let leading = #/^(?:(?:hey|ok|okay) )?(?:perry )?(?:(?:can|could|would) you )?(?:please )?/#
    private static let trailing = #/(?: for me)?(?: please)?(?: perry)?$/#
    private static let general = #/undo(?: (?:that|this|it|that one|that last one|the last one|the last thing|the last change|that change|those changes|your changes|your last change|what you did|what you just did|the last thing you did))?/#
    private static let named = #/undo (?:the )?([\p{L}\p{N}'\-]+(?: [\p{L}\p{N}'\-]+){0,2}?) (?:one|task|change|changes)/#
    private static let within = #/undo (?:that|it|the changes|your changes|what you did) in ([\p{L}\p{N}'\-]+(?: [\p{L}\p{N}'\-]+){0,2})/#

    public init?(_ text: String) {
        var words = text.lowercased()
            .replacingOccurrences(of: "’", with: "'")
            .split { $0.isWhitespace || ",.!?".contains($0) }
            .joined(separator: " ")
        words = words.replacing(Self.leading, with: "")
        words = words.replacing(Self.trailing, with: "")
        if words.wholeMatch(of: Self.general) != nil {
            target = nil
            return
        }
        guard let name = (words.wholeMatch(of: Self.named)?.1 ?? words.wholeMatch(of: Self.within)?.1).map(String.init) else { return nil }
        target = ["last", "previous", "latest"].contains(name) ? nil : name
    }
}

public struct AppUndoReport: Equatable, Sendable {
    public var restored: [String] = []
    public var leftAlone: [String] = []
    public var unconfirmed: [String] = []
    public var notUndoable: [String] = []
    public var stopped = false
    public var settled: Set<UUID> = []

    public init() {}

    public var message: String {
        func list(_ title: String, _ items: [String]) -> String? {
            var seen = Set<String>()
            let unique = items.filter { seen.insert($0).inserted }
            return unique.isEmpty ? nil : "\(title): \(unique.joined(separator: "; "))."
        }
        let lines = [
            list("Put back", restored),
            list("Left alone", leftAlone),
            list("Check these changes", unconfirmed),
            list("Can’t undo", notUndoable),
            stopped ? "I stopped before the rest." : nil,
        ].compactMap { $0 }
        return (restored.isEmpty && unconfirmed.isEmpty ? ["I didn’t put anything back."] + lines : lines).joined(separator: "\n")
    }
}

public enum AppUndoEngine {
    /// Newest first. A value is written only over exactly what Perry left there, then read back.
    public static func undo(
        _ run: AppActionRun,
        checkContinuation: @Sendable () async throws -> Void,
        readBackDelay: Duration = .milliseconds(100)
    ) async -> AppUndoReport {
        var report = AppUndoReport()
        var blocked: [any AppUndoTarget] = []
        for entry in run.entries.reversed() {
            guard case .value(let before, let after, let target) = entry.change else {
                report.notUndoable.append(entry.name)
                continue
            }
            if report.stopped || blocked.contains(where: { $0.isSameControl(as: target) }) { continue }
            do {
                try await checkContinuation()
            } catch {
                report.stopped = true
                continue
            }
            func leave(_ reason: String) {
                report.leftAlone.append("\(entry.name) (\(reason))")
                blocked.append(target)
            }
            guard let current = await target.currentValue() else {
                leave("it isn’t there any more")
                continue
            }
            guard current.utf8.elementsEqual(after.utf8) else {
                if current.utf8.elementsEqual(before.utf8) {
                    report.settled.insert(entry.id)
                    leave("already as it was")
                } else {
                    leave("changed since I edited it")
                }
                continue
            }
            do {
                try await checkContinuation()
            } catch {
                report.stopped = true
                continue
            }
            guard await target.restore(before, ifCurrent: after) else {
                leave("changed before I could put it back")
                continue
            }
            var readBack = await target.currentValue()
            for _ in 0..<10 {
                guard readBack?.utf8.elementsEqual(after.utf8) == true else { break }
                do {
                    try await checkContinuation()
                    try await Task.sleep(for: readBackDelay)
                } catch {
                    report.stopped = true
                    break
                }
                readBack = await target.currentValue()
            }
            if readBack?.utf8.elementsEqual(before.utf8) == true {
                report.restored.append(entry.name)
                report.settled.insert(entry.id)
            } else {
                report.unconfirmed.append(entry.name)
                blocked.append(target)
            }
        }
        return report
    }
}
