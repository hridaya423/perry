import XCTest
@testable import PerryBrain

final class ProfileExtractionTests: XCTestCase {
    func testDecodesInsideACodeFenceAndDropsBlanks() throws {
        let text = """
        Here you go:
        ```json
        {"work": " ", "apps": ["Xcode", ""], "learningGoal": null}
        ```
        """
        XCTAssertEqual(try ProfileExtraction.decode(text), ProfileFacts(work: nil, apps: ["Xcode"], learningGoal: nil))
    }
}
