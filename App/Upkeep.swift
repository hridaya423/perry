import Foundation
import PerryBrain
import PerryCore
import PerryGuide

/// Once a day, removes what Perry wrote down by itself and nobody has needed since.
@MainActor
final class Upkeep {
    private let threads: ThreadStore?, transcripts: TranscriptStore, activity: ActivityLog, memory: MemoryStore, trash: URL?
    private let schedule = NSBackgroundActivityScheduler(identifier: "dev.perry.upkeep")

    init(threads: ThreadStore?, transcripts: TranscriptStore, activity: ActivityLog, memory: MemoryStore, trash: URL?) {
        (self.threads, self.transcripts, self.activity, self.memory, self.trash) = (threads, transcripts, activity, memory, trash)
    }

    /// macOS picks a moment when the Mac has nothing better to do.
    func start() {
        if PerryPreferences.historyLimitedSince == 0 { PerryPreferences.historyLimitedSince = Date.now.timeIntervalSince1970 }
        (schedule.repeats, schedule.interval, schedule.tolerance, schedule.qualityOfService) = (true, 86_400, 43_200, .background)
        schedule.schedule { [weak self] done in
            Task { @MainActor in
                await self?.run()
                done(.finished)
            }
        }
    }

    func run(at now: Date = .now) async {
        await memory.tidy(at: now)
        let days = PerryPreferences.historyDays, start = Date(timeIntervalSince1970: PerryPreferences.historyLimitedSince)
        guard days > 0, PerryPreferences.historyLimitedSince > 0 else { return }
        let cutoff = now.addingTimeInterval(-Double(days) * 86_400)
        await threads?.removeOneOffs(createdAfter: start, unusedSince: cutoff)
        await transcripts.removeEntries(startedAfter: start, finishedBefore: cutoff)
        await activity.removeEntries(from: start, to: cutoff)
        if let trash { await Self.handOver(trash, addedAfter: start, before: cutoff) }
    }

    /// These are the user's own files, which Perry kept so that it could undo a step. They go to the Trash, and are never deleted here.
    @concurrent private static func handOver(_ trash: URL, addedAfter start: Date, before cutoff: Date) async {
        let files = (try? FileManager.default.contentsOfDirectory(at: trash, includingPropertiesForKeys: [.addedToDirectoryDateKey])) ?? []
        for file in files {
            guard let added = try? file.resourceValues(forKeys: [.addedToDirectoryDateKey]).addedToDirectoryDate, added >= start, added < cutoff else { continue }
            try? FileManager.default.trashItem(at: file, resultingItemURL: nil)
        }
    }
}
