@testable import PerryBrain
import XCTest

final class SentenceChunkerTests: XCTestCase {
    func testDecimalIsNotABoundary() {
        var c = SentenceChunker()
        XCTAssertEqual(c.feed("Pi is 3."), [])
        XCTAssertEqual(c.feed("14159. More"), ["Pi is 3.14159."])
        XCTAssertEqual(c.finish(), "More")
    }

    func testSplitAcrossFeeds() {
        var c = SentenceChunker()
        XCTAssertEqual(c.feed("Hel"), [])
        XCTAssertEqual(c.feed("lo."), [])
        XCTAssertEqual(c.feed(" Bye"), ["Hello."])
        XCTAssertEqual(c.finish(), "Bye")
    }
}
