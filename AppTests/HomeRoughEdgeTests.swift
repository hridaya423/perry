import AppKit
import Combine
import SwiftUI
import XCTest
import PerryBrain
@testable import Perry

@MainActor
final class HomeRoughEdgeTests: XCTestCase {
    func testRefusedDoStartKeepsTheDraftAndMode() throws {
        let session = SessionController()
        let controller = AppController.testing(directory: try directory(), session: session)
        try session.wake()
        try session.startAsk(AskSessionState(id: UUID(), startedAt: Date(), question: "What is on screen?"))
        let model = controller.subsystems.homeController.homeModel
        model.composerMode = .task
        model.updateNewDraft("tidy my desktop")
        model.onStartConversation?("tidy my desktop")
        XCTAssertEqual(model.composerMode, .task)
        XCTAssertEqual(model.newConversationDraft, "tidy my desktop")
        XCTAssertNotNil(model.composerNotice)
        XCTAssertTrue(model.pendingQuestions.isEmpty)
        model.updateNewDraft("tidy my desktop now")
        XCTAssertNil(model.composerNotice)
    }
}
