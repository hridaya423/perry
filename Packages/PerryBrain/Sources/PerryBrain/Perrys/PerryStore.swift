import Foundation

public struct RoutineSchedule: Codable, Sendable, Equatable {
    public enum Kind: Codable, Sendable, Equatable {
        case daily(hour: Int, minute: Int)
        case interval(TimeInterval)
        case once(Date)
    }

    public var kind: Kind
    public var consecutiveFailures: Int = 0
    public var paused = false
    public var lastRun: Date?

    public init(kind: Kind) { self.kind = kind }
}

public struct Perry: Codable, Sendable, Equatable, Identifiable {
    public var id: UUID
    public var name: String
    public var job: String
    public var threadID: String
    public var folderPath: String?
    public var schedule: RoutineSchedule?

    public init(id: UUID = UUID(), name: String, job: String,
                threadID: String, folderPath: String? = nil, schedule: RoutineSchedule? = nil) {
        self.id = id
        self.name = name
        self.job = job
        self.threadID = threadID
        self.folderPath = folderPath
        self.schedule = schedule
    }
}

public enum PerryNameGenerator {
    private static let keywordNames: [(keys: [String], name: String)] = [
        (["clean", "desktop", "tidy"], "Tidy Desk"),
        (["mail", "inbox", "email"], "Inbox Keeper"),
        (["watch", "monitor", "track"], "Quiet Watcher"),
        (["research", "news", "read"], "Morning Scout"),
        (["file", "organize", "sort"], "Shelf Sorter"),
        (["calendar", "schedule", "meeting"], "Day Planner"),
        (["backup", "sync"], "Copy Keeper"),
    ]

    private static let fallbackAdjectives = ["Bright", "Steady", "Quick", "Kind", "Calm"]
    private static let fallbackNouns = ["Helper", "Scout", "Keeper", "Runner", "Spotter"]

    public static func twoWordName(for job: String) -> String {
        let words = Set(job.lowercased().split { !$0.isLetter }.map(String.init))
        for entry in keywordNames where entry.keys.contains(where: words.contains) {
            return entry.name
        }
        var hasher = Hasher()
        hasher.combine(job)
        let h = abs(hasher.finalize())
        return "\(fallbackAdjectives[h % fallbackAdjectives.count]) \(fallbackNouns[(h / 97) % fallbackNouns.count])"
    }
}

public actor PerryStore {
    public static let changed = Notification.Name("dev.perry.schedules.changed")
    private let directory: URL

    public init(directory: URL) {
        self.directory = directory
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    public func perry(id: UUID) -> Perry? {
        guard let data = try? Data(contentsOf: fileURL(for: id)),
              let record = try? JSONDecoder().decode(Perry.self, from: data),
              record.id == id else { return nil }
        return record
    }

    public func list() -> [Perry] {
        let urls = (try? FileManager.default.contentsOfDirectory(
            at: directory, includingPropertiesForKeys: nil
        )) ?? []
        return urls
            .filter { $0.pathExtension == "json" }
            .compactMap { try? JSONDecoder().decode(Perry.self, from: Data(contentsOf: $0)) }
            .sorted { $0.name.localizedCompare($1.name) == .orderedAscending }
    }

    @discardableResult
    public func create(
        job: String, name: String? = nil, folderPath: String? = nil, schedule: RoutineSchedule? = nil
    ) throws -> Perry {
        let perry = Perry(
            name: name ?? PerryNameGenerator.twoWordName(for: job),
            job: job,
            threadID: UUID().uuidString,
            folderPath: folderPath,
            schedule: schedule
        )
        try write(perry)
        return perry
    }

    public func update(_ perry: Perry) throws {
        try write(perry)
    }

    public func recordRun(of original: Perry, succeeded: Bool, ranAt: Date) throws {
        guard let schedule = original.schedule, var current = perry(id: original.id), current == original else { return }
        current.schedule = RoutineDecisions.record(schedule, succeeded: succeeded, ranAt: ranAt)
        try write(current)
    }

    public func remove(id: UUID) throws {
        try FileManager.default.removeItem(at: fileURL(for: id))
        try? FileManager.default.removeItem(at: memoryURL(for: id))
        NotificationCenter.default.post(name: Self.changed, object: self)
    }

    public func memory(for id: UUID) -> String {
        (try? String(contentsOf: memoryURL(for: id), encoding: .utf8)) ?? ""
    }

    public func setMemory(_ text: String, for id: UUID) throws {
        let url = memoryURL(for: id)
        let tmp = directory.appendingPathComponent(".\(id.uuidString).memory.tmp")
        try text.write(to: tmp, atomically: true, encoding: .utf8)
        _ = try FileManager.default.replaceItemAt(url, withItemAt: tmp)
    }

    private func fileURL(for id: UUID) -> URL {
        directory.appendingPathComponent("\(id.uuidString).json")
    }

    private func memoryURL(for id: UUID) -> URL {
        directory.appendingPathComponent("\(id.uuidString).memory.md")
    }

    private func write(_ perry: Perry) throws {
        let data = try JSONEncoder.pretty.encode(perry)
        let tmp = directory.appendingPathComponent(".\(perry.id.uuidString).tmp")
        try data.write(to: tmp, options: .atomic)
        _ = try FileManager.default.replaceItemAt(fileURL(for: perry.id), withItemAt: tmp)
        NotificationCenter.default.post(name: Self.changed, object: self)
    }
}

private extension JSONEncoder {
    static var pretty: JSONEncoder {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return encoder
    }
}

public enum RoutineDecisions {
    public static let maxConsecutiveFailures = 3

    public static func shouldRun(
        _ s: RoutineSchedule, now: Date, isAwake: Bool, hasNetwork: Bool, cal: Calendar = .current
    ) -> Bool {
        guard isAwake, hasNetwork, !s.paused else { return false }
        guard let due = nextRun(s, now: now, cal: cal) else { return false }
        return due <= now
    }

    public static func record(_ s: RoutineSchedule, succeeded: Bool, ranAt: Date) -> RoutineSchedule {
        var copy = s
        copy.lastRun = ranAt
        if succeeded {
            copy.consecutiveFailures = 0
        } else {
            copy.consecutiveFailures += 1
            if copy.consecutiveFailures >= maxConsecutiveFailures { copy.paused = true }
        }
        return copy
    }

    public static func nextRun(_ s: RoutineSchedule, now: Date, cal: Calendar = .current) -> Date? {
        guard !s.paused else { return nil }
        switch s.kind {
        case .daily(let hour, let minute):
            var components = cal.dateComponents([.year, .month, .day], from: now)
            components.hour = hour
            components.minute = minute
            components.second = 0
            guard let todaySlot = cal.date(from: components) else { return nil }
            if let last = s.lastRun, last >= todaySlot {
                return cal.date(byAdding: .day, value: 1, to: todaySlot)
            }
            return todaySlot
        case .interval(let seconds):
            return (s.lastRun ?? .distantPast).addingTimeInterval(seconds)
        case .once(let date):
            return s.lastRun == nil ? date : nil
        }
    }
}
