import AppKit
import XCTest
@testable import PerryOverlay

@MainActor
final class OverlayDismissTests: XCTestCase {
    override class func setUp() {
        super.setUp()
        // The standalone SwiftPM runner has no NSApp to post screen notifications from.
        MainActor.assumeIsolated { _ = NSApplication.shared }
    }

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

    func testShowingDuringAFadeOutLeavesTheOverlayOnScreen() async throws {
        try XCTSkipIf(NSScreen.screens.isEmpty, "needs a display")
        let manager = OverlayWindowManager()
        let state = PerryCursorState()
        manager.showOverlay(onScreens: NSScreen.screens, state: state)
        manager.fadeOutAndHideOverlay(duration: 0.2)
        try await Task.sleep(for: .milliseconds(50))
        manager.showOverlay(onScreens: NSScreen.screens, state: state)
        try await Task.sleep(for: .milliseconds(400))

        let overlays = NSApp.windows.filter { $0 is OverlayWindow && $0.isVisible }
        XCTAssertEqual(overlays.map(\.alphaValue), NSScreen.screens.map { _ in 1 })
        manager.fadeOutAndHideOverlay(duration: 0)
    }

    private func screensChanged() async throws {
        NotificationCenter.default.post(name: NSApplication.didChangeScreenParametersNotification, object: NSApp)
        try await Task.sleep(for: .milliseconds(100))
    }
}
