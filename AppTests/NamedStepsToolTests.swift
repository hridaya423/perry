import AppKit
import PerryBrain
@testable import Perry
import XCTest

final class NamedStepsToolTests: XCTestCase {
    private func control(_ label: String, _ role: String = "AXButton", value: String? = nil) -> VerifiedControl {
        VerifiedControl(id: label + role, role: role, label: label, value: value, enabled: true, frame: CGRect(x: 0, y: 200, width: 20, height: 20))
    }

    func testALineBreakInAPageNeverPressesReturnAlone() throws {
        let events = try XCTUnwrap(NativeDocumentInput.events(["Hi", "\n", "there"], pressingReturn: true))
        XCTAssertEqual(events.map { $0.getIntegerValueField(.keyboardEventKeycode) }, [0, 0, 36, 36, 0, 0])
        XCTAssertEqual(events.map { $0.flags.contains(.maskShift) }, [false, false, true, true, false, false])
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
        XCTAssertEqual(NamedStepsTool.parse("wait for 299"), [.wait(8, "299")], "Perry would sit still for five minutes")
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
            return OnePlan.batch(steps, goal: NamedStepsTool.goal(steps), in: screen, isAsked: true)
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

    /// A day and month read the wrong way round put a booking on the wrong day.
    func testADateIsReadTheWayItWasWritten() throws {
        let today = try XCTUnwrap(DateComponents(calendar: .current, year: 2026, month: 12, day: 24).date), british = Locale(identifier: "en_GB"), american = Locale(identifier: "en_US")
        func read(_ text: String, _ locale: Locale) -> [Int?] {
            DateWords(text, locale: locale, today: today).map { [$0.day, $0.month, $0.year, $0.hour, $0.minute] } ?? []
        }
        let cases: [(String, Locale, [Int?])] = [
            ("1 January 2027, 10:45", british, [1, 1, 2027, 10, 45]), ("Fri 1st Jan at 6pm", american, [1, 1, 2027, 18, 0]), ("March 4, 2027 12:05 am", british, [4, 3, 2027, 0, 5]),
            ("03/02/2027", british, [3, 2, 2027, nil, nil]), ("03/02/2027", american, [2, 3, 2027, nil, nil]), ("25/12/26", american, [25, 12, 2026, nil, nil]), ("2027-02-03T09:30", american, [3, 2, 2027, 9, 30]),
            ("12.30pm", british, [nil, nil, nil, 12, 30]), ("noon", british, [nil, nil, nil, 12, 0]), ("tomorrow 9:15", british, [25, 12, 2026, 9, 15]),
            ("30 February 2027", british, []), ("01", british, []), ("sausages", british, []),
        ]
        for (text, locale, parts) in cases { XCTAssertEqual(read(text, locale), parts, "\(text) in \(locale.identifier)") }
    }

    func testSumsAndDatesAreWorkedOutExactly() throws {
        let now = try XCTUnwrap(DateComponents(calendar: .current, year: 2026, month: 12, day: 24, hour: 2, minute: 46).date)
        func date(_ day: Int, _ month: Int, _ year: Int) throws -> Sum.Answer { .date(try XCTUnwrap(DateComponents(calendar: Calendar(identifier: .gregorian), year: year, month: month, day: day).date), hasDay: true, hasTime: false) }
        let dates: [(String, Sum.Answer)] = try [
            ("14 March 1990 + 10000 days", date(30, 7, 2017)), ("100 days from today", date(3, 4, 2027)), ("3 weeks before 5 March 2027", date(12, 2, 2027)), ("31 January 2027 + 1 month", date(28, 2, 2027)),
            ("10 working days from 24 December 2026", date(7, 1, 2027)), ("5 days ago", date(19, 12, 2026)),
        ]
        for (text, answer) in dates { XCTAssertEqual(Sum.answer(text, now: now), answer, text) }
        let numbers: [(String, Double?)] = [
            ("days until 1 May 2027", 128), ("25 December 2026 - 14 March 1990", 13435), ("hours between 9:00 and 17:30", 8.5), ("17.5% of 3480", 609), ("2 + 3 * (4 - 1)^2", 29),
            ("£1,234 - 5,678.5 / 2", -1605.25), ("2027 - 1990", 37), ("1/0", nil), ("2 +", nil), ("sausages", nil),
        ]
        for (text, number) in numbers { XCTAssertEqual(Sum.answer(text, now: now), number.map(Sum.Answer.number), text) }
    }

    func testATableIsPastedOnlyWhenItsFormulasAreAboutItsOwnCells() {
        XCTAssertEqual(SheetTable("Month\tRain\nMay\t4\" more\n")?.pasted, "Month\tRain\nMay\t\"4\"\" more\"")
        // The same table, whichever cell the model thought it was in.
        for start in ["A1", "B2", "D11"] {
            let (column, row) = (start.first!, Int(start.dropFirst())! + 1), next = Character(UnicodeScalar(column.asciiValue! + 1))
            XCTAssertEqual(SheetTable("C\tF\tSame\n-40\t=\(column)\(row)*9/5+32\t=IF(\(column)\(row)=\(next)$\(row),\"B2, yes\",\"\")\nSum\t=SUM(\(next)\(row):\(next)\(row))\t=LOG10(100)\n")?.pasted,
                           "C\tF\tSame\n-40\t=A2*9/5+32\t\"=IF(A2=B2,\"\"B2, yes\"\",\"\"\"\")\"\nSum\t=SUM(B2:B2)\t=LOG10(100)", start)
        }
        for other in ["Total\t=SUM(B2:B5)", "=B2*2\n=B3*2\n=B4*2", "1\t=SUM(B)", "1\t=Table 2::A1", "a\tb", "a\nb", "=A1+1", "Kelvin\t=B3+273\nnext\t1"] { XCTAssertNil(SheetTable(other), other) }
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

    func testAWaitReadsAPictureThatHasChanged() {
        func window(_ line: String) -> CGImage {
            let context = CGContext(data: nil, width: 400, height: 100, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                    bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
            context.setFillColor(.white)
            context.fill(CGRect(x: 0, y: 0, width: 400, height: 100))
            context.textPosition = CGPoint(x: 20, y: 40)
            CTLineDraw(CTLineCreateWithAttributedString(NSAttributedString(string: line, attributes: [.font: NSFont.systemFont(ofSize: 30), .foregroundColor: NSColor.black])), context)
            return context.makeImage()!
        }
        let size = CGSize(width: 400, height: 100), before = NamedStepsTool.Reading(window("Exporting"), size: size, after: nil)
        let after = NamedStepsTool.Reading(window("Finished"), size: size, after: before)
        XCTAssertTrue(after.text.contains { $0.text.contains("Finished") }, "\(after.text)")
    }
}
