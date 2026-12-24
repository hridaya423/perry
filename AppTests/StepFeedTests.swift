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

    func testOnlyAModelThatNeverStopsIsARunaway() throws {
        for (steps, isRunaway) in [(Array(repeating: "click 650,26", count: 40), true), (Array(repeating: "press Next", count: 30), false), (["press Next 400 times"], false), ((1...60).map { "press \($0)" }, false)] {
            let draft = ToolDraft(list: "steps")
            var feed = StepFeed(call: ToolCall(id: "a", name: "ui.do", arguments: .object([:])), draft: draft)
            draft.append(#"{"steps":["# + steps.map { "\"\($0)\"" }.joined(separator: ","))
            try feed.refresh()
            XCTAssertEqual(feed.isRunaway, isRunaway, steps[0])
        }
    }

    func testStepsInPlainWordsAreTakenAsTheyWereMeant() {
        for (reply, meant) in [
            ("click the red square\n2. write \"a \\\"b\\\"\\nc\"\ndone Drawn.", SightProvider.Reply.steps(["click the red square", "write a \"b\"\nc"], say: "Drawn.", replaces: false)),
            ("write \"1. e4 e5\" replaces true", .steps(["write 1. e4 e5"], say: "", replaces: true)),
            ("<step>key cmd+s</step>", .steps(["key cmd+s"], say: "", replaces: false)),
            ("done: It is 18.", .done("It is 18.")), ("done", .needsTools), ("I would look in the calendar.", .needsTools), ("tools", .needsTools),
        ] { XCTAssertEqual(SightProvider.Reply(reply), meant, reply) }
    }
}
