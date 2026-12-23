@testable import PerryBrain
import XCTest

final class SSEParserTests: XCTestCase {
    func testMultiLineDataJoinedWithNewline() {
        var parser = SSEParser()
        parser.feed(line: "data: first")
        parser.feed(line: "data: second")
        XCTAssertEqual(parser.feed(line: "")?.data, "first\nsecond")
    }

    func testEOFFlush() {
        var parser = SSEParser()
        parser.feed(line: "data: tail")
        XCTAssertEqual(parser.finish()?.data, "tail")
        XCTAssertNil(parser.finish())
    }
}
