import XCTest
@testable import Perry

final class KnownPlanTests: XCTestCase {
    func testAnythingElseGoesToAModel() {
        for goal in ["Work out 7 factorial", "Calculate 15 percent of 240", "Work out 12 + 30", "work out 5", "Add a clock", "Add 5 to my list", "add milk and eggs",
                     "Work out 10 divided by 0", "Work out 3 times 4 and email it to Sam", "Work out how much 3 times 4 is", "Open Clock then times 5 by 3",
                     "Work out 12 plus 30 but don’t press equals", "take 5 from Sam"] {
            XCTAssertNil(SpokenSum(goal)?.plan, goal)
        }
    }
}
