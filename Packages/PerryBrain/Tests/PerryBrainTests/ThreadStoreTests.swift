import XCTest
@testable import PerryBrain

final class ThreadStoreTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
    }

    private func store() -> ThreadStore {
        ThreadStore(directory: directory)
    }

    func testVersionOneIsBackedUpBeforeWaitingInputMigration() async throws {
        let store = store()
        let thread = PerryThread(draft: "Existing draft", turns: [.init(question: "Earlier", answer: "Saved")])
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        let payload = try JSONSerialization.jsonObject(with: encoder.encode(thread))
        let original = try JSONSerialization.data(withJSONObject: ["schemaVersion": 1, "conversation": payload])
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent("\(thread.id.uuidString).json")
        try original.write(to: file)
        let input = PerryThread.WaitingInput(text: "Guide me")
        try await store.stageInput(input, to: thread.id)
        XCTAssertEqual(try Data(contentsOf: directory.appendingPathComponent("migration-backups/\(thread.id.uuidString)-v1.json")), original)
        let saved = await ThreadStore(directory: directory).thread(id: thread.id)
        XCTAssertEqual(saved?.draft, thread.draft)
        XCTAssertEqual(saved?.turns.first?.answer, "Saved")
        XCTAssertEqual(saved?.waitingInputs?.first?.id, input.id)
        XCTAssertNil(saved?.pendingTurn)
        let record = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any])
        XCTAssertEqual(record["schemaVersion"] as? Int, 2)
        try await store.delete(id: thread.id)
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("migration-backups/\(thread.id.uuidString)-v1.json").path))
    }

    func testWaitingInputSurvivesRestartWithoutReplacingDraftOrStartingWork() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        let store = ThreadStore(directory: directory)
        let thread = try await store.upsert(PerryThread(draft: "Separate draft"))
        let input = PerryThread.WaitingInput(text: "show me how to save")
        try await store.stageInput(input, to: thread.id)
        let restarted = ThreadStore(directory: directory)
        let saved = await restarted.thread(id: thread.id)
        XCTAssertEqual(saved?.draft, "Separate draft")
        XCTAssertEqual(saved?.waitingInputs?.map(\.id), [input.id])
        XCTAssertEqual(saved?.waitingInputs?.map(\.text), [input.text])
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertTrue(saved?.turns.isEmpty == true)
        do {
            try await restarted.restoreWaitingInput(input.id, from: thread.id)
            XCTFail("Restoration overwrote another draft")
        } catch ThreadStoreError.draftOccupied {}
        try await restarted.setDraft("", for: thread.id)
        try await restarted.restoreWaitingInput(input.id, from: thread.id)
        let restored = await ThreadStore(directory: directory).thread(id: thread.id)
        XCTAssertEqual(restored?.draft, input.text)
        XCTAssertTrue(restored?.waitingInputs?.isEmpty == true)
        XCTAssertNil(restored?.pendingTurn)
    }

    func testLegacyConversationIsBackedUpBeforeFirstVersionedWrite() async throws {
        let original = PerryThread(title: "Existing conversation", turns: [.init(question: "Remember Cedar", answer: "Cedar")])
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        let legacy = try encoder.encode(original)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent("\(original.id.uuidString).json")
        try legacy.write(to: file)
        let s = store()
        let loaded = await s.thread(id: original.id)
        XCTAssertEqual(loaded?.turns.first?.question, "Remember Cedar")
        try await s.setDraft("A follow-up", for: original.id)
        let backup = directory.appendingPathComponent("migration-backups/\(original.id.uuidString)-legacy.json")
        XCTAssertEqual(try Data(contentsOf: backup), legacy)
        let record = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any])
        XCTAssertEqual(record["schemaVersion"] as? Int, 2)
        let restored = await store().thread(id: original.id)
        XCTAssertEqual(restored?.draft, "A follow-up")
        XCTAssertEqual(restored?.turns.count, 1)
        try await s.delete(id: original.id)
        XCTAssertFalse(FileManager.default.fileExists(atPath: backup.path))
        let deleted = await store().thread(id: original.id)
        XCTAssertNil(deleted)
    }

    func testFutureRecordIsPreservedAndCannotBeOverwritten() async throws {
        let id = UUID()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent("\(id.uuidString).json")
        let original = Data(#"{"schemaVersion":99,"conversation":{}}"#.utf8)
        try original.write(to: file)
        let s = store()
        let issues = await s.readIssues()
        XCTAssertEqual(issues.count, 1)
        do {
            _ = try await s.upsert(PerryThread(id: id))
            XCTFail("Expected unsupported record rejection")
        } catch {}
        XCTAssertEqual(try Data(contentsOf: file), original)
    }

    func testCorruptRecordIsReportedAndCannotBeOverwritten() async throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let id = UUID()
        let file = directory.appendingPathComponent("\(id.uuidString).json")
        let original = Data("not json".utf8)
        try original.write(to: file)
        let s = store()
        let valid = try await s.appendTurn(to: UUID(), question: "Still available", answer: "Yes")
        let threads = await s.list()
        XCTAssertEqual(threads.map(\.id), [valid.id])
        let issues = await s.readIssues()
        XCTAssertEqual(issues.map { $0.file.lastPathComponent }, [file.lastPathComponent])
        do {
            _ = try await s.beginTurn(to: id, question: "Do not replace the original")
            XCTFail("Unreadable records must be preserved")
        } catch {}
        XCTAssertEqual(try Data(contentsOf: file), original)
    }

    func testPendingTurnSurvivesRestartAndPreventsAnotherRun() async throws {
        let id = UUID()
        let initial = store()
        let history = (1...200).map { PerryThread.Turn(question: "Task \($0)", answer: "Saved \($0)") }
        try await initial.upsert(PerryThread(id: id, turns: history))
        let input = PerryThread.WaitingInput(text: "Rename the selected files")
        try await initial.stageInput(input, to: id)
        let restarted = store()
        let thread = try await restarted.beginTurn(to: id, question: input.text, runID: input.id, waitingInputID: input.id)
        let reloaded = store()
        let current = await reloaded.thread(id: id)
        XCTAssertEqual(current?.turns.map(\.answer), history.map(\.answer))
        XCTAssertEqual(current?.waitingInputs?.count, 0)
        let pending = current?.pendingTurn
        XCTAssertEqual(pending?.id, thread.pendingTurn?.id)
        XCTAssertEqual(pending?.question, thread.pendingTurn?.question)
        do {
            _ = try await reloaded.beginTurn(to: id, question: "Do it again")
            XCTFail("An unreconciled task must not run again")
        } catch ThreadStoreError.unfinishedTurn {}
        do {
            _ = try await initial.beginTurn(to: id, question: input.text, runID: input.id, waitingInputID: input.id)
            XCTFail("An older window started the pending task twice")
        } catch ThreadStoreError.contextChanged {}
        try await reloaded.finishTurn(to: id, runID: input.id, answer: "Saved", outcome: .completed)
        let finished = await store().thread(id: id)
        XCTAssertNil(finished?.pendingTurn)
        XCTAssertEqual(finished?.turns.count, history.count + 1)
    }

    func testFinishingTurnPersistsOutcomeOnceAndPreservesNewDraft() async throws {
        let s = store()
        let id = UUID()
        let thread = try await s.beginTurn(to: id, question: "Summarize this")
        let runID = try XCTUnwrap(thread.pendingTurn?.id)
        try await s.setDraft("Now make it shorter", for: id)
        try await s.finishTurn(to: id, runID: runID, answer: "Summary", outcome: .completed)
        let saved = await store().thread(id: id)
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertEqual(saved?.turns.count, 1)
        XCTAssertEqual(saved?.turns.first?.outcome, .completed)
        XCTAssertEqual(saved?.draft, "Now make it shorter")
        do {
            try await s.finishTurn(to: id, runID: runID, answer: "Duplicate", outcome: .completed)
            XCTFail("A finished run must not append a second result")
        } catch ThreadStoreError.runMismatch {}
    }

    func testOnlyFinishedOneOffsAreRemoved() async throws {
        let store = store(), day: TimeInterval = 86_400, now = Date(timeIntervalSince1970: 1_800_000_000)
        let start = now - 60 * day, turn = PerryThread.Turn(question: "Open Mail", answer: "Done")
        func add(_ title: String, created: Double, used: Double, draft: String = "", perryID: String? = nil, turns: Int = 1) async throws {
            try await store.upsert(PerryThread(title: title, createdAt: now - created * day, updatedAt: now - used * day, perryID: perryID, draft: draft, turns: Array(repeating: turn, count: turns)))
        }
        try await add("old one-off", created: 40, used: 40)
        try await add("new one-off", created: 5, used: 5)
        try await add("came back", created: 40, used: 40, turns: 2)
        try await add("draft", created: 40, used: 40, draft: "And then")
        try await add("a perry's", created: 40, used: 40, perryID: "helper")
        try await add("from before the limit", created: 90, used: 90)
        let removed = await store.removeOneOffs(createdAfter: start, unusedSince: now - 30 * day)
        XCTAssertEqual(removed, 1)
        let kept = await ThreadStore(directory: directory).list().map(\.title)
        XCTAssertEqual(Set(kept), ["new one-off", "came back", "draft", "a perry's", "from before the limit"])
    }
}
