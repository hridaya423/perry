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

    func testTheCameraHidesNoWordsOfThePill() {
        func height(_ words: String, top: CGFloat) -> CGFloat {
            NSHostingView(rootView: NotchPill(content: .init(voice: words, isVoiceOn: true), top: top, minWidth: 277)).fittingSize.height
        }
        XCTAssertEqual(height("Go to my browser", top: 32), height("Go to my browser", top: 0) + 32)
        let long = "Can you go to my browser and then I want you to go to my Gmail and then I want you to look through and go to spam"
        XCTAssertTrue(NotchPill.newest(long).hasSuffix("look through and go to spam"))
        XCTAssertGreaterThan(height(long, top: 32), height("Go to my browser", top: 32))
    }
}
