import AppKit
import XCTest
@testable import PerryOverlay

@MainActor
final class OverlayDismissTests: XCTestCase {
    func testScreenChangeFollowsAShownOverlayAndLeavesADismissedOneHidden() async throws {
        try XCTSkipIf(NSScreen.screens.isEmpty, "needs a display")
        let manager = OverlayWindowManager()
        let state = PerryCursorState()
        manager.showOverlay(onScreens: NSScreen.screens, state: state)
        try await screensChanged()
        XCTAssertTrue(manager.isShowingOverlay())

        manager.fadeOutAndHideOverlay(duration: 0)
        try await screensChanged()
        XCTAssertFalse(state.overlayVisible)
    }

    private func screensChanged() async throws {
        NotificationCenter.default.post(name: NSApplication.didChangeScreenParametersNotification, object: NSApp)
        try await Task.sleep(for: .milliseconds(100))
    }
}
