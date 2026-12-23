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
            let gone = path.dropFirst().map { hypot($0.1.x - 100, $0.1.y - 100) }
            XCTAssertTrue(zip(gone, gone.dropFirst()).allSatisfy { $0 >= 20 || $1 - $0 < 12 }, "a file is only picked up while the pointer is still on it")
        }
    }
}
