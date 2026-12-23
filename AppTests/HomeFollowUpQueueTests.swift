import XCTest
import PerryBrain
@testable import Perry

@MainActor
final class HomeFollowUpQueueTests: XCTestCase {
    private var model: HomeModel!
    private var sent: [String] = []
    private var stopped: [UUID] = []
    private var accepting = true
    private var staged: [PerryThread.WaitingInput] = []
    private var removed: [UUID] = []
    private var sentIDs: [UUID?] = []
    private let thread = UUID()

    override func setUp() async throws {
        model = HomeModel()
        sent = []
        stopped = []
        accepting = true
        staged = []
        removed = []
        sentIDs = []
        model.threads = [PerryThread(id: thread)]
        model.onQueueFollowUp = { [unowned self] _, input in staged.append(input) }
        model.onRemoveWaitingInput = { [unowned self] _, id in removed.append(id) }
        model.onSend = { [unowned self] _, text, id in
            guard accepting else { return false }
            sent.append(text)
            sentIDs.append(id)
            model.pendingQuestions[thread] = .init(text: text, turnIndex: 0)
            return true
        }
        model.onStop = { [unowned self] in stopped.append($0) }
    }

    private func finish(_ outcome: AgentFinish) {
        model.turnEnded(threadID: thread, finish: outcome)
        model.pendingQuestions[thread] = nil
    }

    func testASuggestionOnlyFillsAnEmptyDraftAndNeverSends() {
        model.suggest("Give me an example.", in: thread)
        model.suggest("Replace the draft", in: thread)
        XCTAssertEqual(model.drafts[thread], "Give me an example.")
        XCTAssertTrue(sent.isEmpty)
        XCTAssertTrue(staged.isEmpty)
    }

    func testFollowUpWhileWorkingWaitsAndSendsWhenTheTurnCompletes() {
        model.send(threadID: thread, text: "first")
        model.draftChanged(threadID: thread, draft: "second")
        model.send(threadID: thread, text: "second")
        XCTAssertEqual(sent, ["first"])
        XCTAssertEqual(model.queuedFollowUps[thread]?.map(\.text), ["second"])
        XCTAssertEqual(model.drafts[thread], "")
        finish(.completed)
        XCTAssertEqual(sent, ["first", "second"])
        XCTAssertNil(model.queuedFollowUps[thread])
    }

    func testStopPausesTheQueueUntilTheUserSendsIt() throws {
        model.send(threadID: thread, text: "first")
        model.send(threadID: thread, text: "second")
        model.stop(threadID: thread)
        XCTAssertEqual(stopped, [thread])
        finish(.interrupted)
        XCTAssertEqual(sent, ["first"])
        XCTAssertTrue(model.pausedQueues.contains(thread))
        let queued = try XCTUnwrap(model.queuedFollowUps[thread]?.first)
        model.sendQueuedNow(threadID: thread, id: queued.id)
        XCTAssertEqual(sent, ["first", "second"])
        XCTAssertFalse(model.pausedQueues.contains(thread))
    }

    func testARejectedSendKeepsTheMessageQueued() {
        model.send(threadID: thread, text: "first")
        model.send(threadID: thread, text: "second")
        accepting = false
        finish(.completed)
        XCTAssertEqual(sent, ["first"])
        XCTAssertEqual(model.queuedFollowUps[thread]?.map(\.text), ["second"])
        accepting = true
        model.sendQueuedFollowUps()
        XCTAssertEqual(sent, ["first", "second"])
        XCTAssertNil(model.queuedFollowUps[thread])
    }

    func testAnInterruptedThreadDoesNotReceiveQueuedWork() {
        var thread = PerryThread(id: self.thread)
        thread.pendingTurn = .init(id: UUID(), question: "first", startedAt: Date())
        model.threads = [thread]
        model.pendingQuestions[self.thread] = .init(text: "first", turnIndex: 0)
        model.send(threadID: self.thread, text: "second")
        model.pendingQuestions[self.thread] = nil
        XCTAssertEqual(sent, [])
    }
}
