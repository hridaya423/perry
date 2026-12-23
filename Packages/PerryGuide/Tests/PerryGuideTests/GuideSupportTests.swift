import XCTest
@testable import PerryGuide
import PerryOverlay
import PerryCore

final class GuideIntentParserTests: XCTestCase {
    func testShowMeTeachesOnlyWhenAskedHow() {
        for goal in ["how to tag files", "how I add a column", "the steps to export this", "where to change the font", "where I turn that on", "what to click"] {
            XCTAssertEqual(GuideIntentParser.parse("Show me \(goal)"), .guide(goal: goal))
        }
        for text in ["show me my downloads", "show me the biggest file in here", "show me next week", "show me what’s using the battery", "show me where Lisbon is"] {
            XCTAssertEqual(GuideIntentParser.parse(text), .notAGuideRequest, text)
        }
    }
}
