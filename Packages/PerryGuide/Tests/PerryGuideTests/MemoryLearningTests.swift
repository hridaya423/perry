import NaturalLanguage
import XCTest
@testable import PerryGuide

final class MemoryLearningTests: XCTestCase {
    private func store() -> MemoryStore {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        return MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: true))
    }

    func testNewerFactReplacesTheSameSubject() async {
        let memory = store()
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Manager is Sam", subject: "manager"))
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Manager is Priya", subject: "manager"))
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Works at Acme", subject: "employer"))
        let summaries = await memory.snapshot().map(\.summary)
        XCTAssertEqual(summaries, ["Manager is Priya", "Works at Acme"])
    }

    func testExpiredFactsLeaveThePrompt() async {
        let memory = store()
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Launch was last week", expiresAt: Date().addingTimeInterval(-60)))
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Prefers short answers"))
        let context = await memory.promptContext(appBundleID: nil)
        XCTAssertEqual(context, "- [aboutYou] Prefers short answers")
    }

    func testRelevantFactsComeFirst() {
        let records = [
            MemoryRecord(category: .pastSession, summary: "Booked a dentist appointment", createdAt: Date()),
            MemoryRecord(category: .pastSession, summary: "Wrote the quarterly sales report in Numbers", createdAt: Date().addingTimeInterval(-100)),
        ]
        let ranked = MemoryStore.ranked(records, query: "update the sales spreadsheet")
        XCTAssertEqual(ranked.first?.summary, "Wrote the quarterly sales report in Numbers")
    }

    func testRankedOrderStaysSortedByOneScorePerRecord() {
        let records = [
            MemoryRecord(category: .pastSession, summary: "Booked a dentist appointment", createdAt: Date(timeIntervalSince1970: 300)),
            MemoryRecord(category: .pastSession, summary: "Wrote the quarterly sales report in Numbers", createdAt: Date(timeIntervalSince1970: 200)),
            MemoryRecord(category: .pastSession, summary: "Rearranged the desktop icons", createdAt: Date(timeIntervalSince1970: 100)),
        ]
        let query = "update the sales spreadsheet"
        let ranked = MemoryStore.ranked(records, query: query)
        XCTAssertEqual(ranked.count, records.count)
        XCTAssertEqual(Set(ranked.map(\.id)), Set(records.map(\.id)))
        guard let embedding = NLEmbedding.sentenceEmbedding(for: .english) else { return }
        let distances = ranked.map { embedding.distance(between: query, and: $0.summary) }
        XCTAssertEqual(distances, distances.sorted())
    }

    func testEqualScoresKeepRecencyTieBreak() {
        let older = MemoryRecord(category: .pastSession, summary: "same words", createdAt: Date(timeIntervalSince1970: 100))
        let newer = MemoryRecord(category: .pastSession, summary: "same words", createdAt: Date(timeIntervalSince1970: 200))
        let ranked = MemoryStore.ranked([older, newer], query: "same words")
        XCTAssertEqual(ranked.map(\.id), [newer.id, older.id])
    }

    func testStandingRecordsFillTheLimitWithoutRanking() async {
        let memory = store()
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Works at Acme", subject: "employer"))
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Manager is Priya", subject: "manager"))
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Prefers short answers", subject: "style"))
        _ = await memory.remember(MemoryRecord(category: .pastSession, summary: "Wrote the quarterly sales report"))

        let context = await memory.promptContext(appBundleID: nil, query: "quarterly sales report", limit: 2)

        let lines = context?.components(separatedBy: "\n") ?? []
        XCTAssertEqual(lines.count, 2)
        XCTAssertFalse(lines.contains { $0.contains("quarterly sales report") })
        XCTAssertTrue(lines.allSatisfy { $0.contains("aboutYou") })
    }

    func testPartialStandingLeavesOnlyTheRemainingSlots() async {
        let memory = store()
        _ = await memory.remember(MemoryRecord(category: .aboutYou, summary: "Works at Acme", subject: "employer"))
        for index in 1...3 {
            _ = await memory.remember(MemoryRecord(category: .pastSession, summary: "Session \(index)"))
        }

        let context = await memory.promptContext(appBundleID: nil, limit: 2)

        let lines = context?.components(separatedBy: "\n") ?? []
        XCTAssertEqual(lines.count, 2)
        XCTAssertTrue(lines[0].contains("Works at Acme"))
    }

    func testMemoryStaysSmallAndDropsWhatIsOver() {
        let now = Date(timeIntervalSince1970: 1_800_000_000), day: TimeInterval = 86_400
        func record(_ category: MemoryRecord.Category, _ summary: String, age: Double, expires: Double? = nil) -> MemoryRecord {
            MemoryRecord(category: category, summary: summary, createdAt: now - age * day, expiresAt: expires.map { now + $0 * day })
        }
        var records = [record(.aboutYou, "likes tea", age: 400), record(.aboutYou, "is in Rome", age: 3, expires: -1), record(.pastSession, "long ago", age: 31, expires: -1)]
        records += (0..<80).map { record(.pastSession, "\($0)", age: 20 - Double($0) / 10) }
        let kept = MemoryStore.tidied(records, at: now)
        XCTAssertEqual(kept.count, 51)
        XCTAssertEqual(kept.first?.summary, "likes tea")
        XCTAssertEqual(kept[1].summary, "30", "the newest stay, in the order they came")
        XCTAssertEqual(kept.last?.summary, "79")
    }

    func testTheSameTaskIsRememberedOnce() async {
        let memory = MemoryStore(storageDirectory: nil, configuration: .init(enabled: true))
        for _ in 0..<5 { await memory.remember(MemoryRecord(category: .pastSession, appBundleID: "com.apple.mail", summary: "Opened the inbox")) }
        let count = await memory.snapshot().count
        XCTAssertEqual(count, 1)
    }
}
