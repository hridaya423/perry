import Accelerate
import Foundation
import NaturalLanguage
import PerryCore

public struct MemoryRecord: Codable, Equatable, Sendable, Identifiable {
    public enum Category: String, Codable, Sendable, CaseIterable {
        case aboutYou
        case appWorkflow
        case preference
        case pastSession
    }

    public let id: UUID
    public let category: Category
    public let appBundleID: String?
    public let summary: String
    public let createdAt: Date
    public let subject: String?
    public let expiresAt: Date?

    public init(
        id: UUID = UUID(),
        category: Category,
        appBundleID: String? = nil,
        summary: String,
        createdAt: Date = Date(),
        subject: String? = nil,
        expiresAt: Date? = nil
    ) {
        self.id = id
        self.category = category
        self.appBundleID = appBundleID
        self.summary = summary
        self.createdAt = createdAt
        self.subject = subject
        self.expiresAt = expiresAt
    }

    public func isLive(at date: Date) -> Bool {
        expiresAt.map { $0 > date } ?? true
    }
}

public struct MemoryConfiguration: Codable, Equatable, Sendable {
    public var enabled: Bool
    public var categoryToggles: [MemoryRecord.Category: Bool]

    public init(enabled: Bool = false, categoryToggles: [MemoryRecord.Category: Bool] = [:]) {
        self.enabled = enabled
        self.categoryToggles = MemoryRecord.Category.allCases.reduce(into: [:]) { result, category in
            result[category] = categoryToggles[category] ?? true
        }
    }
}

public actor MemoryStore {
    private let fileURL: URL?
    private let fileManager: FileManager
    private var configuration: MemoryConfiguration
    private var records: [MemoryRecord] {
        didSet { vectors.retain(records) }
    }
    private var vectors = RecordVectors()
    private var writesBlocked: Bool
    private var persistenceIssue: PersistenceError?

    public init(
        storageDirectory: URL?,
        configuration: MemoryConfiguration = MemoryConfiguration(),
        fileManager: FileManager = .default
    ) {
        self.fileManager = fileManager
        if let storageDirectory {
            self.fileURL = storageDirectory.appendingPathComponent("memory.json")
        } else {
            self.fileURL = nil
        }
        let fallback = (configuration: configuration, records: [MemoryRecord]())
        let loaded = self.fileURL.map {
            PersistedFileLoader.load(from: $0, fileManager: fileManager, fallback: fallback, decode: Self.decode)
        }
        self.configuration = loaded?.value.configuration ?? configuration
        self.records = loaded?.value.records ?? []
        self.writesBlocked = loaded?.writesBlocked ?? false
        self.persistenceIssue = loaded?.persistenceIssue
    }

    public var lastPersistenceError: PersistenceError? {
        persistenceIssue
    }

    public func currentConfiguration() -> MemoryConfiguration {
        configuration
    }

    @discardableResult
    public func setConfiguration(_ newConfiguration: MemoryConfiguration) -> Bool {
        guard persist(configuration: newConfiguration, records: records, includeMarkdown: true) else {
            return false
        }
        vectors = RecordVectors()
        configuration = newConfiguration
        return true
    }

    @discardableResult
    public func remember(_ record: MemoryRecord) -> Bool {
        rememberAll([record])
    }

    public func rememberAll(_ additions: [MemoryRecord]) -> Bool {
        guard configuration.enabled, !additions.isEmpty,
              additions.allSatisfy({ configuration.categoryToggles[$0.category] == true }) else { return false }
        var nextRecords = records
        for record in additions {
            if let subject = record.subject {
                nextRecords.removeAll { $0.category == record.category && $0.subject == subject }
            }
            // Doing the same thing again is not another thing to remember.
            nextRecords.removeAll { $0.category == record.category && $0.appBundleID == record.appBundleID && $0.summary == record.summary }
            nextRecords.append(record)
        }
        nextRecords = Self.tidied(nextRecords, at: Date())
        guard persist(configuration: configuration, records: nextRecords, includeMarkdown: true) else {
            return false
        }
        records = nextRecords
        return true
    }

    private static func limit(_ category: MemoryRecord.Category) -> Int {
        switch category {
        case .pastSession: 50
        case .appWorkflow: 100
        case .aboutYou, .preference: 200
        }
    }

    /// Drops what has expired and, in a category that is full, what is oldest.
    static func tidied(_ records: [MemoryRecord], at now: Date) -> [MemoryRecord] {
        var room = Dictionary(uniqueKeysWithValues: MemoryRecord.Category.allCases.map { ($0, limit($0)) })
        return records.reversed().filter { record in
            guard record.isLive(at: now), let left = room[record.category], left > 0 else { return false }
            room[record.category] = left - 1
            return true
        }.reversed()
    }

    @discardableResult
    public func tidy(at now: Date = Date()) -> Bool {
        let nextRecords = Self.tidied(records, at: now)
        guard nextRecords.count < records.count else { return true }
        guard persist(configuration: configuration, records: nextRecords, includeMarkdown: true) else { return false }
        records = nextRecords
        return true
    }

    @discardableResult
    public func forget(_ id: UUID) -> Bool {
        let nextRecords = records.filter { $0.id != id }
        guard persist(configuration: configuration, records: nextRecords, includeMarkdown: true) else {
            return false
        }
        records = nextRecords
        return true
    }

    public func recall(category: MemoryRecord.Category?, appBundleID: String?) -> [MemoryRecord] {
        guard configuration.enabled else { return [] }
        let now = Date()
        return records.filter { record in
            guard configuration.categoryToggles[record.category] == true, record.isLive(at: now) else { return false }
            if let category, record.category != category { return false }
            if let appBundleID, record.appBundleID != appBundleID { return false }
            return true
        }
    }

    public func promptContext(appBundleID: String?, query: String? = nil, limit: Int = 12) -> String? {
        guard configuration.enabled else { return nil }
        let now = Date()
        let toggles = configuration.categoryToggles
        var standing: [MemoryRecord] = []
        var eligible: [MemoryRecord] = []
        for record in records {
            guard toggles[record.category] == true, record.isLive(at: now) else {
                vectors.values[record.id] = nil
                continue
            }
            if let app = record.appBundleID, app != appBundleID { continue }
            if record.category == .aboutYou, record.expiresAt == nil {
                standing.append(record)
            } else {
                eligible.append(record)
            }
        }
        let slots = max(0, limit)
        // Newer facts used to push out older ones, however much more the older ones had to do with the request.
        var chosen = standing.count > slots ? Self.topScored(standing, query: query, limit: slots, vectors: &vectors) : standing
        let remaining = slots - standing.count
        if remaining > 0 {
            chosen += Self.topScored(eligible, query: query, limit: min(8, remaining), vectors: &vectors)
        }
        guard !Task.isCancelled, !chosen.isEmpty else { return nil }
        let ordered = query?.isEmpty == false ? chosen : chosen.sorted { $0.createdAt < $1.createdAt }
        return ordered.map { record in
            let app = record.appBundleID.map { " · \($0)" } ?? ""
            return "- [\(record.category.rawValue)\(app)] \(record.summary)"
        }.joined(separator: "\n")
    }

    static func ranked(_ records: [MemoryRecord], query: String?) -> [MemoryRecord] {
        var vectors = RecordVectors()
        return topScored(records, query: query, limit: records.count, vectors: &vectors)
    }

    private struct RecordVectors {
        var values: [UUID: (summary: String, vector: [Double])] = [:]

        private static let capacity = MemoryRecord.Category.allCases.map(MemoryStore.limit).reduce(0, +)

        mutating func retain(_ records: [MemoryRecord]) {
            guard !values.isEmpty else { return }
            let unchanged = Set(records.filter(matches).map(\.id))
            values = values.filter { unchanged.contains($0.key) }
        }

        func matches(_ record: MemoryRecord) -> Bool {
            values[record.id]?.summary.utf8.elementsEqual(record.summary.utf8) == true
        }

        mutating func vector(for record: MemoryRecord, embedding: NLEmbedding) -> [Double]? {
            if matches(record) { return values[record.id]?.vector }
            guard let vector = embedding.vector(for: record.summary) else { return nil }
            if values.count < Self.capacity { values[record.id] = (record.summary, vector) }
            return vector
        }
    }

    private struct Scored {
        let record: MemoryRecord
        let distance: Double
        let offset: Int
    }

    private static func topScored(
        _ records: [MemoryRecord], query: String?, limit: Int, vectors: inout RecordVectors
    ) -> [MemoryRecord] {
        guard !Task.isCancelled, limit > 0, !records.isEmpty else { return [] }
        if records.count == 1 { return records }
        let recent = records.enumerated().sorted { left, right in
            left.element.createdAt == right.element.createdAt
                ? left.offset < right.offset
                : left.element.createdAt > right.element.createdAt
        }
        guard let query, !query.isEmpty, let embedding = NLEmbedding.sentenceEmbedding(for: .english) else {
            return recent.prefix(limit).map(\.element)
        }
        // Only revision 1 has been checked against NaturalLanguage's rounding near the cutoff.
        let useVectors = embedding.revision == 1
        let question = useVectors ? embedding.vector(for: query) : nil
        if !useVectors { vectors = RecordVectors() }
        let norm = question.map { sqrt(vDSP.dot($0, $0)) } ?? 0
        var scores: [Scored] = []
        // Distinct records can share text across categories and app scopes. Match exact model input bytes.
        var distances: [Data: Double] = [:]
        scores.reserveCapacity(recent.count)
        for (offset, entry) in recent.enumerated() {
            guard !Task.isCancelled else { return [] }
            let record = entry.element
            let key = Data(record.summary.utf8)
            if let distance = distances[key] {
                scores.append(Scored(record: record, distance: distance, offset: offset))
                continue
            }
            if let question, norm > 0, let vector = vectors.vector(for: record, embedding: embedding),
               vector.count == question.count {
                let distance = 1 - vDSP.dot(question, vector) / (norm * sqrt(vDSP.dot(vector, vector)))
                if distance.isFinite {
                    distances[key] = distance
                    scores.append(Scored(record: record, distance: distance, offset: offset))
                    continue
                }
            }
            let distance = embedding.distance(between: query, and: record.summary)
            scores.append(Scored(record: record, distance: distance, offset: offset))
        }
        guard !Task.isCancelled else { return [] }
        scores.sort(by: isBetter)
        guard norm > 0 else { return scores.prefix(limit).map(\.record) }

        // NaturalLanguage rounds differently from vDSP. Resolve close neighbors on both sides of the cutoff.
        var start = 0
        while start < min(limit, scores.count) {
            var end = start + 1
            while end < scores.count, scores[end].distance - scores[end - 1].distance < 0.00001 {
                end += 1
            }
            if end > start + 1 {
                var exact: [Data: Double] = [:]
                for index in start..<end {
                    guard !Task.isCancelled else { return [] }
                    let score = scores[index]
                    let key = Data(score.record.summary.utf8)
                    let distance = exact[key] ?? embedding.distance(between: query, and: score.record.summary)
                    exact[key] = distance
                    scores[index] = Scored(record: score.record, distance: distance, offset: score.offset)
                }
                scores[start..<end].sort(by: isBetter)
            }
            start = end
        }
        guard !Task.isCancelled else { return [] }
        return scores.prefix(limit).map(\.record)
    }

    private static func isBetter(_ left: Scored, than right: Scored) -> Bool {
        left.distance == right.distance ? left.offset < right.offset : left.distance < right.distance
    }

    @discardableResult
    public func wipe() -> Bool {
        guard persist(configuration: configuration, records: [], includeMarkdown: false) else {
            return false
        }
        records.removeAll()
        guard let fileURL else { return true }
        let directory = fileURL.deletingLastPathComponent()
        do {
            for fileURL in [
                directory.appendingPathComponent("PROFILE.md"),
                directory.appendingPathComponent("VOLATILE.md"),
            ] where fileManager.fileExists(atPath: fileURL.path) {
                try fileManager.removeItem(at: fileURL)
            }
        } catch {
            persistenceIssue = .removeFailed(path: directory.path, reason: error.localizedDescription)
            return false
        }
        persistenceIssue = nil
        return true
    }

    public func snapshot() -> [MemoryRecord] {
        records
    }

    private func persist(
        configuration: MemoryConfiguration,
        records: [MemoryRecord],
        includeMarkdown: Bool
    ) -> Bool {
        guard let fileURL else {
            persistenceIssue = nil
            return true
        }
        if writesBlocked {
            if fileManager.fileExists(atPath: fileURL.path) {
                return false
            }
            writesBlocked = false
        }

        let directory = fileURL.deletingLastPathComponent()
        do {
            try fileManager.createDirectory(at: directory, withIntermediateDirectories: true)
        } catch {
            persistenceIssue = .createDirectoryFailed(path: directory.path, reason: error.localizedDescription)
            return false
        }

        let payload = PersistedMemory(configuration: configuration, records: records)
        let data: Data
        do {
            data = try JSONEncoder().encode(payload)
        } catch {
            persistenceIssue = .encodeFailed(path: fileURL.path, reason: error.localizedDescription)
            return false
        }

        if includeMarkdown {
            do {
                try writeMarkdown(records: records, directory: directory, fileName: "PROFILE.md", title: "Perry profile", filter: { $0.category == .preference })
                try writeMarkdown(records: records, directory: directory, fileName: "VOLATILE.md", title: "Perry volatile context", filter: { $0.category != .preference })
            } catch let error as PersistenceError {
                persistenceIssue = error
                return false
            } catch {
                persistenceIssue = .writeFailed(path: directory.path, reason: error.localizedDescription)
                return false
            }
        }

        do {
            if fileManager.fileExists(atPath: fileURL.path) {
                let backupURL = fileURL.appendingPathExtension("backup")
                if fileManager.fileExists(atPath: backupURL.path) {
                    try fileManager.removeItem(at: backupURL)
                }
                try fileManager.copyItem(at: fileURL, to: backupURL)
            }
            try data.write(to: fileURL, options: .atomic)
            persistenceIssue = nil
            return true
        } catch {
            persistenceIssue = .writeFailed(path: fileURL.path, reason: error.localizedDescription)
            return false
        }
    }

    private func writeMarkdown(
        records: [MemoryRecord],
        directory: URL,
        fileName: String,
        title: String,
        filter: (MemoryRecord) -> Bool
    ) throws {
        let body = Self.markdown(for: records.filter(filter), title: title)
        do {
            try Data(body.utf8).write(
                to: directory.appendingPathComponent(fileName),
                options: .atomic
            )
        } catch {
            throw PersistenceError.writeFailed(
                path: directory.appendingPathComponent(fileName).path,
                reason: error.localizedDescription
            )
        }
    }

    private static func decode(_ data: Data) throws -> (
        configuration: MemoryConfiguration,
        records: [MemoryRecord]
    ) {
        let decoder = JSONDecoder()
        let marker = try decoder.decode(MemoryVersionMarker.self, from: data)
        if marker.containsVersion {
            guard let version = marker.version else {
                throw MemoryPersistenceValidationError.missingVersion
            }
            guard version == PersistedMemory.currentVersion else {
                throw MemoryPersistenceValidationError.unsupportedVersion(version)
            }
            let persisted = try decoder.decode(PersistedMemory.self, from: data)
            return (persisted.configuration, persisted.records)
        }
        let legacy = try decoder.decode(LegacyPersistedMemory.self, from: data)
        return (legacy.configuration, legacy.records)
    }

    private static func markdown(for records: [MemoryRecord], title: String) -> String {
        let body = records.sorted { $0.createdAt < $1.createdAt }.map { record in
            let app = record.appBundleID.map { " · \($0)" } ?? ""
            let summary = record.summary
                .replacingOccurrences(of: "\r", with: " ")
                .replacingOccurrences(of: "\n", with: " ")
            return "- [\(record.category.rawValue)\(app)] \(summary)"
        }
        return "# \(title)\n\n" + (body.isEmpty ? "" : body.joined(separator: "\n") + "\n")
    }
}

private struct PersistedMemory: Codable {
    static let currentVersion = 1

    let version: Int
    let configuration: MemoryConfiguration
    let records: [MemoryRecord]

    init(configuration: MemoryConfiguration, records: [MemoryRecord]) {
        version = Self.currentVersion
        self.configuration = configuration
        self.records = records
    }
}

private struct LegacyPersistedMemory: Codable {
    let configuration: MemoryConfiguration
    let records: [MemoryRecord]
}

private struct MemoryVersionMarker: Decodable {
    let containsVersion: Bool
    let version: Int?

    private enum CodingKeys: String, CodingKey {
        case version
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        containsVersion = container.contains(.version)
        version = try container.decodeIfPresent(Int.self, forKey: .version)
    }
}

private enum MemoryPersistenceValidationError: Error, LocalizedError {
    case missingVersion
    case unsupportedVersion(Int)

    var errorDescription: String? {
        switch self {
        case .missingVersion:
            return "memory persistence envelope has no version"
        case .unsupportedVersion(let version):
            return "unsupported memory persistence version \(version)"
        }
    }
}
