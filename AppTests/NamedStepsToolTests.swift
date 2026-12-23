import PerryBrain
@testable import Perry
import XCTest

final class NamedStepsToolTests: XCTestCase {
    private func control(_ label: String, _ role: String = "AXButton", value: String? = nil) -> VerifiedControl {
        VerifiedControl(id: label + role, role: role, label: label, value: value, enabled: true, frame: CGRect(x: 0, y: 200, width: 20, height: 20))
    }

    func testStepsAreReadTheWayModelsWriteThem() {
        XCTAssertEqual(NamedStepsTool.parse("open Font Book"), [.open("Font Book")])
        XCTAssertEqual(NamedStepsTool.parse("cmd+z"), NamedStepsTool.parse("key cmd+z"))
        XCTAssertNotNil(NamedStepsTool.parse("cmd+z"))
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
        for wrong in ["key banana", "key hyper+x", "", "press", "scroll sideways", "wait 2 seconds"] { XCTAssertNil(NamedStepsTool.parse(wrong), wrong) }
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
        XCTAssertEqual(flags("shift+a"), .maskShift, "Blender adds things with this")
        XCTAssertEqual(Keys.parse("7")?.name, "7")
        XCTAssertEqual(Keys.parse("Numpad7")?.name, "numpad7")
        XCTAssertEqual(Keys.parse("num 7")?.name, "numpad7")
        XCTAssertEqual(Keys.parse("F3")?.name, "f3")
        XCTAssertEqual(Keys.parse("cmd++")?.name, "=")
        XCTAssertEqual(Keys.parse("cmd+-")?.name, "-")
        XCTAssertEqual(Keys.parse("period")?.name, ".")
        XCTAssertEqual(Keys.parse("cmd+plus"), Keys.parse("cmd++"))
        XCTAssertNil(Keys.parse("hello"))
        XCTAssertEqual(Keys.presses("cmd+= 3 times"), ["cmd+=", "cmd+=", "cmd+="])
        XCTAssertEqual(Keys.presses("Down x2"), ["Down", "Down"])
        XCTAssertEqual(Keys.presses("cmd+b"), ["cmd+b"])
        for wrong in ["cmd+x 10", "cmd+= 99 times", "cmd+= 0 times", "10 times", "hello 3 times"] { XCTAssertNil(Keys.presses(wrong), wrong) }
        XCTAssertNil(Keys.parse("cmd"))
        XCTAssertEqual(["delete", "cmd+x", "cmd+v", "Return", "a"].filter { Keys.parse($0)?.erases != true }, [])
        XCTAssertEqual(["cmd+c", "cmd+b", "down", "F3", "Escape"].filter { Keys.parse($0)?.erases == true }, [])
        XCTAssertEqual(["g", "Return", "numpad7", "down"].filter { Keys.parse($0)?.isPlain != true }, [])
        XCTAssertEqual(["cmd+a", "shift+down"].filter { Keys.parse($0)?.isPlain == true }, [], "What these select decides what the next key takes away")
    }

    func testALineBreakEscapedTwiceIsStillALineBreak() {
        XCTAssertEqual(NamedStepsTool.parse(#"type "12\n30\n8""#), [.type("12\n30\n8")])
        XCTAssertEqual(NamedStepsTool.parse(#"type print("a\nb")"#), [.type(#"print("a\nb")"#)])
    }

    func testQuotesEscapedTwiceAreStillQuotes() {
        XCTAssertEqual(NamedStepsTool.parse(#"type "display dialog \"hello there\"""#), [.type(#"display dialog "hello there""#)])
        XCTAssertEqual(NamedStepsTool.parse(#"type "say \"a \\\"b\\\" c\"""#), [.type(#"say "a \"b\" c""#)])
        XCTAssertEqual(NamedStepsTool.parse(#"type display dialog "hello""#), [.type(#"display dialog "hello""#)])
        XCTAssertEqual(NamedStepsTool.parse(#"type "a \ b""#), [.type(#"a \ b"#)])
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

    func testAButtonIsMeantBeforeAFileOfTheSameName() {
        func control(_ role: String, _ id: String) -> VerifiedControl { VerifiedControl(id: id, role: role, label: "New Document", value: nil, enabled: true, frame: CGRect(x: 0, y: 0, width: 80, height: 20)) }
        let button = control("AXButton", "b"), file = control("AXImage", "f"), row = control("AXRow", "r")
        XCTAssertEqual(OnePlan.control("New Document", for: "press New Document", in: [file, button, row])?.id, "b")
        XCTAssertNil(OnePlan.control("New Document", for: "press New Document", in: [file, row]))
        XCTAssertNil(OnePlan.control("New Document", for: "press New Document", in: [button, control("AXButton", "c")]))
    }

    func testAListWithoutRowsSaysSo() {
        let columns = [control("Process Name column"), control("% CPU column")]
        XCTAssertTrue(NamedStepsTool.describe(columns, app: "Activity Monitor", title: "", cells: .init(isEmptyList: true)).contains("still has no rows"))
        XCTAssertFalse(NamedStepsTool.describe(columns, app: "Activity Monitor", title: "").contains("still has no rows"))
        let tab = control("CPU", "AXRadioButton")
        XCTAssertEqual(OnePlan.control("% CPU", for: "press % CPU", in: columns + [tab])?.label, "% CPU column")
        XCTAssertEqual(OnePlan.control("CPU", for: "press CPU", in: columns + [tab])?.label, "CPU")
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

    func testASignThatNeedsShiftIsFoundOnItsKey() throws {
        let plain = try XCTUnwrap(Keys.key(for: "b")), sign = try XCTUnwrap(Keys.key(for: ">"))
        XCTAssertTrue(plain.1.isEmpty)
        XCTAssertTrue(sign.1.contains(.maskShift))
    }

    func testAnExtraFieldDoesNotRefuseTheWholeCall() {
        let call = JSONValue.object(["steps": .array([.string("press Save")]), "doneWhen": .string("Saved")])
        XCTAssertNil(PerryToolHost.validate(call, against: NamedStepsTool.schema.inputSchema))
    }

    func testControlsAnswerToTheirNumbers() {
        XCTAssertEqual(NamedStepsTool.parse("click 33:list style"), [.press("list style")])
        XCTAssertEqual(NamedStepsTool.parse("press [12] Save"), [.press("Save")])
        XCTAssertEqual(NamedStepsTool.parse("press 3 Days"), [.press("3 Days")])
        var seen = AgentObservationStore.Snapshot(index: ElementIndex(elements: []))
        XCTAssertNil(NamedStepsTool.numbered("12", in: seen, sawLatest: true), "nothing has been listed")
        seen.live = ScreenLiveViewToken(id: 7, windowID: 1, processID: 1, session: UUID())
        seen.liveNames = [12: "Body", 13: "4"]
        XCTAssertEqual(NamedStepsTool.numbered("12", in: seen, sawLatest: true)?.control, "7:12")
        XCTAssertNil(NamedStepsTool.numbered("12", in: seen, sawLatest: false))
        XCTAssertNil(NamedStepsTool.numbered("99", in: seen, sawLatest: true))
        seen.liveNames[4] = "Table"
        XCTAssertNil(NamedStepsTool.numbered("4", in: seen, sawLatest: true), "a key called 4 is what they mean")
    }
}
