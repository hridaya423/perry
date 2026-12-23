import AppKit
import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class NotchDialogTests: XCTestCase {
    func testNavigationDismissalCancelsWithoutAction() {
        let presentation = NotchPresentation()
        var runs = 0
        var clears = 0
        let dialog = NotchDialog(
            title: "Disconnect?",
            actions: [NotchDialog.Action("Disconnect", role: .destructive) { runs += 1 }],
            presentation: presentation,
            onClearSource: { clears += 1 })
        dialog.present()
        presentation.dismissCurrent()
        XCTAssertEqual(runs, 0)
        XCTAssertEqual(clears, 1)
        XCTAssertFalse(presentation.contains(dialog.id))
    }
}
