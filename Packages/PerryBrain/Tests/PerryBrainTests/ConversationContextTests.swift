import XCTest
@testable import PerryBrain

final class ConversationContextTests: XCTestCase {
    private func fixture() throws -> (URL, ThreadStore) {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        return (root, ThreadStore(directory: root))
    }

    private func longThread() -> PerryThread {
        PerryThread(turns: (0..<10).map { index in
            .init(question: "Question \(index): " + String(repeating: "q", count: 190), answer: String(repeating: "a", count: 200))
        })
    }

    func testSummarySurvivesRestartAndRetainsSourceTurns() async throws {
        let (root, store) = try fixture()
        let original = longThread()
        _ = try await store.upsert(original)
        let thread = try await store.beginTurn(to: original.id, question: "Continue")
        let runID = try XCTUnwrap(thread.pendingTurn?.id)
        let provider = ScriptedProvider(responses: Array(repeating: [.textDelta("Remember Cedar; the previous rename was interrupted."), .done(.endTurn)], count: 20))
        let messages = try await ConversationContext.prepare(thread: thread, question: "Continue", runID: runID, store: store, provider: provider, historyByteLimit: 2_048)
        XCTAssertEqual(messages.last, .user([.text("Continue")]))
        XCTAssertTrue(provider.requests.allSatisfy { $0.tools.isEmpty })
        let savedThread = await ThreadStore(directory: root).thread(id: thread.id)
        let restored = try XCTUnwrap(savedThread)
        XCTAssertEqual(restored.turns.count, original.turns.count)
        XCTAssertEqual(restored.turns.map(\.question), original.turns.map(\.question))
        XCTAssertEqual(restored.contextSummary?.sourceTurnCount, 7)
        let unused = ScriptedProvider(responses: [])
        let repeated = try await ConversationContext.prepare(thread: restored, question: "Continue", runID: runID, store: store, provider: unused, historyByteLimit: 2_048)
        XCTAssertEqual(repeated, messages)
        XCTAssertTrue(unused.requests.isEmpty)
    }

    func testIncompleteSummaryDoesNotReplaceSavedContext() async throws {
        let (_, store) = try fixture()
        let original = longThread()
        _ = try await store.upsert(original)
        let thread = try await store.beginTurn(to: original.id, question: "Continue")
        let provider = ScriptedProvider(responses: [[.textDelta("Unfinished"), .done(.maxTokens)]])
        do {
            _ = try await ConversationContext.prepare(thread: thread, question: "Continue", runID: XCTUnwrap(thread.pendingTurn?.id), store: store, provider: provider, historyByteLimit: 2_048)
            XCTFail("Incomplete summaries must not be used")
        } catch ConversationContextError.incompleteSummary {}
        let saved = await store.thread(id: thread.id)
        XCTAssertNil(saved?.contextSummary)
        XCTAssertEqual(saved?.turns, thread.turns)
        XCTAssertEqual(saved?.pendingTurn, thread.pendingTurn)
    }

    func testSourceEditInvalidatesSummaryButAppendingDoesNot() async throws {
        let (_, store) = try fixture()
        let original = longThread()
        _ = try await store.upsert(original)
        let thread = try await store.beginTurn(to: original.id, question: "Continue")
        try await store.saveContextSummary("Cedar", sourceTurns: Array(thread.turns.prefix(4)), to: thread.id, runID: XCTUnwrap(thread.pendingTurn?.id))
        let saved = await store.thread(id: thread.id)
        var edited = try XCTUnwrap(saved)
        edited.turns.append(.init(question: "New", answer: "More"))
        let appended = try await store.upsert(edited)
        XCTAssertNotNil(appended.contextSummary)
        edited.turns[0] = .init(question: "Correction", answer: "Birch")
        let provider = ScriptedProvider(responses: [])
        func recallsBirch(_ snapshot: PerryThread) async throws -> Bool {
            let prepared = try await ConversationContext.prepareDeferringSummary(
                thread: snapshot, question: "Birch tree", runID: XCTUnwrap(thread.pendingTurn?.id),
                store: store, provider: provider, historyByteLimit: 2_048
            )
            return prepared.messages.dropLast().contains { message in
                guard case .user(let parts) = message, case .text(let text)? = parts.first else { return false }
                return text.contains("Birch")
            }
        }
        let beforeEdit = try await recallsBirch(appended)
        XCTAssertFalse(beforeEdit)
        let corrected = try await store.upsert(edited)
        let afterEdit = try await recallsBirch(corrected)
        XCTAssertTrue(afterEdit)
        XCTAssertNil(corrected.contextSummary)
        do {
            try await store.saveContextSummary("Stale Cedar", sourceTurns: Array(thread.turns.prefix(4)), to: thread.id, runID: XCTUnwrap(thread.pendingTurn?.id))
            XCTFail("A stale summary must not be saved")
        } catch ThreadStoreError.contextChanged {}
    }
}
