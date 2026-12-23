import AppKit
import XCTest
import PerryBrain
import PerryOverlay
@testable import Perry

@MainActor
final class TalkContextStoreTests: XCTestCase {
    func testAcceptInputSeparatesWindows() throws {
        let home = HomeController()
        let editorKey = TalkContextKey(processID: 7, windowID: 9)
        let browserKey = TalkContextKey(processID: 8, windowID: 4)
        let editor = home.acceptInput("what is this", contextKey: editorKey)
        let browser = home.acceptInput("what is this", contextKey: browserKey)
        XCTAssertNotEqual(editor.threadID, browser.threadID)
    }
}
