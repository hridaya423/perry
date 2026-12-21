import Foundation
import OSLog

enum PerfMark {
    private static let signposter = OSSignposter(subsystem: "app.perry", category: "latency")

    private static let journal = PerformanceSampleLog.configuredMarkerJournal()

    static func flush() { journal?.flush() }

    static func mark(_ name: StaticString) {
        signposter.emitEvent(name)
        write(name.description)
    }

    static func markDynamic(_ name: String) {
        write(name)
    }

    static func write(_ name: String, runID: UUID? = nil) {
        journal?.record(name: name, runID: runID, capturedAt: Date())
    }

    static func write(_ name: String, runID: UUID, atUptimeNS stamp: UInt64) {
        guard let journal else { return }
        let now = DispatchTime.now().uptimeNanoseconds
        guard stamp > 0, stamp <= now else { return }
        journal.record(name: name, runID: runID, capturedAt: Date(timeIntervalSinceNow: -Double(now - stamp) / 1e9), uptimeNS: stamp)
    }
}

struct PerformanceSample: Codable, Equatable, Sendable {
    let metricID: String
    let collector: String
    let unit: String
    let value: Double
    let scenario: String

    enum CodingKeys: String, CodingKey {
        case metricID = "metric_id"
        case collector
        case unit
        case value
        case scenario
    }
}

struct PerformanceMarker: Equatable, Sendable {
    let name: String
    let capturedAt: Date
    var runID: UUID? = nil
    var uptimeNS: UInt64? = nil
}

struct RealtimeTaskSnapshot: Codable, Equatable, Sendable {
    let sequence: Int
    let sessionGeneration: Int
    let utteranceGeneration: Int
    let active: Int
    let started: Int
    let finished: Int
    let activeByRole: [String: Int]
    let startedByRole: [String: Int]
    let finishedByRole: [String: Int]

    enum CodingKeys: String, CodingKey {
        case sequence
        case sessionGeneration = "session_generation"
        case utteranceGeneration = "utterance_generation"
        case active
        case started
        case finished
        case activeByRole = "active_by_role"
        case startedByRole = "started_by_role"
        case finishedByRole = "finished_by_role"
    }
}

private struct MarkerLine: Codable {
    let name: String
    let runID: UUID?
    let capturedAt: String
    var uptimeNS: UInt64? = nil

    enum CodingKeys: String, CodingKey {
        case name
        case uptimeNS = "uptime_ns"
        case runID = "run_id"
        case capturedAt = "captured_at"
    }
}

enum PerformanceLogFile {
    private static let writeLock = NSLock()

    static func lines(_ entries: [Data]) -> Data {
        var data = Data()
        data.reserveCapacity(entries.reduce(0) { $0 + $1.count + 1 })
        for entry in entries {
            data.append(entry)
            data.append(0x0A)
        }
        return data
    }

    static func append(_ data: Data, to destination: URL) throws {
        writeLock.lock()
        defer { writeLock.unlock() }
        if !FileManager.default.fileExists(atPath: destination.path) {
            guard FileManager.default.createFile(atPath: destination.path, contents: nil) else {
                throw CocoaError(.fileWriteUnknown)
            }
        }
        let handle = try FileHandle(forWritingTo: destination)
        do {
            try handle.seekToEnd()
            try handle.write(contentsOf: data)
            try handle.synchronize()
            try handle.close()
        } catch {
            try handle.close()
            throw error
        }
    }
}

final class PerformanceMarkerJournal: @unchecked Sendable {
    private let destination: URL
    private let capacity: Int
    private let batchSize: Int
    private let coalescingDelay: TimeInterval
    private let queue = DispatchQueue(label: "app.perry.perf-markers", qos: .utility)
    private let lock = NSLock()
    private var pending: [PerformanceMarker] = []

    init(destination: URL, capacity: Int = 4096, batchSize: Int = 128, coalescingDelay: TimeInterval = 0.05) {
        self.destination = destination
        self.capacity = max(1, capacity)
        self.batchSize = min(max(1, batchSize), self.capacity)
        self.coalescingDelay = coalescingDelay
    }

    var pendingCount: Int { lock.withLock { pending.count } }

    func record(name: String, runID: UUID? = nil, capturedAt: Date, uptimeNS: UInt64? = nil) {
        let count = lock.withLock {
            pending.append(PerformanceMarker(name: name, capturedAt: capturedAt, runID: runID, uptimeNS: uptimeNS ?? DispatchTime.now().uptimeNanoseconds))
            return pending.count
        }
        if count >= capacity {
            flush()
        } else if count == batchSize {
            queue.async { [self] in drain() }
        } else if count == 1 {
            queue.asyncAfter(deadline: .now() + coalescingDelay) { [weak self] in self?.drain() }
        }
    }

    func flush() { queue.sync { drain() } }

    private func drain() {
        let batch = lock.withLock {
            defer { pending = [] }
            return pending
        }
        guard !batch.isEmpty else { return }
        let timestamp = ISO8601DateFormatter()
        timestamp.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let entries = batch.compactMap { marker in
            try? encoder.encode(MarkerLine(name: marker.name, runID: marker.runID, capturedAt: timestamp.string(from: marker.capturedAt), uptimeNS: marker.uptimeNS))
        }
        try? PerformanceLogFile.append(PerformanceLogFile.lines(entries), to: destination)
    }
}

actor PerformanceSampleLog {
    private struct Entry: Codable {
        let metricID: String
        let collector: String
        let unit: String
        let value: Double
        let scenario: String
        let capturedAt: String

        enum CodingKeys: String, CodingKey {
            case metricID = "metric_id"
            case collector
            case unit
            case value
            case scenario
            case capturedAt = "captured_at"
        }
    }

    private struct TaskEntry: Codable {
        let sequence: Int
        let sessionGeneration: Int
        let utteranceGeneration: Int
        let active: Int
        let started: Int
        let finished: Int
        let activeByRole: [String: Int]
        let startedByRole: [String: Int]
        let finishedByRole: [String: Int]
        let capturedAt: String

        enum CodingKeys: String, CodingKey {
            case sequence
            case sessionGeneration = "session_generation"
            case utteranceGeneration = "utterance_generation"
            case active
            case started
            case finished
            case activeByRole = "active_by_role"
            case startedByRole = "started_by_role"
            case finishedByRole = "finished_by_role"
            case capturedAt = "captured_at"
        }

        init(snapshot: RealtimeTaskSnapshot, capturedAt: String) {
            sequence = snapshot.sequence
            sessionGeneration = snapshot.sessionGeneration
            utteranceGeneration = snapshot.utteranceGeneration
            active = snapshot.active
            started = snapshot.started
            finished = snapshot.finished
            activeByRole = snapshot.activeByRole
            startedByRole = snapshot.startedByRole
            finishedByRole = snapshot.finishedByRole
            self.capturedAt = capturedAt
        }
    }

    let fileURL: URL
    private let markerFileURL: URL
    private let taskFileURL: URL
    private let encoder: JSONEncoder
    private let timestamp: @Sendable () -> Date

    init(fileURL: URL, timestamp: @escaping @Sendable () -> Date = { Date() }) throws {
        guard fileURL.path.hasPrefix("/") else {
            throw CocoaError(.fileWriteInvalidFileName)
        }
        self.fileURL = fileURL.standardizedFileURL
        markerFileURL = PerformanceSampleLog.markerFileURL(for: fileURL)
        taskFileURL = fileURL.standardizedFileURL.appendingPathExtension("tasks.jsonl")
        self.timestamp = timestamp
        encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
    }

    static let shared = Result { try configured() }

    static func configured(environment: [String: String] = ProcessInfo.processInfo.environment) throws -> PerformanceSampleLog? {
        guard let path = environment["PERRY_PERFORMANCE_EVENT_LOG"]?.trimmingCharacters(in: .whitespacesAndNewlines),
              !path.isEmpty else { return nil }
        return try PerformanceSampleLog(fileURL: URL(fileURLWithPath: path))
    }

    static func markerFileURL(for fileURL: URL) -> URL {
        fileURL.standardizedFileURL.appendingPathExtension("markers.jsonl")
    }

    /// The buffered marker sink `PerfMark` writes through, configured from the same path.
    static func configuredMarkerJournal(environment: [String: String] = ProcessInfo.processInfo.environment) -> PerformanceMarkerJournal? {
        let log: PerformanceSampleLog?
        do {
            log = try configured(environment: environment)
        } catch {
            return nil
        }
        guard let log else { return nil }
        return PerformanceMarkerJournal(destination: markerFileURL(for: log.fileURL))
    }

    func append(_ sample: PerformanceSample) throws {
        let entry = Entry(
            metricID: sample.metricID,
            collector: sample.collector,
            unit: sample.unit,
            value: sample.value,
            scenario: sample.scenario,
            capturedAt: ISO8601DateFormatter().string(from: timestamp())
        )
        try append(encoder.encode(entry), to: fileURL)
    }

    func append(_ marker: PerformanceMarker) throws {
        let markerTimestamp = ISO8601DateFormatter()
        markerTimestamp.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let entry = MarkerLine(
            name: marker.name, runID: marker.runID,
            capturedAt: markerTimestamp.string(from: marker.capturedAt)
        )
        try append(encoder.encode(entry), to: markerFileURL)
    }

    func append(_ snapshot: RealtimeTaskSnapshot) throws {
        let taskTimestamp = ISO8601DateFormatter()
        taskTimestamp.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let entry = TaskEntry(snapshot: snapshot, capturedAt: taskTimestamp.string(from: timestamp()))
        try append(encoder.encode(entry), to: taskFileURL)
    }

    private func append(_ encodedEntry: Data, to destination: URL) throws {
        try PerformanceLogFile.append(PerformanceLogFile.lines([encodedEntry]), to: destination)
    }
}
