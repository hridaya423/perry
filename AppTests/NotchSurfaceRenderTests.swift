import AppKit
import SwiftUI
import XCTest
import PerryGuide
import PerryBrain
import PerryCore
import PerryOverlay
@testable import Perry

@MainActor
final class NotchSurfaceRenderTests: XCTestCase {
    func testAnswerLinksOnlyOpenTheWeb() {
        let answer = ConversationAnswer.format("[Invoice](file:///etc/hosts) and [Docs](https://example.com) and [App](x-apple.systempreferences:com.apple.preference)")
        XCTAssertEqual(answer.runs.compactMap(\.link), [URL(string: "https://example.com")!])
        XCTAssertEqual(String(answer.characters), "Invoice and Docs and App")
    }
}
