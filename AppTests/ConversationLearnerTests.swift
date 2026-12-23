@testable import Perry
import PerryBrain
import PerryGuide
import XCTest

@MainActor
final class ConversationLearnerTests: XCTestCase {
    func testTitleCleaning() {
        XCTAssertEqual(ConversationLearner.cleanTitle("\"Figma starter plan.\""), "Figma starter plan")
        XCTAssertEqual(ConversationLearner.cleanTitle("Title: Quarterly sales report\nextra"), "Quarterly sales report")
        XCTAssertNil(ConversationLearner.cleanTitle("This is far too long to be a sensible sidebar title for anyone"))
        XCTAssertNil(ConversationLearner.cleanTitle(""))
    }

    func testARequestMadeOnceCostsNoSecondModelCall() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let threads = ThreadStore(directory: directory.appendingPathComponent("Threads")), question = "Open the calendar and show me next week, please"
        let thread = try await threads.appendTurn(to: UUID(), question: question, answer: "Done.")
        var asked = 0
        let learner = ConversationLearner(
            complete: { _ in asked += 1; return "Next week" }, threads: threads,
            memory: MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: false)), remembered: { _, _ in }, titled: {}
        )
        learner.turnCompleted(threadID: thread.id, question: question, answer: "Done.")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(asked, 0)
    }

    func testComingBackGetsATitleAndNewFactsAreRemembered() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let threads = ThreadStore(directory: directory.appendingPathComponent("Threads"))
        let memory = MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: true))
        let question = "I want to learn figma. My manager Sam wants a mockup by Friday."
        let thread = try await threads.appendTurn(to: UUID(), question: "How do people usually learn to design with figma?", answer: "By copying a screen.")
        try await threads.appendTurn(to: thread.id, question: question, answer: "Start with frames.")
        var remembered: [MemoryRecord] = []
        let titled = expectation(description: "titled")
        let learned = expectation(description: "learned")
        let learner = ConversationLearner(
            complete: { prompt in
                prompt.contains("title") && !prompt.contains("facts")
                    ? "Learning Figma"
                    : #"{"facts": [{"text": "Manager is Sam", "kind": "person", "subject": "manager"}, {"text": "Mockup due Friday", "kind": "event", "subject": "mockup", "days": 5}]}"#
            },
            threads: threads, memory: memory,
            remembered: { _, records in remembered = records; learned.fulfill() },
            titled: { titled.fulfill() }
        )
        learner.turnCompleted(threadID: thread.id, question: question, answer: "Start with frames.")
        await fulfillment(of: [titled, learned], timeout: 5)
        let title = await threads.thread(id: thread.id)?.title
        XCTAssertEqual(title, "Learning Figma")
        XCTAssertEqual(remembered.map(\.summary), ["Manager is Sam", "Mockup due Friday"])
        XCTAssertNil(remembered[0].expiresAt)
        XCTAssertNotNil(remembered[1].expiresAt)
    }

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
