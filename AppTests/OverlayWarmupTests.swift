import AppKit
import XCTest
import PerryOverlay
@testable import Perry

@MainActor
final class OverlayWarmupTests: XCTestCase {
    func testStreamPublishesFirstDeltaAndFlushesOnlyTheNewestPendingText() async {
        var shown: [String] = []
        let preview = AnswerPreview(interval: .seconds(1)) { shown.append($0) }
        preview.submit("A")
        for index in 1...1500 { preview.submit("A + \(index)") }
        XCTAssertEqual(shown, ["A"])
        preview.flush()
        preview.flush()
        XCTAssertEqual(shown, ["A", "A + 1500"])
    }

    func testWarmUpPreparesOneDisplayWithoutBuildingContent() {
        guard let screen = NSScreen.screens.first else { return }
        let manager = OverlayWindowManager()
        let state = PerryCursorState()

        manager.warmRenderPipeline(state: state, on: screen)

        XCTAssertEqual(manager.preparedScreenCount, 1, "warmup must not iterate connected displays")
        XCTAssertEqual(manager.contentScreenCount, 0, "the SwiftUI surface waits for the first frame")
        XCTAssertFalse(manager.isShowingOverlay())
    }

    func testFirstPresentationBuildsContentThatWarmupDeferred() {
        guard let screen = NSScreen.screens.first else { return }
        let manager = OverlayWindowManager()
        let state = PerryCursorState()
        manager.warmRenderPipeline(state: state, on: screen)
        defer { manager.fadeOutAndHideOverlay(duration: 0) }

        manager.showOverlay(onScreens: [screen], state: state)

        XCTAssertEqual(manager.preparedScreenCount, 1)
        XCTAssertEqual(manager.contentScreenCount, 1)
        XCTAssertEqual(manager.presentedScreenCount, 1)
        XCTAssertTrue(manager.isShowingOverlay())
    }

    func testHidingClearsThePresentedDisplays() {
        guard let screen = NSScreen.screens.first else { return }
        let manager = OverlayWindowManager()
        let state = PerryCursorState()
        manager.showOverlay(onScreens: [screen], state: state)
        XCTAssertEqual(manager.presentedScreenCount, 1)

        manager.fadeOutAndHideOverlay(duration: 0)

        XCTAssertEqual(manager.presentedScreenCount, 0)
        XCTAssertEqual(manager.preparedScreenCount, 1, "the geometry stays warm for the next invocation")
    }
}
