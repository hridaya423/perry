import AppKit
import Combine
import SwiftUI
import XCTest
import PerryBrain
@testable import Perry

@MainActor
final class HomeRoughEdgeTests: XCTestCase {
    func testRefusedDoStartKeepsTheDraft() throws {
        let session = SessionController()
        let controller = AppController.testing(directory: try directory(), session: session)
        try session.wake()
        try session.startAsk(AskSessionState(id: UUID(), startedAt: Date(), question: "What is on screen?"))
        let model = controller.subsystems.homeController.homeModel
        model.updateNewDraft("open my notes")
        model.onStartConversation?("open my notes")
        XCTAssertEqual(model.newConversationDraft, "open my notes")
        XCTAssertNotNil(model.composerNotice)
        XCTAssertTrue(model.pendingQuestions.isEmpty)
        model.updateNewDraft("open my notes now")
        XCTAssertNil(model.composerNotice)
    }

    func testSpeakingAfterTheNotchWentHomeContinuesTheSameChat() async throws {
        let home = HomeController()
        var thread = PerryThread(id: UUID())
        thread.turns = [.init(question: "open my notes", answer: "Done.", at: Date())]
        home.homeModel.threads = [thread]
        home.homeModel.sidebarSelection = .thread(thread.id)
        home.leavePage()
        while home.homeModel.sidebarSelection != nil { await Task.yield() }
        XCTAssertEqual(home.spokenThread(for: nil), thread.id)
    }
}
