@testable import Perry
import PerryBrain
import PerryGuide
import XCTest

@MainActor
final class ConversationLearnerTests: XCTestCase {
    func testShortRequestsKeepTheirTitleAndLateGenerationPreservesUserEdits() async throws {
        XCTAssertTrue(ConversationLearner.isConciseTitle("Organize the receipts"))
        XCTAssertFalse(ConversationLearner.isConciseTitle("Please summarize these notes for the next board meeting"))
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let store = ThreadStore(directory: directory)
        let thread = try await store.appendTurn(to: UUID(), question: "Title me", answer: "Yes")
        try await store.setTitle("User choice", for: thread.id)
        let accepted = try await store.titleFirstTurn(thread.turns[0], in: thread.id, title: "Generated")
        XCTAssertFalse(accepted)
        let after = await store.thread(id: thread.id)
        XCTAssertEqual(after?.title, "User choice")
    }

    func testPausedMemoryLearnsNothing() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let threads = ThreadStore(directory: directory.appendingPathComponent("Threads"))
        let memory = MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: false))
        var asked = 0
        let learner = ConversationLearner(
            complete: { _ in asked += 1; return #"{"facts": [{"text": "Likes tea", "kind": "preference", "subject": "drink"}]}"# },
            threads: threads, memory: memory, remembered: { _, _ in XCTFail("memory is paused") }, titled: {}
        )
        learner.turnCompleted(threadID: UUID(), question: "hi", answer: "hello")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(asked, 0)
    }
}
