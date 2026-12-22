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
