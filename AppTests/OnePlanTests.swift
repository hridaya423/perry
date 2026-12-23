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

    func testARequestJoinedUpAgainIsTheSameQuestion() {
        let said = "Open MIDI Studio, add a device named Timer, and label its ports"
        XCTAssertEqual(OnePlan.Question.key(said), OnePlan.Question.key(SpokenSteps.joined(SpokenSteps(said).steps)))
        XCTAssertNotEqual(OnePlan.Question.key("open mail and press reply"), OnePlan.Question.key("open mail and press forward"))
    }

    func testANumberInABoxForWordsIsExplained() {
        let controls = [control("Timer", "AXTextField"), control("Font size", "AXTextField"), control("Start")]
        XCTAssertTrue(OnePlan.isMisplaced([.press("Timer"), .type("12")], in: controls))
        XCTAssertFalse(OnePlan.isMisplaced([.press("Timer"), .type("Pasta")], in: controls))
        XCTAssertFalse(OnePlan.isMisplaced([.press("Font size"), .type("12")], in: controls))
        XCTAssertFalse(OnePlan.isMisplaced([.press("Nothing"), .type("12")], in: controls))
    }

    func testReadsStepsAndRefusesAnythingElse() {
        XCTAssertEqual(OnePlan(reply: "open Calculator\npress 7\ntype hello there\nsay Done it."),
                       OnePlan(steps: [.open("Calculator"), .press("7"), .type("hello there")], say: "Done it."))
        XCTAssertEqual(OnePlan(reply: " Press World Clock \n\ndone\n"), OnePlan(steps: [.press("World Clock")], say: nil))
        for reply in ["no", "", "say Hello", "press 7\nsay Seven\npress 8", "I would press 7", "press 7\nrun rm -rf", "press Memory\nsay The biggest user isn't shown.", String(repeating: "press 7\n", count: 25)] {
            XCTAssertNil(OnePlan(reply: reply), reply)
        }
    }

    func testOnlyRequestsToDoSomethingAreEligible() {
        for goal in ["Work out 48 times 125", "Workout 48 times 125.", "look up serendipity", "Can you search for red shoes please?", "set a timer for 15 minutes", "Clear it and add 4 and 5"] {
            XCTAssertTrue(OnePlan.eligible(goal), goal)
        }
        for goal in ["What is 48 times 125?", "Tell me a joke", "thanks", "delete this file", "send the message", "Open Clock, no wait, go to timers", "write a poem about rain",
                     "find the biggest memory user", "open the latest invoice"] {
            XCTAssertFalse(OnePlan.eligible(goal), goal)
        }
    }

    func testShortcutsAndTypingAtTheCursorRunAsOneCall() {
        let page = "Can you open up an empty page, write Shopping for Saturday, and make those words bold"
        let steps: [OnePlan.Step] = [.press("New Document"), .press("Blank"), .press("Create"), .type("Shopping for Saturday"), .key("cmd+a"), .key("cmd+b")]
        XCTAssertEqual(OnePlan(reply: "press New Document\npress Blank\npress Create\ntype Shopping for Saturday\nkey cmd+a\nkey cmd+b\nsay Done it."), OnePlan(steps: steps, say: "Done it."))
        XCTAssertEqual(OnePlan.oneRun(steps, for: page, editsDocuments: true), steps)
        XCTAssertEqual(OnePlan.oneRun([.menu("File > New Note"), .type("eggs"), .key("Return"), .type("oat milk"), .key("return"), .type("bananas")], for: "Make a new note with eggs, oat milk and bananas", editsDocuments: true),
                       [.menu("File > New Note"), .type("eggs\noat milk\nbananas")])
        XCTAssertNotNil(OnePlan.oneRun([.press("New Document"), .press("Create"), .type("Summer Fete")], for: "Start me a blank document and type Summer Fete", editsDocuments: true))
        XCTAssertEqual(OnePlan.oneRun([.type("=450/6")], for: "I need a fresh sheet where one cell works out 450 divided by 6", editsDocuments: true), [.type("=450/6")])
        // Presses, and typing into a box by its name, already have a faster way that Perry can learn from.
        XCTAssertNil(OnePlan.oneRun([.press("Memory"), .press("search"), .type("safari")], for: "show memory and search for safari", editsDocuments: false))
        XCTAssertNil(OnePlan.oneRun([.open("Pages"), .type("hello")], for: "open Pages and type hello", editsDocuments: true))
    }

    func testWhatIsTypedLooksTheWayItWasSaid() {
        let request = "Start me a blank document and type Village Hall Summer Fete, at the top of it"
        for (text, wanted) in [("village hall summer fete", "Village Hall Summer Fete"), ("Village hall summer fete.", "Village Hall Summer Fete."), ("something else", "something else"), ("", "")] {
            XCTAssertEqual(OnePlan.asSaid(text, in: request), wanted)
        }
        XCTAssertEqual(OnePlan.asSaid("Remember the milk", in: "write remember the milk"), "Remember the milk")
        let plan = OnePlan(steps: [.press("Create"), .type("village hall")], say: "Typed village hall.").asSaid(in: request)
        XCTAssertEqual(plan.steps, [.press("Create"), .type("Village Hall")])
        XCTAssertEqual(plan.say, "Typed Village Hall.")
    }

    func testOneCallDoesNothingTheUserDidNotAskFor() {
        for (steps, goal, edits) in [
            ([.type("hi Sam"), .key("Return")], "type hi Sam", false),
            ([.type("hi Sam"), .key("cmd+Return")], "type hi Sam", true),
            ([.type("hi Sam"), .key("cmd+q")], "type hi Sam", true),
            ([.type("hi Sam"), .key("Delete")], "type hi Sam", true),
            ([.press("Send"), .type("hi Sam")], "type hi Sam", true),
            ([.press("Create"), .type("hi Sam")], "type hi Sam", true),
            ([.type("Dear Sam, I hope you are well")], "make a new document with a letter to Sam", true),
            ([.type("=99/3")], "make a new sheet where a cell works out 450 divided by 6", true),
        ] as [([OnePlan.Step], String, Bool)] {
            XCTAssertNil(OnePlan.oneRun(steps, for: goal, editsDocuments: edits), "\(steps)")
        }
    }

    func testAskingForSomethingToWriteInIsRecognised() {
        for goal in ["Can you open up an empty page, write Shopping for Saturday", "I need a fresh sheet where one cell works out 450 divided by 6 for me", "Give me a new presentation with a plain white look",
                     "Make a new blank spreadsheet and stick the numbers 12, 30 and 8 down the first column", "Jot down on a little yellow note that the boiler man comes Tuesday", "New document please, write Remember to water the tomatoes"] {
            XCTAssertTrue(OnePlan.eligible(goal), goal)
        }
        for goal in ["open the budget page", "go to the next page", "Draw a circle on the map", "What sort of templates have I got to choose from if I want to make a poster or a flyer?"] {
            XCTAssertFalse(OnePlan.makesNew(goal), goal)
        }
        XCTAssertFalse(OnePlan.eligible("What's in the new document?"))
    }

    @MainActor func testOnlyAppsThatWriteDocumentsTakeReturn() {
        XCTAssertTrue(MenuCommand.editsDocuments("com.apple.TextEdit"))
        for app in ["com.apple.Safari", "com.apple.mail", "com.apple.MobileSMS", "com.apple.calculator", nil] { XCTAssertFalse(MenuCommand.editsDocuments(app), app ?? "none") }
    }

    func testStepsAreHandedOverOnceTheClosingSentenceHasBegun() {
        XCTAssertEqual(OnePlan.begun("press A\ntype b\nsay I switched to"), [.press("A"), .type("b")])
        for text in ["press A", "press A\n", "press A\nsay I", "press A\nsay I can't", "press A\nsay I can't do that", "no", "Sure!\nsay I did it all", "say I did it all"] {
            XCTAssertNil(OnePlan.begun(text), text)
        }
    }

    func testAPlanStartsBeforeItsSentenceEndsAndABadEndingIsNoticed() async throws {
        struct Slow: ModelProvider {
            let id: ProviderID = "slow", displayName = "Slow", capabilities: ModelCapabilities = [.streaming]
            let first: String, rest: String, go: AsyncStream<Void>
            func warm() async {}
            func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
                AsyncThrowingStream { out in
                    let task = Task {
                        out.yield(.textDelta(first))
                        for await _ in go {}
                        if Task.isCancelled { return out.finish(throwing: CancellationError()) }
                        out.yield(.textDelta(rest))
                        out.yield(.done(.endTurn))
                        out.finish()
                    }
                    out.onTermination = { _ in task.cancel() }
                }
            }
        }
        for (rest, said) in [("grid.", OnePlan.Ending.said("I switched to the grid.")), ("grid.\npress Delete", .tookBack), ("grid but couldn't search.", .tookBack),
                             ("grid.\npress Grid\nsay I switched to the grid.", .said("I switched to the grid."))] {
            let (go, release) = AsyncStream<Void>.makeStream()
            let asked = await OnePlan.ask(Slow(first: "press Grid\nsay I switched to the ", rest: rest, go: go), "")
            let plan = try XCTUnwrap(asked)
            XCTAssertEqual(plan.steps, [.press("Grid")])
            XCTAssertNil(plan.say)
            release.finish()
            let whole = await plan.ending?.value
            XCTAssertEqual(whole, said)
        }
        let (go, release) = AsyncStream<Void>.makeStream()
        let waiting = Task { await OnePlan.ask(Slow(first: "press Grid\n", rest: "", go: go), "") }
        try await Task.sleep(for: .milliseconds(50))
        waiting.cancel()
        let cancelled = await waiting.value
        XCTAssertNil(cancelled)
        release.finish()
    }

    func testOneBatchHoldsASum() throws {
        let steps = "press 4\npress 8\npress ×\npress 1\npress 2\npress 5\npress =".split(separator: "\n").map { OnePlan.Step.press(String($0.dropFirst(6))) }
        let batch = try XCTUnwrap(OnePlan.batch(steps, goal: "work out 48 times 125", in: calculator))
        XCTAssertEqual(batch.count, 7)
        XCTAssertEqual(labels(batch.wire), ["press 4", "press 8", "press Multiply", "press 1", "press 2", "press 5", "press Equals"])
        XCTAssertNoThrow(try VerifiedPlan(wire: .object(["steps": .array(batch.wire)])))
        XCTAssertEqual(OnePlan.batch([.press("percent"), .press("All Clear")], goal: "", in: calculator).map { labels($0.wire) }, ["press Per cent", "press All Clear"])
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

    func testCalculatorKeysAreHarmlessOnlyOnACalculator() throws {
        let keys = calculator.filter { $0.label != "All Clear" } + [control("Clear"), control("Change Sign")]
        let batch = try XCTUnwrap(OnePlan.batch([.press("All Clear"), .press("4"), .press("Change Sign")], goal: "type 4 and make it negative", in: keys))
        XCTAssertEqual(labels(batch.wire), ["press Clear", "press All Clear", "press 4", "press Change Sign"])
        XCTAssertNoThrow(try VerifiedPlan(wire: .object(["steps": .array(batch.wire)])))
        XCTAssertNil(OnePlan.control("Clear", for: "clear it", in: [control("Clear"), control("History")]))
    }

    func testABoxThePlanNeverSawIsLookedAtAgain() throws {
        let popover = [control("Search field", "AXTextField.AXSearchField"), control("Close")]
        XCTAssertEqual(OnePlan.batch([.type("Tokyo")], goal: "add Tokyo", in: popover)?.isGuess, true)
        XCTAssertNil(OnePlan(reply: "say Added Tokyo."))
        XCTAssertEqual(OnePlan(reply: "say Added Tokyo.", mayBeDone: true)?.steps, [])
        XCTAssertNil(OnePlan(reply: "say no", mayBeDone: true), "it declined, and the user should not be told “no”")
    }

    func testTypingAfterAButtonNamedLikeTheSearchBoxUsesTheBox() throws {
        let monitor = [control("search"), control("cancel"), control("Search field", "AXTextField.AXSearchField"), control("Name", "AXTextField")]
        let batch = try XCTUnwrap(OnePlan.batch([.press("search"), .type("clock")], goal: "search for clock", in: monitor))
        XCTAssertEqual(labels(batch.wire), ["fill Search field"])
        let again = try XCTUnwrap(OnePlan.batch([.press("search"), .type("clock"), .press("Search"), .open("Clock")], goal: "search for clock", in: monitor))
        XCTAssertEqual(again.count, 3, "the search has already run")
        XCTAssertNil(OnePlan.batch([.press("Timer"), .type("15")], goal: "set a 15 minute timer", in: monitor))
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

    func testANumberInTheAnswerMustBeOnScreen() {
        XCTAssertTrue(OnePlan.isBorneOut("48 × 125 is 6,000.", goal: "work out forty eight times 125", by: ["48×125", "6,000"]))
        XCTAssertTrue(OnePlan.isBorneOut("48 × 125 is 6000", goal: "work out 48 times 125", by: ["6,000"]))
        XCTAssertTrue(OnePlan.isBorneOut("The result is 23.5.", goal: "add 19.5 and 7 then take away 3", by: ["twenty three point five"]))
        XCTAssertFalse(OnePlan.isBorneOut("48 × 125 is 6,100.", goal: "work out 48 times 125", by: ["48×125", "6,000"]))
        XCTAssertTrue(OnePlan.isBorneOut("Your alarms are open.", goal: "show my alarms", by: []))
    }

    func testBothRecognizersWriteTheSameRequest() {
        for (one, other) in [("workout forty eight times one hundred and twenty five", "Work out 48 times 125."),
                             ("open calculator and work out seventy two times fifteen", "Open calculator and work out 72 times 15."),
                             ("set a timer for twenty minutes", "Set a timer for 20 minutes"), ("work out two thousand three hundred and six minus nine", "Work out 2,306 minus 9."),
                             ("work out fifteen percent of two hundred and forty", "Work out 15% of 240.")] {
            XCTAssertEqual(SpokenNumbers.key(one), SpokenNumbers.key(other))
        }
        XCTAssertEqual(SpokenNumbers.key("add nineteen point five and seven"), "add 19.5 and 7")
        XCTAssertEqual(SpokenNumbers.key("the point is moot"), "the point is moot")
        XCTAssertEqual(SpokenNumbers.key("press three four"), "press 3 4")
        XCTAssertNotEqual(SpokenNumbers.key("work out forty eight"), SpokenNumbers.key("work out forty nine"))
    }

    func testOnlyTheUsersOwnWordsGoIntoADocument() {
        XCTAssertTrue(OnePlan.mayWrite("Call the plumber, after lunch.", for: "make a new note that says call the plumber after lunch"))
        XCTAssertTrue(OnePlan.mayWrite("Order more ink", for: "write order more ink"), "words in a document do nothing")
        XCTAssertFalse(OnePlan.mayWrite("Dear Sam, I hope you are well", for: "write a letter to Sam"))
        XCTAssertFalse(OnePlan.mayWrite("the budget", for: "open the budget"))
    }
}
