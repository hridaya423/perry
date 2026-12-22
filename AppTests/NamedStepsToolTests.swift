import PerryBrain
@testable import Perry
import XCTest

final class NamedStepsToolTests: XCTestCase {
    private func control(_ label: String, _ role: String = "AXButton", value: String? = nil) -> VerifiedControl {
        VerifiedControl(id: label + role, role: role, label: label, value: value, enabled: true, frame: CGRect(x: 0, y: 200, width: 20, height: 20))
    }

    func testStepsAreReadTheWayModelsWriteThem() {
        XCTAssertEqual(NamedStepsTool.parse("open Font Book"), [.open("Font Book")])
        XCTAssertEqual(NamedStepsTool.parse("Press \"View as List\""), [.press("View as List")])
        XCTAssertEqual(NamedStepsTool.parse("click Stopwatch"), [.press("Stopwatch")])
        XCTAssertEqual(NamedStepsTool.parse("type turn water into wine into Search"), [.press("Search"), .type("turn water into wine")])
        XCTAssertEqual(NamedStepsTool.parse("type hello"), [.type("hello")])
        XCTAssertEqual(NamedStepsTool.parse("menu View > Show Path Bar"), [.menu("View > Show Path Bar")])
        XCTAssertEqual(NamedStepsTool.parse("menu Scientific"), [.menu("Scientific")])
        XCTAssertEqual(NamedStepsTool.parse("type \"milk\neggs\""), [.type("milk\neggs")])
        XCTAssertEqual(NamedStepsTool.parse("type \"walk into town\""), [.type("walk into town")], "quotes say there is no field")
        XCTAssertEqual(NamedStepsTool.parse("type \"Ada\" into \"Name\""), [.press("Name"), .type("Ada")])
        XCTAssertEqual(NamedStepsTool.parse("key cmd+b"), [.key("cmd+b")])
        XCTAssertEqual(NamedStepsTool.parse("key Return"), [.key("Return")])
        for wrong in ["key b", "key banana", "key hyper+x", "", "press", "scroll down", "wait 2 seconds"] { XCTAssertNil(NamedStepsTool.parse(wrong), wrong) }
    }

    func testWhatTheModelTypesIsAllowedButSecretsAreNot() {
        let screen = [control("Search", "AXTextField.AXSearchField"), control("Name", "AXTextField"), control("Password", "AXTextField"), control("Send")]
        func batch(_ text: String) -> OnePlan.Batch? {
            let steps = NamedStepsTool.parse(text) ?? []
            return OnePlan.batch(steps, goal: NamedStepsTool.goal(steps), in: screen)
        }
        XCTAssertEqual(batch("type Trip ideas into Name")?.typed, "Trip ideas")
        XCTAssertEqual(batch("type rent into Search")?.fields, ["Search"])
        XCTAssertNil(batch("press Send"), "sending is left to a step the user can see")
        XCTAssertNil(batch("type hunter2 into Password"))
    }

    func testTheWindowIsDescribedInFewWords() {
        let text = NamedStepsTool.describe([
            control("Grid", "AXRadioButton", value: "1"), control("List", "AXRadioButton", value: "0"),
            control("Search", "AXTextField.AXSearchField", value: "menlo"), control("Password", "AXTextField", value: "hunter2"),
            control("Title", "AXStaticText", value: "12 fonts"), control("Title", "AXStaticText", value: "12 fonts"),
        ], app: "Font Book", title: "All Fonts")
        XCTAssertTrue(text.hasPrefix("In front: Font Book, “All Fonts”\n"), text)
        XCTAssertTrue(text.contains("Grid (on) | List (off)"), text)
        XCTAssertTrue(text.contains("Search = menlo"), text)
        XCTAssertTrue(text.hasSuffix("text: 12 fonts"), text)
        XCTAssertFalse(text.contains("hunter2"))
    }

    func testKeysAreReadByName() {
        func flags(_ text: String) -> CGEventFlags? { Keys.parse(text).map { CGEventFlags(rawValue: $0.flags) } }
        XCTAssertEqual(flags("cmd+shift+s"), [.maskCommand, .maskShift])
        XCTAssertEqual(Keys.parse("Down Arrow")?.name, "down")
        XCTAssertEqual(Keys.parse("page down")?.name, "pagedown")
        XCTAssertEqual(flags("Escape"), [])
        XCTAssertNil(Keys.parse("shift+a"), "a capital letter is text")
    }

    func testTheModelIsToldWhatTheDocumentSays() {
        XCTAssertTrue(NamedStepsTool.told(" \n").contains("empty document"))
        XCTAssertTrue(NamedStepsTool.told("Order more ink").hasSuffix("Order more ink"))
        XCTAssertFalse(NamedStepsTool.told("My password is hunter2").contains("hunter2"))
        XCTAssertLessThan(NamedStepsTool.told(String(repeating: "word ", count: 2000)).utf8.count, 2200)
    }

    func testATableKeepsItsRowsTogether() {
        func row(_ id: String, _ label: String) -> VerifiedControl { .init(id: id, role: "AXRow", label: label, value: nil, enabled: true, frame: CGRect(x: 0, y: 0, width: 90, height: 20)) }
        let text = NamedStepsTool.describe(
            [row("1", "Blender"), row("2", "Perry"), row("3", "Inbox"), control("Blender", "AXStaticText", value: "Blender"), control("CPU Load", "AXStaticText", value: "CPU Load")],
            app: "Activity Monitor", title: "", cells: .init(columns: ["Process Name", "% CPU"], rows: ["1": ["Blender", "31.2"], "2": ["Perry", "4.0"], "3": ["Inbox"]], selected: ["2", "3"]))
        XCTAssertEqual(text, "In front: Activity Monitor\nlist row: Inbox (selected)\nlist rows (Process Name | % CPU):\nBlender | 31.2\nPerry | 4.0 (selected)\ntext: CPU Load")
    }

    func testAPictureIsSentWhenWordsWontDo() {
        let full = NamedStepsTool.View(text: String(repeating: "Inbox | ", count: 60))
        XCTAssertTrue(full.willDo(for: "Which process is using the most memory?"))
        for goal in ["What colour is the car?", "How does this look?", "Describe the chart"] { XCTAssertFalse(full.willDo(for: goal), goal) }
        XCTAssertFalse(NamedStepsTool.View(text: "In front: Preview").willDo(for: "Who painted it?"))
        XCTAssertFalse(NamedStepsTool.View(text: full.text, isReadable: false).willDo(for: "How many are there?"))
    }

    @MainActor func testIdsAreSentWhenPerryMayPoint() {
        for goal in ["How do I export this?", "Where is the share button?", "Show me the timer"] { XCTAssertTrue(AgentCoordinator.mayPoint(goal), goal) }
        for goal in ["How many typefaces are there?", "Which process uses the most memory?", "Click Save and tell me what it says"] { XCTAssertFalse(AgentCoordinator.mayPoint(goal), goal) }
    }

    func testMenuNamesIgnoreTheEllipsis() {
        XCTAssertEqual(MenuCommand.key("Export as PDF…"), MenuCommand.key("export as pdf..."))
        XCTAssertNotEqual(MenuCommand.key("Save"), MenuCommand.key("Save As…"))
    }
}
