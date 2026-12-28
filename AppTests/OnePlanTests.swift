import PerryBrain
import XCTest
@testable import Perry

final class OnePlanTests: XCTestCase {
    private func control(_ label: String, _ role: String = "AXButton", enabled: Bool = true) -> VerifiedControl {
        VerifiedControl(id: label + role, role: role, label: label, value: nil, enabled: enabled, frame: CGRect(x: 0, y: 200, width: 20, height: 20))
    }

    private var calculator: [VerifiedControl] {
        ["All Clear", "Per cent", "Divide", "Multiply", "Subtract", "Add", "Equals", "Point"].map { control($0) } + (0...9).map { control(String($0)) }
            + [control("6,000", "AXStaticText")]
    }

    private func labels(_ wire: [JSONValue]) -> [String] {
        wire.map { row in if case .array(let row) = row { row.compactMap(\.stringValue).prefix(2).joined(separator: " ") } else { "?" } }
    }

    func testReadsStepsAndRefusesAnythingElse() {
        XCTAssertEqual(OnePlan(reply: "open Calculator\npress 7\ntype hello there\nsay Done it."),
                       OnePlan(steps: [.open("Calculator"), .press("7"), .type("hello there")], say: "Done it."))
        XCTAssertEqual(OnePlan(reply: "open x.com\nscroll down"), OnePlan(steps: [.open("x.com"), .spot(Spot("scroll down 5")!)], say: nil))
        XCTAssertEqual(OnePlan(reply: " Press World Clock \n\ndone\n"), OnePlan(steps: [.press("World Clock")], say: nil))
        for reply in ["no", "", "say Hello", "press 7\nsay Seven\npress 8", "I would press 7", "press 7\nrun rm -rf", "press Memory\nsay The biggest user isn't shown.", String(repeating: "press 7\n", count: 25)] {
            XCTAssertNil(OnePlan(reply: reply), reply)
        }
    }

    func testOneCallDoesNothingTheUserDidNotAskFor() {
        let page = "https://example.org/start"
        XCTAssertTrue(BrowserPath.permitsLink("https://example.org/reports", from: page))
        for url in ["https://other.example.org/reports", "https://example.org:8443/reports",
                    "https://example.org/%64elete", "https://example.org/reports?action=logout", "http://example.org/reports"] {
            XCTAssertFalse(BrowserPath.permitsLink(url, from: page), url)
        }
        let goal = "Open Filters and disable Muted"
        let requested = "open Filters\noff Muted"
        let single = BrowserPlan(requested, goal: goal)
        XCTAssertNotNil(single)
        XCTAssertEqual(BrowserPlan(requested + "\n\n" + requested, goal: goal), single)
        for plan in [requested + "\nno", "open Filters\non Muted", "open Filters\noff Other", "open Filters\noff Muted\noff Muted"] {
            XCTAssertNil(BrowserPlan(plan, goal: goal), plan)
        }
        for (steps, goal, edits) in [
            ([.type("hi Sam"), .key("Return")], "type hi Sam", false),
            ([.type("hi Sam"), .key("cmd+Return")], "type hi Sam", true),
            ([.type("hi Sam"), .key("cmd+q")], "type hi Sam", true),
            ([.type("hi Sam"), .key("Delete")], "type hi Sam", true),
            ([.press("Send"), .type("hi Sam")], "type hi Sam", true),
            ([.press("Create"), .type("hi Sam")], "type hi Sam", true),
            ([.type("Project Delta")], "Open Notes then create a new note and type Project Delta", true),
            ([.type("Dear Sam, I hope you are well")], "make a new document with a letter to Sam", true),
            ([.type("=99/3")], "make a new sheet where a cell works out 450 divided by 6", true),
        ] as [([OnePlan.Step], String, Bool)] {
            XCTAssertNil(OnePlan.oneRun(steps, for: goal, editsDocuments: edits), "\(steps)")
        }
    }

    @MainActor func testOnlyAppsThatWriteDocumentsTakeReturn() {
        XCTAssertTrue(MenuCommand.editsDocuments("com.apple.TextEdit"))
        for app in ["com.apple.Safari", "com.apple.mail", "com.apple.MobileSMS", "com.apple.calculator", nil] { XCTAssertFalse(MenuCommand.editsDocuments(app), app ?? "none") }
    }

    func testABatchStopsWhereThePageCanChange() throws {
        let clock = [control("Timers", "AXRadioButton"), control("Start"), control("Stopwatch", "AXRadioButton")]
        let batch = try XCTUnwrap(OnePlan.batch([.press("Stopwatch"), .press("Start")], goal: "go to the stopwatch and start it", in: clock))
        XCTAssertEqual(batch.count, 1)
        XCTAssertEqual(labels(batch.wire), ["press Stopwatch"])
    }

    func testRiskyUnclearOrUnaskedNamesAreNeverPressed() {
        let mail = [control("Reply"), control("Reply All"), control("Send"), control("Close"), control("Flag"), control("Flag"),
                    control("Invoice for November from Ada", "AXRow"), control("Lunch on Friday from Sam", "AXRow"), control("Lunch next week", "AXRow")]
        func found(_ name: String, _ goal: String) -> String? { OnePlan.control(name, for: goal, in: mail)?.label }
        XCTAssertEqual(found("Reply", "reply to it"), "Reply")
        XCTAssertNil(found("Reply", "flag the invoice"), "not asked for")
        XCTAssertNil(found("Send", "send it"))
        XCTAssertNil(found("Close", "open the invoice"))
        XCTAssertEqual(found("Close", "close it"), "Close")
        XCTAssertNil(found("Flag", "flag it"), "two of them")
        XCTAssertEqual(found("Invoice for November", "open the invoice"), "Invoice for November from Ada")
        XCTAssertNil(found("Lunch", "open lunch"), "two of them")
        XCTAssertNil(found("Archive", "archive it"))
        XCTAssertEqual(OnePlan.control("Add", for: "add 5 and 6", in: calculator)?.label, "Add")
        XCTAssertEqual(OnePlan.control("Add", for: "5 plus 6", in: calculator)?.label, "Add")
    }

    func testAnAddressBarOpensOnlyWhatWasSaid() throws {
        let safari = [control("smart search field", "AXTextField"), control("Go back"), control("GO"), control("Search", "AXTextField")]
        func filled(_ text: String, _ goal: String) -> [String]? {
            OnePlan.batch([.press("smart search field"), .type(text), .press("Go")], goal: goal, in: safari).map { labels($0.wire) + ["\($0.count)"] }
        }
        XCTAssertEqual(filled("example.com", "go to example.com"), ["fill smart search field", "3"])
        XCTAssertEqual(filled("youtube.com", "go to youtube"), ["fill smart search field", "3"])
        XCTAssertNil(filled("youtube.evil.com", "go to youtube"))
        XCTAssertNil(OnePlan.batch([.press("Search"), .type("red shoes")], goal: "search for red shoes", in: safari), "nothing would run it")
        XCTAssertNil(OnePlan.control("Go back", for: "go to example.com", in: safari))
        XCTAssertNotNil(OnePlan.control("Go back", for: "go back", in: safari))
    }

    func testTypesOnlyWhatWasSaid() throws {
        let dictionary = [control("Search", "AXTextField.AXSearchField"), control("All", "AXRadioButton"), control("Password", "AXTextField.AXSecureTextField")]
        let batch = try XCTUnwrap(OnePlan.batch([.press("search"), .type("serendipity"), .press("All")], goal: "look up serendipity", in: dictionary))
        XCTAssertEqual(batch.count, 2)
        XCTAssertEqual(batch.wire, [.array([.string("fill"), .string("Search"), .string("serendipity")])])
        XCTAssertEqual(batch.fields, ["Search"])
        let twice = try XCTUnwrap(OnePlan.batch([.press("Search"), .press("Search"), .type("serendipity")], goal: "look up serendipity", in: dictionary + [control("Search")]))
        XCTAssertEqual(labels(twice.wire), ["fill Search"])
        XCTAssertNil(OnePlan.batch([.press("Search"), .type("a word you may like")], goal: "look up serendipity", in: dictionary))
        XCTAssertNil(OnePlan.batch([.press("Search")], goal: "look up serendipity", in: dictionary))
        XCTAssertNil(OnePlan.batch([.press("Password"), .type("serendipity")], goal: "look up serendipity", in: dictionary))
    }

    func testWordsKeepTheCapitalsAndCommasTheyWereSaidWith() {
        let request = "In Script Editor, type \"Final score: Lakers 102, Celtics 99\", then run it."
        XCTAssertEqual(OnePlan.asSaid("\"final score lakers 102 celtics 99\"", in: request), "\"Final score: Lakers 102, Celtics 99\"")
        XCTAssertEqual(OnePlan.asSaid("final - score", in: request), "final - score")
    }

    func testOnlyTheUsersOwnWordsGoIntoADocument() {
        XCTAssertTrue(OnePlan.mayWrite("Call the plumber, after lunch.", for: "make a new note that says call the plumber after lunch"))
        XCTAssertTrue(OnePlan.mayWrite("Order more ink", for: "write order more ink"), "words in a document do nothing")
        XCTAssertFalse(OnePlan.mayWrite("Dear Sam, I hope you are well", for: "write a letter to Sam"))
        XCTAssertFalse(OnePlan.mayWrite("the budget", for: "open the budget"))
    }
}
