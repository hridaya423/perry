import PerryBrain
import PerryCore
import PerryGuide
import XCTest
@testable import Perry

@MainActor
final class UpkeepTests: XCTestCase {
    override func tearDown() {
        PerryPreferences.$historyDays.reset()
        PerryPreferences.$historyLimitedSince.reset()
    }

    func testAOneTimeRequestLeavesNothingBehindInTheEnd() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("upkeep-\(UUID().uuidString)"), trash = folder.appendingPathComponent(".trash")
        try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let threads = ThreadStore(directory: folder.appendingPathComponent("Threads")), transcripts = TranscriptStore(directory: folder), activity = ActivityLog(storageDirectory: folder)
        let upkeep = Upkeep(threads: threads, transcripts: transcripts, activity: activity, memory: MemoryStore(storageDirectory: folder), trash: trash)
        let now = Date.now
        PerryPreferences.historyLimitedSince = now.timeIntervalSince1970 - 60
        try await threads.upsert(PerryThread(title: "Open Mail", turns: [.init(question: "Open Mail", answer: "Done")]))
        await transcripts.append(TranscriptEntry(sessionID: UUID(), request: "Open Mail", appBundleID: nil, summary: "", outcome: .completed, startedAt: now, finishedAt: now, steps: [], verified: nil))
        await activity.record(ActivityEntry(actionSummary: "opened Mail", targetAppBundleID: nil, tier: .green, outcome: .allowed, reversible: true))
        func left() async -> [Int] { [await threads.list().count, await transcripts.snapshot().count, await activity.snapshot().count] }

        await upkeep.run(at: now + 29 * 86_400)
        var count = await left()
        XCTAssertEqual(count, [1, 1, 1])
        PerryPreferences.historyDays = 0
        await upkeep.run(at: now + 900 * 86_400)
        count = await left()
        XCTAssertEqual(count, [1, 1, 1], "forever means forever")
        PerryPreferences.historyDays = 30
        await upkeep.run(at: now + 31 * 86_400)
        count = await left()
        XCTAssertEqual(count, [0, 0, 0])
    }
}
