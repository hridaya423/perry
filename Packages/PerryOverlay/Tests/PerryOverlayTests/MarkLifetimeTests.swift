import XCTest
@testable import PerryOverlay

final class MarkLifetimeTests: XCTestCase {
    func testAMarkGoesAwayAfterItsDuration() {
        let state = PerryCursorState()
        state.visualGuidanceOverlays = [.ringMark(around: CGRect(x: 0, y: 0, width: 20, height: 20), duration: 0.3)]
        let gone = expectation(description: "expired")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
            XCTAssertTrue(state.visualGuidanceOverlays.isEmpty)
            gone.fulfill()
        }
        wait(for: [gone], timeout: 2)
    }
}
