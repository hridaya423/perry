import AppKit
import XCTest
import PerryCore
import PerryGuide
import SwiftUI
@testable import Perry

@MainActor
final class InteractivePanelTests: XCTestCase {
    func testCompleteErasureCancellationDoesNotConfirm() async {
        let presentation = NotchPresentation.shared
        let originalOnPresent = presentation.onPresent
        presentation.onPresent = nil
        let confirmation = CompleteErasurePrompt.makeConfirmation()
        defer { presentation.onPresent = originalOnPresent }
        let waiting = Task { await confirmation.confirm() }
        for _ in 0..<100 where !presentation.contains(confirmation.requestID) { await Task.yield() }
        XCTAssertTrue(presentation.contains(confirmation.requestID))
        confirmation.cancel()
        let confirmed = await waiting.value
        XCTAssertFalse(confirmed)
        XCTAssertFalse(presentation.contains(confirmation.requestID))
    }
}
