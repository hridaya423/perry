import Foundation

public struct PerryThread: Codable, Equatable, Sendable, Identifiable {
    public struct Turn: Codable, Equatable, Sendable {
        public enum Outcome: String, Codable, Sendable {
            case completed, interrupted, failed, limited
        }

        public let question: String
        public let answer: String
        public var outcome: Outcome?
        public var failureReason: String?
        public let elementLabels: [String]
        public let at: Date

        public init(question: String, answer: String, elementLabels: [String] = [], at: Date = Date()) {
            self.question = question
            self.answer = answer
            self.elementLabels = elementLabels
            self.at = at
        }
    }

    public struct PendingTurn: Codable, Equatable, Sendable {
        public let id: UUID
        public let question: String
        public let startedAt: Date

        public init(id: UUID = UUID(), question: String, startedAt: Date = Date()) {
            self.id = id
            self.question = question
            self.startedAt = startedAt
        }
    }

    public struct WaitingInput: Codable, Equatable, Sendable, Identifiable {
        public let id: UUID
        public let text: String
        public let receivedAt: Date

        public init(id: UUID = UUID(), text: String, receivedAt: Date = Date()) {
            self.id = id
            self.text = text
            self.receivedAt = receivedAt
        }
    }

    public struct ContextSummary: Codable, Equatable, Sendable {
        public let text: String
        public let sourceTurnCount: Int
    }

    public var contextSummary: ContextSummary?
    public let id: UUID
    public var title: String
    public var createdAt: Date
    public var updatedAt: Date
    public var perryID: String?
    public var draft: String
    public var turns: [Turn]
    public var pendingTurn: PendingTurn?
    public var waitingInputs: [WaitingInput]?

    public init(
        id: UUID = UUID(),
        title: String = "",
        createdAt: Date = Date(),
        updatedAt: Date = Date(),
        perryID: String? = nil,
        draft: String = "",
        turns: [Turn] = []
    ) {
        self.id = id
        self.title = title
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.perryID = perryID
        self.draft = draft
        self.turns = turns
    }

    public func messages(for question: String, historyCharacterLimit: Int = 48_000) -> [ModelMessage] {
        var remaining = max(0, historyCharacterLimit)
        var recent: [Turn] = []
        for turn in turns.reversed() {
            let size = turn.question.count + turn.answer.count
            guard size <= remaining else { break }
            remaining -= size
            recent.append(turn)
        }
        var messages: [ModelMessage] = []
        for turn in recent.reversed() {
            messages.append(.user([.text(turn.question)]))
            if turn.outcome != .failed, !turn.answer.isEmpty {
                messages.append(.assistant(text: turn.answer, toolCalls: []))
            }
        }
        messages.append(.user([.text(question)]))
        return messages
    }
}

public enum ThreadStoreError: Error, LocalizedError {
    case draftOccupied
    case unfinishedTurn
    case runMismatch
    case unreadableRecord(URL)
    case unsupportedVersion(Int)
    case contextChanged

    public var errorDescription: String? {
        switch self {
        case .draftOccupied: return "The composer already contains a draft. Keep or clear it before restoring this request."
        case .contextChanged: return "This conversation changed while Perry was preparing its context. Your messages are saved; try again."
        case .unsupportedVersion(let version): return "This conversation uses a newer storage version (\(version)). Update Perry to open it. Its file has been preserved."
        case .unfinishedTurn: return "This conversation has an unfinished task. Review it before starting another."
        case .runMismatch: return "The task no longer owns this conversation."
        case .unreadableRecord(let file): return "Couldn’t read \(file.lastPathComponent). The original file has been preserved for recovery."
        }
    }
}

public actor ThreadStore {
    public struct ReadIssue: Sendable, Equatable {
        public let file: URL
        public let message: String
    }

    private struct Record: Codable {
        let schemaVersion: Int
        let revision: UUID?
        let conversation: PerryThread
    }

    private struct RecordVersion: Decodable {
        let schemaVersion: Int?
    }

    // Only stageInput and beginTurn may change these fields without rewriting the history.
    // A new base revision makes its predecessor's intent inert even if cleanup was interrupted.
    private struct Intent: Codable {
        let revision: UUID
        let title: String
        let updatedAt: Date
        let perryID: String?
        let pendingTurn: PerryThread.PendingTurn?
        let waitingInputs: [PerryThread.WaitingInput]?

        init(_ thread: PerryThread, revision: UUID) {
            self.revision = revision
            title = thread.title
            updatedAt = thread.updatedAt
            perryID = thread.perryID
            pendingTurn = thread.pendingTurn
            waitingInputs = thread.waitingInputs
        }

        func restore(into thread: inout PerryThread) {
            thread.title = title
            thread.updatedAt = updatedAt
            thread.perryID = perryID
            thread.pendingTurn = pendingTurn
            thread.waitingInputs = waitingInputs
        }
    }

    private struct Stamp: Equatable {
        let inode: UInt64
        let size: UInt64
        let modified: Date

        static func read(_ file: URL) throws -> Self? {
            let info: [FileAttributeKey: Any]
            do { info = try FileManager.default.attributesOfItem(atPath: file.path) }
            catch let error as CocoaError where error.code == .fileReadNoSuchFile { return nil }
            guard info[.type] as? FileAttributeType == .typeRegular,
                  let inode = info[.systemFileNumber] as? NSNumber, let size = info[.size] as? NSNumber,
                  let modified = info[.modificationDate] as? Date else { throw ThreadStoreError.unreadableRecord(file) }
            return Stamp(inode: inode.uint64Value, size: size.uint64Value, modified: modified)
        }
    }

    private struct Snapshot {
        let revision: UUID?
        let base: Stamp
        var intent: Stamp?
    }

    private static let writer = NSLock()
    private var snapshots: [UUID: Snapshot] = [:]
    private let directory: URL
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()
    private var sortedThreads: [PerryThread]?
    private var cache: [UUID: PerryThread]? {
        didSet { sortedThreads = nil }
    }
    private var issues: [ReadIssue] = []
    private var directoryReadFailed = false

    private var recall: (id: UUID, index: RecallIndex)?

    func recallIndex(for id: UUID) -> RecallIndex {
        if let recall, recall.id == id { return recall.index }
        let index = RecallIndex()
        recall = (id, index)
        return index
    }

    public func reload() -> [PerryThread] {
        recall = nil
        cache = nil
        snapshots = [:]
        issues = []
        directoryReadFailed = false
        return list()
    }

    public func readIssues() -> [ReadIssue] {
        loadAll()
        return issues
    }

    public init(directory: URL) {
        self.directory = directory
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        decoder.dateDecodingStrategy = .iso8601
    }

    public func welcomeDraft() throws -> String {
        do {
            return try String(contentsOf: directory.appendingPathComponent("welcome.draft"), encoding: .utf8)
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            return ""
        }
    }

    public func setWelcomeDraft(_ text: String) throws {
        try Task.checkCancellation()
        _ = try welcomeDraft()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try text.write(to: directory.appendingPathComponent("welcome.draft"), atomically: true, encoding: .utf8)
    }

    public func list() -> [PerryThread] {
        loadAll()
        if let sortedThreads { return sortedThreads }
        guard let cache else { return [] }
        let threads = Array(cache.values)
        let order = threads.indices.sorted { threads[$0].updatedAt > threads[$1].updatedAt }
        let result = order.map { threads[$0] }
        sortedThreads = result
        return result
    }

    public func thread(id: UUID) -> PerryThread? {
        loadAll()
        return cache?[id]
    }

    @discardableResult
    public func upsert(_ thread: PerryThread) throws -> PerryThread {
        loadAll()
        var thread = thread
        if let summary = thread.contextSummary {
            let count = summary.sourceTurnCount
            if count <= 0 || count > thread.turns.count {
                thread.contextSummary = nil
            } else if let previous = cache?[thread.id], previous.turns.prefix(count) != thread.turns.prefix(count) {
                thread.contextSummary = nil
            }
        }
        let file = directory.appendingPathComponent("\(thread.id.uuidString).json")
        if directoryReadFailed || issues.contains(where: { $0.file.lastPathComponent == file.lastPathComponent }) {
            throw ThreadStoreError.unreadableRecord(file)
        }
        try persist(thread)
        if recall?.id == thread.id, thread.turns.count < (cache?[thread.id]?.turns.count ?? 0) {
            recall = nil
        }
        cache?[thread.id] = thread
        return thread
    }

    private func refreshForRetry(_ id: UUID) {
        guard cache != nil, issues.isEmpty, FileManager.default.isReadableFile(atPath: directory.path) else {
            _ = reload()
            return
        }
        let file = directory.appendingPathComponent("\(id.uuidString).json")
        do {
            cache?[id] = try load(file)
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            cache?[id] = nil
            snapshots[id] = nil
        } catch {
            _ = reload()
        }
    }

    public func stageInput(_ input: PerryThread.WaitingInput, to id: UUID, retry: Bool = false) throws {
        if retry { refreshForRetry(id) }
        var thread = thread(id: id) ?? PerryThread(id: id)
        var waiting = thread.waitingInputs ?? []
        if let existing = waiting.first(where: { $0.id == input.id }) {
            guard existing.text == input.text else { throw ThreadStoreError.runMismatch }
            try Self.writer.withLock {
                try checkCurrent(directory.appendingPathComponent("\(id.uuidString).json"), id: id)
            }
            return
        }
        waiting.append(input)
        thread.waitingInputs = waiting
        if thread.title.isEmpty { thread.title = Self.derivedTitle(from: input.text) }
        thread.updatedAt = Date()
        try saveIntent(thread)
    }

    public func restoreWaitingInput(_ inputID: UUID, from id: UUID) throws {
        guard var thread = thread(id: id), let input = thread.waitingInputs?.first(where: { $0.id == inputID }) else {
            throw ThreadStoreError.runMismatch
        }
        guard thread.pendingTurn == nil else { throw ThreadStoreError.unfinishedTurn }
        guard thread.draft.isEmpty else { throw ThreadStoreError.draftOccupied }
        thread.draft = input.text
        thread.waitingInputs?.removeAll { $0.id == inputID }
        thread.updatedAt = Date()
        _ = try upsert(thread)
    }

    public func removeWaitingInput(_ inputID: UUID, from id: UUID) throws {
        guard var thread = thread(id: id) else { throw ThreadStoreError.runMismatch }
        thread.waitingInputs?.removeAll { $0.id == inputID }
        thread.updatedAt = Date()
        _ = try upsert(thread)
    }

    public func beginTurn(to id: UUID, question: String, perryID: String? = nil, runID: UUID = UUID(), waitingInputID: UUID? = nil) throws -> PerryThread {
        var thread = thread(id: id) ?? PerryThread(id: id, perryID: perryID)
        guard thread.pendingTurn == nil else { throw ThreadStoreError.unfinishedTurn }
        if let waitingInputID {
            guard waitingInputID == runID,
                  let waiting = thread.waitingInputs?.first(where: { $0.id == waitingInputID }),
                  waiting.text == question else { throw ThreadStoreError.runMismatch }
            thread.waitingInputs?.removeAll { $0.id == waitingInputID }
        }
        if thread.perryID == nil { thread.perryID = perryID }
        thread.pendingTurn = PerryThread.PendingTurn(id: runID, question: question)
        if thread.title.isEmpty { thread.title = Self.derivedTitle(from: question) }
        thread.updatedAt = Date()
        try saveIntent(thread)
        return thread
    }

    public func finishTurn(
        to id: UUID,
        runID: UUID,
        answer: String,
        outcome: PerryThread.Turn.Outcome,
        elementLabels: [String] = [],
        failureReason: String? = nil
    ) throws {
        guard var thread = thread(id: id), let pending = thread.pendingTurn, pending.id == runID else {
            throw ThreadStoreError.runMismatch
        }
        var turn = PerryThread.Turn(question: pending.question, answer: answer, elementLabels: elementLabels)
        turn.outcome = outcome
        turn.failureReason = failureReason
        thread.turns.append(turn)
        thread.pendingTurn = nil
        if outcome == .completed {
            if thread.draft == pending.question { thread.draft = "" }
        } else if thread.draft.isEmpty {
            thread.draft = pending.question
        }
        thread.updatedAt = Date()
        _ = try upsert(thread)
    }

    @discardableResult
    public func appendTurn(
        to id: UUID,
        question: String,
        answer: String,
        elementLabels: [String] = [],
        at now: Date = Date()
    ) throws -> PerryThread {
        var t = thread(id: id) ?? PerryThread(id: id)
        t.turns.append(PerryThread.Turn(
            question: question, answer: answer,
            elementLabels: elementLabels, at: now
        ))
        t.updatedAt = now
        if t.title.isEmpty {
            t.title = Self.derivedTitle(from: question)
        }
        return try upsert(t)
    }

    public func saveContextSummary(_ text: String, sourceTurns: [PerryThread.Turn], to id: UUID, runID: UUID) throws {
        guard var thread = thread(id: id), thread.pendingTurn == nil || thread.pendingTurn?.id == runID else { throw ThreadStoreError.runMismatch }
        guard !sourceTurns.isEmpty, thread.turns.prefix(sourceTurns.count).elementsEqual(sourceTurns) else {
            throw ThreadStoreError.contextChanged
        }
        thread.contextSummary = PerryThread.ContextSummary(text: text, sourceTurnCount: sourceTurns.count)
        _ = try upsert(thread)
    }

    public func titleFirstTurn(_ turn: PerryThread.Turn, in id: UUID, title: String) throws -> Bool {
        guard var thread = thread(id: id), thread.turns.first == turn, thread.pendingTurn == nil,
              thread.title == Self.derivedTitle(from: turn.question), title != thread.title else { return false }
        thread.title = title
        _ = try upsert(thread)
        return true
    }

    public func setTitle(_ title: String, for id: UUID) throws {
        guard var t = thread(id: id) else { return }
        t.title = title
        _ = try upsert(t)
    }

    public func setDraft(_ draft: String, for id: UUID) throws {
        guard var t = thread(id: id), t.draft != draft else { return }
        t.draft = draft
        t.updatedAt = Date()
        _ = try upsert(t)
    }

    public func delete(id: UUID) throws {
        loadAll()
        if recall?.id == id { recall = nil }
        Self.writer.lock()
        defer { Self.writer.unlock() }
        let file = directory.appendingPathComponent("\(id.uuidString).json")
        try checkCurrent(file, id: id)
        for version in ["legacy", "v1"] {
            let backup = directory.appendingPathComponent("migration-backups/\(id.uuidString)-\(version).json")
            do { try FileManager.default.removeItem(at: backup) }
            catch let error as CocoaError where error.code == .fileNoSuchFile { }
        }
        try FileManager.default.removeItem(at: file)
        snapshots[id] = nil
        try? FileManager.default.removeItem(at: intentURL(file))
        cache?[id] = nil
    }

    /// One question and its answer, with nothing left open. A conversation the user came back to is never one of these.
    @discardableResult
    public func removeOneOffs(createdAfter start: Date, unusedSince cutoff: Date) -> Int {
        list().count { thread in
            guard thread.turns.count < 2, thread.pendingTurn == nil, thread.waitingInputs?.isEmpty != false, thread.draft.isEmpty,
                  thread.perryID == nil, thread.createdAt >= start, thread.updatedAt < cutoff else { return false }
            return (try? delete(id: thread.id)) != nil
        }
    }

    public static func derivedTitle(from question: String) -> String {
        let line = question
            .components(separatedBy: .newlines).first?
            .trimmingCharacters(in: .whitespaces) ?? ""
        guard line.count > 60 else { return line }
        let cut = line.prefix(60)
        let words = cut.lastIndex(of: " ").map { cut[..<$0] } ?? cut
        return words.trimmingCharacters(in: .punctuationCharacters.union(.whitespaces)) + "…"
    }

    private func loadAll() {
        guard cache == nil else { return }
        var loaded: [UUID: PerryThread] = [:]
        let files: [URL]
        do {
            files = try FileManager.default.contentsOfDirectory(
                at: directory, includingPropertiesForKeys: nil
            ).filter { $0.pathExtension == "json" }
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            cache = [:]
            return
        } catch {
            directoryReadFailed = true
            issues = [ReadIssue(file: directory, message: error.localizedDescription)]
            cache = [:]
            return
        }
        for file in files {
            do {
                let thread = try load(file)
                loaded[thread.id] = thread
            } catch {
                issues.append(ReadIssue(file: file, message: error.localizedDescription))
            }
        }
        cache = loaded
    }

    private func intentURL(_ file: URL) -> URL {
        file.deletingPathExtension().appendingPathExtension("intent")
    }

    private func load(_ file: URL) throws -> PerryThread {
        try Self.writer.withLock {
            let data = try Data(contentsOf: file)
            let record: Record
            if let version = try decoder.decode(RecordVersion.self, from: data).schemaVersion {
                guard version == 1 || version == 2 else { throw ThreadStoreError.unsupportedVersion(version) }
                record = try decoder.decode(Record.self, from: data)
            } else {
                record = Record(schemaVersion: 0, revision: nil, conversation: try decoder.decode(PerryThread.self, from: data))
            }
            var thread = record.conversation
            guard file.deletingPathExtension().lastPathComponent == thread.id.uuidString,
                  let base = try Stamp.read(file) else { throw ThreadStoreError.unreadableRecord(file) }
            let journal = intentURL(file)
            let intent = try Stamp.read(journal)
            if intent != nil {
                let saved = try decoder.decode(Intent.self, from: Data(contentsOf: journal))
                if saved.revision == record.revision { saved.restore(into: &thread) }
            }
            snapshots[thread.id] = Snapshot(revision: record.schemaVersion == 2 ? record.revision : nil, base: base, intent: intent)
            return thread
        }
    }

    private func checkCurrent(_ file: URL, id: UUID) throws {
        guard try snapshots[id]?.base == Stamp.read(file),
              try snapshots[id]?.intent == Stamp.read(intentURL(file)) else { throw ThreadStoreError.contextChanged }
    }

    private func saveIntent(_ thread: PerryThread) throws {
        guard let snapshot = snapshots[thread.id], let revision = snapshot.revision,
              snapshot.base.size >= 16_384 else {
            try upsert(thread)
            return
        }
        let file = directory.appendingPathComponent("\(thread.id.uuidString).json")
        let journal = intentURL(file)
        let data = try encoder.encode(Intent(thread, revision: revision))
        try Self.writer.withLock {
            try checkCurrent(file, id: thread.id)
            try data.write(to: journal, options: .atomic)
            guard let intent = try Stamp.read(journal) else { throw ThreadStoreError.unreadableRecord(journal) }
            snapshots[thread.id]?.intent = intent
        }
        cache?[thread.id] = thread
    }

    private func preservePreviousRecord(at file: URL) throws {
        let original: Data
        do { original = try Data(contentsOf: file) }
        catch let error as CocoaError where error.code == .fileReadNoSuchFile { return }
        let version = try decoder.decode(RecordVersion.self, from: original).schemaVersion
        guard version != 2 else { return }
        let backups = directory.appendingPathComponent("migration-backups", isDirectory: true)
        try FileManager.default.createDirectory(at: backups, withIntermediateDirectories: true)
        let suffix = version.map { "v\($0)" } ?? "legacy"
        let backup = backups.appendingPathComponent(file.deletingPathExtension().lastPathComponent + "-\(suffix).json")
        if FileManager.default.fileExists(atPath: backup.path) {
            guard try Data(contentsOf: backup) == original else { throw ThreadStoreError.unreadableRecord(backup) }
        } else {
            try original.write(to: backup, options: .atomic)
        }
    }

    private func persist(_ thread: PerryThread) throws {
        try FileManager.default.createDirectory(
            at: directory, withIntermediateDirectories: true
        )
        let file = directory.appendingPathComponent("\(thread.id.uuidString).json")
        let revision = UUID()
        let data = try encoder.encode(Record(schemaVersion: 2, revision: revision, conversation: thread))
        Self.writer.lock()
        defer { Self.writer.unlock() }
        try checkCurrent(file, id: thread.id)
        if snapshots[thread.id]?.revision == nil { try preservePreviousRecord(at: file) }
        try data.write(to: file, options: .atomic)
        let journal = intentURL(file)
        if snapshots[thread.id]?.intent != nil { try? FileManager.default.removeItem(at: journal) }
        guard let base = try Stamp.read(file) else { throw ThreadStoreError.unreadableRecord(file) }
        snapshots[thread.id] = Snapshot(revision: revision, base: base, intent: try Stamp.read(journal))
    }
}
