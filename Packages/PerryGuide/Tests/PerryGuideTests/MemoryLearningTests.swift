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
}
