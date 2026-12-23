import AppKit
import PerryBrain
@testable import Perry
import XCTest

@MainActor
final class ChaseTests: XCTestCase {
    func testADragLetsGoWhereItEnds() {
        for end in [CGPoint(x: 103, y: 100), CGPoint(x: 900, y: 700)] {
            let path = Drag.path(from: CGPoint(x: 100, y: 100), to: end)
            XCTAssertEqual(path.prefix(2).map(\.0), [.mouseMoved, .leftMouseDown])
            XCTAssertEqual(path.filter { $0.0 == .leftMouseUp }.map(\.1), [end])
            XCTAssertEqual(path.last?.0, .leftMouseUp)
            XCTAssertEqual(path.dropLast().last?.1, end, "at rest before it lets go")
            XCTAssertLessThanOrEqual(path.count, 30)
        }
    }
}
