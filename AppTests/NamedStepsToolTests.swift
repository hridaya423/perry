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
        XCTAssertEqual(NamedStepsTool.parse("press [12] Save"), [.press("Save")])
        XCTAssertEqual(NamedStepsTool.parse("press 3 Days"), [.press("3 Days")])
        for wrong in ["key banana", "key hyper+x", "", "press", "scroll sideways"] { XCTAssertNil(NamedStepsTool.parse(wrong), wrong) }
        XCTAssertEqual(NamedStepsTool.parse("wait 2 seconds"), [.wait(2, nil)])
        XCTAssertEqual(NamedStepsTool.parse("wait for Export finished, 40 seconds"), [.wait(40, "Export finished")])
        XCTAssertEqual(NamedStepsTool.parse("hold w 1.5 seconds"), [.hold("w", 1.5)])
        XCTAssertEqual(NamedStepsTool.parse("press Edit #2"), [.press("Edit #2")])
        guard case .spot(let drag)? = NamedStepsTool.parse("drag Notes.txt to Archive")?.first else { return XCTFail("A drag by name wasn't read") }
        XCTAssertEqual([drag.control, drag.endControl], ["Notes.txt", "Archive"])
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
        XCTAssertFalse(WindowLook.describe([control("Password", "AXTextField", value: "hunter2")], app: "Forms", title: "").contains("hunter2"))
        XCTAssertFalse(WindowLook.told("My password is hunter2").contains("hunter2"))
    }

    func testTextEscapedTwiceIsTypedAsItWasMeant() {
        XCTAssertEqual(NamedStepsTool.parse(#"type "12\n30\n8""#), [.type("12\n30\n8")])
        XCTAssertEqual(NamedStepsTool.parse(#"type print("a\nb")"#), [.type(#"print("a\nb")"#)])
        XCTAssertEqual(NamedStepsTool.parse(#"type "display dialog \"hello there\"""#), [.type(#"display dialog "hello there""#)])
        XCTAssertEqual(NamedStepsTool.parse(#"type "say \"a \\\"b\\\" c\"""#), [.type(#"say "a \"b\" c""#)])
        XCTAssertEqual(NamedStepsTool.parse(#"type display dialog "hello""#), [.type(#"display dialog "hello""#)])
        XCTAssertEqual(NamedStepsTool.parse(#"type "a \ b""#), [.type(#"a \ b"#)])
    }

    func testAKeyThatTakesTextAwayIsKnown() {
        XCTAssertEqual(["delete", "cmd+x", "cmd+v", "Return", "a"].filter { Keys.parse($0)?.erases != true }, [])
        XCTAssertEqual(["cmd+c", "cmd+b", "down", "F3", "Escape"].filter { Keys.parse($0)?.erases == true }, [])
        XCTAssertEqual(["cmd+a", "shift+down"].filter { Keys.parse($0)?.isPlain == true }, [], "What these select decides what the next key takes away")
        for wrong in ["cmd+x 10", "10 times"] { XCTAssertNil(Keys.presses(wrong), wrong) }
    }

    func testAButtonIsMeantBeforeAFileOfTheSameName() {
        func control(_ role: String, _ id: String) -> VerifiedControl { VerifiedControl(id: id, role: role, label: "New Document", value: nil, enabled: true, frame: CGRect(x: 0, y: 0, width: 80, height: 20)) }
        let button = control("AXButton", "b"), file = control("AXImage", "f"), row = control("AXRow", "r")
        XCTAssertEqual(OnePlan.control("New Document", for: "press New Document", in: [file, button, row])?.id, "b")
        XCTAssertNil(OnePlan.control("New Document", for: "press New Document", in: [file, row]))
        XCTAssertNil(OnePlan.control("New Document", for: "press New Document", in: [button, control("AXButton", "c")]))
    }
}
