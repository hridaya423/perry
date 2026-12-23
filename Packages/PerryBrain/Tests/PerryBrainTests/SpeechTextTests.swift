import XCTest
@testable import PerryBrain

final class SpeechTextTests: XCTestCase {
    private func spoken(_ text: String, spellNumbers: Bool = false) -> String {
        var stream = SpeechText.Stream()
        return stream.next(text, spellNumbers: spellNumbers)
    }

    func testMarkdownBecomesPlainSentences() {
        let text = "## Next steps\n- Review the **outline**\n- Share `notes.md`\n\n```swift\nlet x = 1\n```"
        XCTAssertEqual(spoken(text), "Next steps. Review the outline. Share notes.md.")
    }
}

final class SpeechTextStreamTests: XCTestCase {
    func testCodeFenceSpanningStreamedChunksIsSilent() {
        var stream = SpeechText.Stream()
        XCTAssertEqual(stream.next("Here is the fix."), "Here is the fix.")
        XCTAssertEqual(stream.next("```swift"), "")
        XCTAssertEqual(stream.next("let total = items.count"), "")
        XCTAssertEqual(stream.next("```"), "")
        XCTAssertEqual(stream.next("Run it again."), "Run it again.")
    }
}
