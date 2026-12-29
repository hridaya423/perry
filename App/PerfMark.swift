import Foundation
import OSLog

enum PerfMark {
    private static let signposter = OSSignposter(subsystem: "app.perry", category: "latency")

    private static let journal = ProcessInfo.processInfo.environment["PERRY_PERFORMANCE_EVENT_LOG"].flatMap {
        $0.hasPrefix("/") ? PerformanceMarkerJournal(destination: URL(filePath: $0).appendingPathExtension("markers.jsonl")) : nil
    }

    static var isRecording: Bool { journal != nil }

    static func flush() { journal?.flush() }

    static func mark(_ name: StaticString, runID: UUID? = nil) {
        signposter.emitEvent(name)
        if journal != nil { write(name.description, runID: runID) }
    }

    static func markDynamic(_ name: String) {
        write(name)
    }

    static func write(_ name: String, runID: UUID? = nil) {
        journal?.record(name: name, runID: runID, capturedAt: Date())
    }

    /// A compositor frame can be delivered just before its scheduled display time.
    static func display(_ name: String, runID: UUID, presentationNS: UInt64) {
        guard let journal else { return }
        let delta = (Double(presentationNS) - Double(DispatchTime.now().uptimeNanoseconds)) / 1e9
        guard (-5...0.25).contains(delta) else { return }
        journal.record(name: name, runID: runID, capturedAt: Date(timeIntervalSinceNow: delta), uptimeNS: presentationNS)
    }

    static func write(_ name: String, runID: UUID, atUptimeNS stamp: UInt64) {
        guard let journal else { return }
        let now = DispatchTime.now().uptimeNanoseconds
        guard stamp > 0, stamp <= now else { return }
        journal.record(name: name, runID: runID, capturedAt: Date(timeIntervalSinceNow: -Double(now - stamp) / 1e9), uptimeNS: stamp)
    }
}

private struct PerformanceMarker {
    let name: String
    let capturedAt: Date
    var runID: UUID? = nil
    var uptimeNS: UInt64? = nil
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
        var lines = Data()
        for marker in batch {
            guard let line = try? encoder.encode(MarkerLine(name: marker.name, runID: marker.runID, capturedAt: timestamp.string(from: marker.capturedAt), uptimeNS: marker.uptimeNS)) else { continue }
            lines.append(line)
            lines.append(0x0A)
        }
        if !FileManager.default.fileExists(atPath: destination.path) { FileManager.default.createFile(atPath: destination.path, contents: nil) }
        guard let file = try? FileHandle(forWritingTo: destination) else { return }
        defer { try? file.close() }
        _ = try? file.seekToEnd()
        try? file.write(contentsOf: lines)
    }
}
