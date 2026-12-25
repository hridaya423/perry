import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class NotchPeekTests: XCTestCase {
    private func testController() throws -> (AppController, () -> Void) {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let controller = AppController.testing(directory: directory)
        let presentation = NotchPresentation.shared
        for entry in presentation.entries { presentation.remove(entry.id) }
        presentation.showsInteraction = true
        return (controller, {
            for entry in presentation.entries { presentation.remove(entry.id) }
            controller.collapseNotch()
            controller.subsystems.notchPresence.stop()
            try? FileManager.default.removeItem(at: directory)
        })
    }

    private func peekingController() async throws -> (AppController, () -> Void) {
        let made = try testController()
        made.0.showPeek()
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertTrue(made.0.sessionPanel.isVisible)
        return made
    }

    func testPeekStaysOpenWhileAnApprovalWaits() async throws {
        let (controller, cleanup) = try await peekingController()
        defer { cleanup() }
        NotchPresentation.shared.present(id: UUID(), priority: .approval, content: Text("Approve?"))
        XCTAssertEqual(controller.subsystems.notchPresence.onEndPreview?(), false)
        XCTAssertTrue(controller.sessionPanel.isVisible)
    }

    func testHoverOutDoesNotCancelAVoiceTurn() async throws {
        let (controller, cleanup) = try await peekingController()
        defer {
            controller.subsystems.talkSession.cancelClick()
            cleanup()
        }
        controller.subsystems.talkSession.startClick()
        XCTAssertEqual(controller.subsystems.talkSession.clickState, .requestingPermission)
        XCTAssertEqual(controller.subsystems.notchPresence.onEndPreview?(), true)
        XCTAssertEqual(controller.subsystems.talkSession.clickState, .requestingPermission)
    }

    func testNotchClosesWhenSetupEnds() async throws {
        let (controller, cleanup) = try testController()
        defer { cleanup() }
        controller.runOnboarding(force: true)
        let director = try XCTUnwrap(controller.onboarding.director)
        while director.beat != OnboardingDirector.Beat.allCases.last { director.skip() }
        try await Task.sleep(for: .milliseconds(300))
        director.skip()
        for _ in 0..<40 where controller.sessionPanel.expansion.open { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertFalse(controller.sessionPanel.expansion.open, "an empty black notch stayed on screen")
    }
}
