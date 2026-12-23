@testable import Perry
import PerryBrain
import XCTest

final class StepFeedTests: XCTestCase {
    func testAPlaceIsReadFromOneLine() throws {
        let click = try XCTUnwrap(Spot("click 412,310"))
        XCTAssertEqual([click.action], [.click])
        XCTAssertEqual(click.point, CGPoint(x: 412, y: 310))
        XCTAssertEqual(try XCTUnwrap(Spot("shift click 412, 310")).held, ["shift"])
        XCTAssertEqual(try XCTUnwrap(Spot("cmd+shift+click 4,5")).held, ["cmd", "shift"])
        XCTAssertEqual(try XCTUnwrap(Spot("click 3:12")).control, "3:12")
        XCTAssertEqual(try XCTUnwrap(Spot("doubleclick Report.pdf")).control, "Report.pdf")
        let scroll = try XCTUnwrap(Spot("scroll down 5 at 412,310"))
        XCTAssertEqual(scroll.direction, "down")
        XCTAssertEqual(scroll.amount, 5)
        XCTAssertEqual(scroll.point, CGPoint(x: 412, y: 310))
    }

    func testAClickOnANameIsAPress() {
        XCTAssertEqual(NamedStepsTool.parse("click Save"), [.press("Save")])
        XCTAssertEqual(NamedStepsTool.parse("press 7"), [.press("7")])
    }

    func testASpotSurvivesBeingToldAgain() throws {
        for line in ["click 412,310", "shift click 412,310", "doubleclick 3:12", "rightclick 4,5", "scroll down 5 at 412,310"] {
            let spot = try XCTUnwrap(Spot(line), line)
            XCTAssertEqual(Spot(spot.told), spot, line)
        }
    }

    func testStepsAreTakenAsTheyArrive() async throws {
        let draft = ToolDraft(list: "steps")
        var feed = StepFeed(call: ToolCall(id: "a", name: "ui.do", arguments: .object([:])), draft: draft)
        draft.append(#"{"steps":["open Notes","key cmd+n","write The harbour was quiet in the early mor"#)
        try feed.refresh()
        XCTAssertEqual(feed.steps, [.open("Notes"), .key("cmd+n")])
        XCTAssertEqual(feed.writing, "The harbour was quiet in the early mor")
        XCTAssertEqual(StepFeed.wholeWords(feed.writing ?? ""), "The harbour was quiet in the early")
        XCTAssertTrue(feed.isOpen)
        let rest = #"ning."],"say":"Done."}"#
        draft.append(rest)
        draft.close(ToolCall(id: "a", name: "ui.do", arguments: .object([
            "steps": .array([.string("open Notes"), .string("key cmd+n"), .string("write The harbour was quiet in the early morning.")]), "say": .string("Done."),
        ])))
        try await feed.waitForEnd()
        XCTAssertEqual(feed.steps, [.open("Notes"), .key("cmd+n"), .type("The harbour was quiet in the early morning.")])
        XCTAssertFalse(feed.isCut)
        XCTAssertEqual(feed.call.arguments["say"]?.stringValue, "Done.")
    }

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

    func testTextWithEscapesWaitsUntilItIsWhole() throws {
        let draft = ToolDraft(list: "steps")
        var feed = StepFeed(call: ToolCall(id: "a", name: "ui.do", arguments: .object([:])), draft: draft)
        draft.append(#"{"steps":["write \"A quoted line that is long enough to begin"#)
        try feed.refresh()
        XCTAssertNil(feed.writing)
    }

    func testALineBreakIsAKeyOfItsOwn() {
        XCTAssertEqual(CursorText.Cursor.keys("\n\nShe slept.\nMorning"), ["\n", "\n", "She slept.", "\n", "Morning"])
        XCTAssertEqual(CursorText.Cursor.keys("She slept."), ["She slept."])
    }
}
