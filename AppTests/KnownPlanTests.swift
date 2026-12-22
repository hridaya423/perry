import XCTest
@testable import Perry

final class KnownPlanTests: XCTestCase {
    private func control(_ label: String, _ role: String = "AXButton") -> VerifiedControl {
        VerifiedControl(id: label + role, role: role, label: label, value: nil, enabled: true, frame: CGRect(x: 0, y: 200, width: 20, height: 20))
    }

    private func keys(_ goal: String) -> String? {
        SpokenSum(goal)?.plan.map { plan in
            plan.steps.map { if case .press(let key) = $0 { ["All Clear": "C", "Add": "+", "Subtract": "-", "Multiply": "*", "Divide": "/", "Equals": "=", "Point": "."][key] ?? key } else { "?" } }.joined()
        }
    }

    func testSums() {
        let sums: [(String, String, Double?)] = [
            ("Work out 48 times 125.", "C48*125=", 6000), ("workout forty eight times one hundred and twenty five", "C48*125=", 6000),
            ("Calculate 1,250 divided by 0.5", "C1250/0.5=", 2500), ("Add 17, 23 and 60 together", "C17+23+60=", 100),
            ("Add 19.5 and 7 then take away 3", "C19.5+7=-3=", 23.5), ("Add 12 and 30, then divide it by 6", "C12+30=/6=", 7),
            ("Clear it and do 72 times 15", "C72*15=", 1080), ("Work out 2 plus 2 times 3", "C2+2*3=", 8),
            ("Divide 360 by 8", "C360/8=", 45), ("subtract 5 from 20", "C20-5=", 15), ("multiply 6 by 7 please", "C6*7=", 42),
            ("Multiply that by 2", "*2=", nil), ("Subtract 2 from that", "-2=", nil), ("Take away 10", "-10=", nil), ("add 5", "+5=", nil),
            ("Work out 10 minus 4 minus 3", "C10-4-3=", 3),
        ]
        for (goal, pressed, value) in sums {
            XCTAssertEqual(keys(goal), pressed, goal)
            XCTAssertEqual(SpokenSum(goal)?.value, value, goal)
        }
    }

    func testAnythingElseGoesToAModel() {
        for goal in ["Work out 7 factorial", "Calculate 15 percent of 240", "Work out 12 + 30", "work out 5", "Add a clock", "Add 5 to my list", "add milk and eggs",
                     "Work out 10 divided by 0", "Work out 3 times 4 and email it to Sam", "Work out how much 3 times 4 is", "Open Clock then times 5 by 3",
                     "Work out 12 plus 30 but don’t press equals", "take 5 from Sam"] {
            XCTAssertNil(SpokenSum(goal)?.plan, goal)
        }
    }

    func testTheAnswerComesFromTheDisplay() {
        let sum = OnePlan.Result(expected: 6000)
        XCTAssertEqual(sum.read(from: ["48 × 125", "6,000"]), "6,000")
        XCTAssertEqual(sum.read(from: ["six thousand"]), "6,000")
        XCTAssertNil(sum.read(from: ["6000 125", "750000"]), "the old number was still there")
        XCTAssertNil(sum.read(from: ["Not a number"]))
        XCTAssertEqual(OnePlan.Result(expected: 10.0 / 3).read(from: ["3.33333333333333"]), "about 3.33333")
        XCTAssertEqual(OnePlan.Result(expected: nil).read(from: ["0.000017"]), "0.000017")
        XCTAssertEqual(OnePlan.Result(expected: nil).read(from: ["1,234,567.891"]), "about 1,234,567.89")
        XCTAssertEqual(OnePlan.Result(expected: nil).read(from: ["negative 42"]), "-42")
        XCTAssertEqual(OnePlan.Result(expected: -5).read(from: ["−5"]), "-5")
        XCTAssertEqual(SpokenSum("Work out 48 times 125")?.plan?.say, "48 times 125 is")
        XCTAssertEqual(SpokenSum("Divide that by 9")?.plan?.say, "That makes")
    }

    func testASumNeedsNoCalculator() {
        XCTAssertEqual(SpokenSum.answer(to: "Work out 48 times 125."), "48 times 125 is 6,000.")
        XCTAssertEqual(SpokenSum.answer(to: "What's 9 times 9?"), "9 times 9 is 81.")
        XCTAssertEqual(SpokenSum.answer(to: "add 12 and 30, then divide it by 6"), "That makes 7.")
        for goal in ["Multiply that by 2", "add 5", "What's 9 times 9 in Roman numerals?", "What is this?", "Work out 9 times 9, then open Clock", "Work out 10 divided by 0"] {
            XCTAssertNil(SpokenSum.answer(to: goal), goal)
        }
    }

    func testOneSearchBox() {
        let page = [control("Search field", "AXTextField.AXSearchField"), control("Search")]
        func typed(_ goal: String, _ controls: [VerifiedControl]) -> String? {
            if case .type(let text)? = OnePlan.known(goal, in: controls)?.steps.last { text } else { nil }
        }
        XCTAssertEqual(typed("Look up serendipity.", page), "serendipity")
        XCTAssertEqual(typed("search for Red Shoes please", page), "Red Shoes")
        for goal in ["look up happy in the thesaurus", "search for it", "Search for shoes and buy them", "search for my last invoice", "look up how to tie a knot", "find the biggest file", "go to example.com"] {
            XCTAssertNil(typed(goal, page), goal)
        }
        XCTAssertNil(typed("look up serendipity", page + [control("Filter", "AXTextField.AXSearchField")]), "which one?")
        let browser = [control("smart search field", "AXTextField")]
        XCTAssertEqual(typed("Go to example.com", browser), "example.com")
        XCTAssertEqual(typed("go to news.bbc.co.uk", browser), "news.bbc.co.uk")
        XCTAssertEqual(typed("search for red shoes", browser), "red shoes")
        XCTAssertNil(typed("go to the second tab", browser))
        XCTAssertNil(typed("Go to YouTube", browser))
    }
}
