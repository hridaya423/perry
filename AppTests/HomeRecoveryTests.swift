import AppKit
import XCTest
import SwiftUI
import PerryBrain
@testable import Perry

@MainActor
final class HomeRecoveryTests: XCTestCase {
    func testHomeFollowUpSaveFailurePreservesAcceptedTextAndCannotDispatch() async throws {
        let root = try directory()
        let store = ThreadStore(directory: root)
        let thread = try await store.upsert(PerryThread(draft: "Original follow-up"))
        let home = HomeController()
        home.threadStore = store
        home.homeModel.threads = [thread]
        var dispatched = false
        home.answerProvider = { _, _, _ in dispatched = true; return .completed }
        try FileManager.default.removeItem(at: root)
        try Data("Unavailable directory".utf8).write(to: root)
        home.homeModel.send(threadID: thread.id, text: "Original follow-up")
        home.homeModel.drafts[thread.id] = "A different draft"
        await home.joinAll()
        XCTAssertFalse(dispatched)
        XCTAssertEqual(home.homeModel.unsavedInputs.map(\.request.text), ["Original follow-up"])
        XCTAssertTrue(home.homeModel.pendingQuestions.isEmpty)
        try FileManager.default.removeItem(at: root)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        home.homeModel.onRetryInputSave?(try XCTUnwrap(home.homeModel.unsavedInputs.first?.id))
        await home.joinInputSaves()
        let saved = await ThreadStore(directory: root).thread(id: thread.id)
        XCTAssertEqual(saved?.waitingInputs?.first?.text, "Original follow-up")
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertFalse(dispatched)
        XCTAssertEqual(home.homeModel.drafts[thread.id], "A different draft")
    }

    func testWaitingRequestRestoresWithoutSendingOrOverwritingOtherDrafts() async throws {
        let store = ThreadStore(directory: try directory())
        let threadID = UUID()
        let input = PerryThread.WaitingInput(text: "Show me how to save this document")
        try await store.stageInput(input, to: threadID)
        let home = HomeController()
        home.threadStore = store
        home.homeModel.threads = await store.list()
        home.homeModel.newConversationDraft = "Welcome draft"
        var sent = false
        home.answerProvider = { _, _, _ in sent = true; return .completed }
        home.homeModel.drafts[threadID] = "Unrelated draft"
        home.homeModel.onRestoreWaitingInput?(threadID, input.id)
        XCTAssertEqual(home.homeModel.drafts[threadID], "Unrelated draft")
        home.homeModel.drafts[threadID] = ""
        home.homeModel.onRestoreWaitingInput?(threadID, input.id)
        XCTAssertEqual(home.homeModel.drafts[threadID], input.text)
        home.homeModel.drafts[threadID] = "Edited during the save"
        let restored = await pollUntil { home.homeModel.threads.first?.waitingInputs?.isEmpty == true }
        XCTAssertTrue(restored)
        XCTAssertEqual(home.homeModel.drafts[threadID], "Edited during the save")
        XCTAssertEqual(home.homeModel.newConversationDraft, "Welcome draft")
        XCTAssertFalse(sent)
        let saved = await store.thread(id: threadID)
        XCTAssertEqual(saved?.draft, input.text)
        XCTAssertNil(saved?.pendingTurn)
    }

    private func queuedHome(_ store: ThreadStore, thread: PerryThread) -> HomeController {
        let home = HomeController()
        home.threadStore = store
        home.homeModel.threads = [thread]
        home.homeModel.workingThreads = [thread.id]
        return home
    }

    func testQueuedFollowUpsAreStagedHiddenFromRecoveryAndRecoverableAfterRelaunch() async throws {
        let store = ThreadStore(directory: try directory())
        let thread = try await store.upsert(PerryThread())
        let home = queuedHome(store, thread: thread)
        home.homeModel.send(threadID: thread.id, text: "second")
        home.homeModel.send(threadID: thread.id, text: "third")
        await home.joinInputSaves()
        let saved = await store.thread(id: thread.id)
        XCTAssertEqual(saved?.waitingInputs?.map(\.text), ["second", "third"])
        XCTAssertEqual(saved?.waitingInputs?.map(\.id), home.homeModel.queuedFollowUps[thread.id]?.map(\.id))
        XCTAssertTrue(home.homeModel.threads.first?.waitingInputs?.isEmpty == true)
        XCTAssertEqual(home.homeModel.queuedFollowUps[thread.id]?.map(\.text), ["second", "third"])
        let relaunched = HomeController()
        relaunched.threadStore = store
        await relaunched.refreshThreads()
        XCTAssertEqual(relaunched.homeModel.threads.first?.waitingInputs?.map(\.text), ["second", "third"])
        XCTAssertNil(relaunched.homeModel.queuedFollowUps[thread.id])
    }

    func testTerminationJoinWaitsForStagedFollowUpsAndDrafts() async throws {
        let store = ThreadStore(directory: try directory())
        let thread = try await store.upsert(PerryThread())
        let home = queuedHome(store, thread: thread)
        home.homeModel.send(threadID: thread.id, text: "queued before quit")
        home.homeModel.updateNewDraft("draft before quit")

        await home.joinPendingWrites()

        let saved = await store.thread(id: thread.id)
        XCTAssertEqual(saved?.waitingInputs?.map(\.text), ["queued before quit"])
        let welcome = try await store.welcomeDraft()
        XCTAssertEqual(welcome, "draft before quit")
    }

    func testErasureLeavesNoQueuedOrStagedFollowUps() async throws {
        let root = try directory()
        let store = ThreadStore(directory: root)
        let thread = try await store.upsert(PerryThread())
        let home = queuedHome(store, thread: thread)
        home.homeModel.send(threadID: thread.id, text: "second")
        await home.joinInputSaves()
        try FileManager.default.removeItem(at: root)
        await home.reloadAfterErasure()
        XCTAssertTrue(home.homeModel.queuedFollowUps.isEmpty)
        XCTAssertTrue(home.homeModel.threads.isEmpty)
        let reopened = await ThreadStore(directory: root).list()
        XCTAssertTrue(reopened.flatMap { $0.waitingInputs ?? [] }.isEmpty)
    }

    func testStopBeforeProviderDispatchPreservesDraftAndPreventsRun() async throws {
        let store = ThreadStore(directory: try directory())
        let thread = try await store.upsert(PerryThread(draft: "Do not lose this request"))
        let home = HomeController()
        home.threadStore = store
        home.homeModel.threads = [thread]
        var dispatched = false
        home.answerProvider = { _, _, _ in dispatched = true; return .completed }
        home.homeModel.send(threadID: thread.id, text: thread.draft)
        home.homeModel.onStop?(thread.id)
        XCTAssertTrue(home.homeModel.stoppingThreads.contains(thread.id))
        let settled = await pollUntil { home.homeModel.pendingQuestions.isEmpty }
        XCTAssertTrue(settled)
        XCTAssertFalse(dispatched)
        XCTAssertTrue(home.homeModel.stoppingThreads.isEmpty)
        XCTAssertEqual(home.homeModel.draft(for: thread), "Do not lose this request")
        let saved = await store.thread(id: thread.id)
        XCTAssertTrue(saved?.turns.isEmpty == true)
    }

    func testClosingInterruptedTaskPreservesInputAndNeverExecutesIt() async throws {
        let root = try directory()
        let store = ThreadStore(directory: root)
        let id = UUID()
        _ = try await store.beginTurn(to: id, question: "Rename these files")
        try await store.setDraft("A separate follow-up", for: id)
        let home = HomeController()
        home.threadStore = store
        var dispatched = 0
        home.answerProvider = { _, _, _ in dispatched += 1; return .completed }
        home.openHome(selection: .thread(id))
        let loaded = await pollUntil { home.homeModel.threads.first?.pendingTurn != nil }
        XCTAssertTrue(loaded)
        home.homeModel.streamingAnswers[id] = "I renamed one file before stopping."
        home.homeModel.onResolveInterrupted?(id)
        let reconciled = await pollUntil { home.homeModel.threads.first?.turns.count == 1 }
        XCTAssertTrue(reconciled)
        let saved = await ThreadStore(directory: root).thread(id: id)
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertEqual(saved?.turns.first?.question, "Rename these files")
        XCTAssertEqual(saved?.turns.first?.answer, "I renamed one file before stopping.")
        XCTAssertEqual(saved?.turns.first?.outcome, .interrupted)
        XCTAssertEqual(saved?.draft, "A separate follow-up")
        XCTAssertEqual(dispatched, 0)
    }
}
