import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class NotchPeekTests: XCTestCase {
    private func peekingController() async throws -> (AppController, () -> Void) {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let controller = AppController.testing(directory: directory)
        let presentation = NotchPresentation.shared
        for entry in presentation.entries { presentation.remove(entry.id) }
        presentation.showsInteraction = true
        controller.showPeek()
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertTrue(controller.sessionPanel.isVisible)
        return (controller, {
            for entry in presentation.entries { presentation.remove(entry.id) }
            controller.collapseNotch()
            controller.subsystems.notchPresence.stop()
            try? FileManager.default.removeItem(at: directory)
        })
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
}
