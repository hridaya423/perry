@testable import PerryBrain
import XCTest

final class JSONValueTests: XCTestCase {
    func testNumberVsBool() throws {
        let parsed = try JSONValue(parsing: Data(#"{"t":true,"n":1}"#.utf8))
        XCTAssertEqual(parsed["t"], .bool(true))
        XCTAssertEqual(parsed["n"], .number(1))
        XCTAssertNotEqual(parsed["n"], .bool(true))
    }
}
