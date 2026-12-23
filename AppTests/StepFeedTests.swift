@testable import Perry
import PerryBrain
import XCTest

final class StepFeedTests: XCTestCase {
    func testACallThatIsCutOffKeepsWhatCameWhole() async throws {
        let draft = ToolDraft(list: "steps")
        var feed = StepFeed(call: ToolCall(id: "a", name: "ui.do", arguments: .object([:])), draft: draft)
        draft.append(#"{"steps":["open Notes","key cm"#)
        draft.close(nil)
        try await feed.waitForEnd()
        XCTAssertEqual(feed.steps, [.open("Notes")])
        XCTAssertTrue(feed.isCut)
    }

    func testAStepThatCannotBeReadStopsTheRest() {
        let draft = ToolDraft(list: "steps")
        var feed = StepFeed(call: ToolCall(id: "a", name: "ui.do", arguments: .object([:])), draft: draft)
        draft.append(#"{"steps":["open Notes","juggle three balls","key cmd+n"]"#)
        XCTAssertThrowsError(try feed.refresh())
    }
}
