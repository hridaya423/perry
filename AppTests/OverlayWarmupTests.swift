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

    func testRepeatedPresentationOfTheSameScreensEmitsOneFirstFrameSample() {
        guard let screen = NSScreen.screens.first else { return }
        let manager = OverlayWindowManager()
        let state = PerryCursorState()
        var samples: [String] = []
        manager.onSample = { metricID, _, _ in samples.append(metricID) }
        defer {
            manager.fadeOutAndHideOverlay(duration: 0)
            manager.onSample = nil
        }

        manager.showOverlay(onScreens: [screen], state: state)
        manager.showOverlay(onScreens: [screen], state: state)

        let drained = expectation(description: "first frame samples")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { drained.fulfill() }
        wait(for: [drained], timeout: 5)

        XCTAssertEqual(samples.filter { $0 == "overlay.first_frame_ms" }.count, 1)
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
