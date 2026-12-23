import AppKit
import PerryBrain
@testable import Perry
import XCTest

@MainActor
final class ChaseTests: XCTestCase {
    private func picture(_ draw: (CGContext) -> Void) throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: 800, height: 600, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue))
        context.setFillColor(CGColor(red: 0.17, green: 0.53, blue: 0.82, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: 800, height: 600))
        draw(context)
        return try XCTUnwrap(context.makeImage())
    }

    func testAThingIsKnownByItsColorAndSize() throws {
        let image = try picture { context in
            context.setFillColor(.white)
            context.fillEllipse(in: CGRect(x: 280, y: 180, width: 40, height: 40))
            context.fill(CGRect(x: 500, y: 100, width: 3, height: 3))
        }
        let chase = try XCTUnwrap(Chase(at: CGPoint(x: 300, y: 400), in: image))
        XCTAssertEqual(Double(chase.area), .pi * 400, accuracy: 80)
        XCTAssertEqual(chase.color.r, 255)
        XCTAssertNil(Chase(at: CGPoint(x: 10, y: 10), in: image), "that is the background")
        XCTAssertNil(Chase(at: CGPoint(x: 501, y: 498), in: image), "that is a speck")
        XCTAssertNil(Chase(at: CGPoint(x: 900, y: 10), in: image))
    }

    func testStepsThatRepeat() throws {
        let chase = try XCTUnwrap(Spot("chase 412,310 30 times"))
        XCTAssertEqual([chase.action], [.chase])
        XCTAssertEqual(chase.point, CGPoint(x: 412, y: 310))
        XCTAssertEqual(chase.amount, 30)
        XCTAssertEqual(Spot(chase.told), chase)
        XCTAssertNil(try XCTUnwrap(Spot("chase 412, 310")).amount)
        XCTAssertEqual(NamedStepsTool.parse("click 412,310 3 times")?.count, 3)
        XCTAssertEqual(NamedStepsTool.parse("press Next 4 times"), Array(repeating: .press("Next"), count: 4))
        XCTAssertEqual(NamedStepsTool.parse("write it 4 times"), [.type("it 4 times")])
    }

    func testADragHasTwoPlaces() throws {
        let drag = try XCTUnwrap(Spot("drag 412,310 to 600,480"))
        XCTAssertEqual([drag.action], [.drag])
        XCTAssertEqual([drag.point, drag.end], [CGPoint(x: 412, y: 310), CGPoint(x: 600, y: 480)])
        XCTAssertEqual(Spot("Drag from (412, 310) to (600, 480)"), drag)
        XCTAssertEqual(Spot(drag.told), drag)
        XCTAssertEqual(drag.receipt, "Dragged from 412, 310 to 600, 480.")
        let held = try XCTUnwrap(Spot("shift drag 1,2 to 3,4"))
        XCTAssertEqual(held.held, ["shift"])
        XCTAssertEqual(Spot(held.told), held)
        for text in ["drag 412,310", "drag 412,310 to 412,310", "drag the file to Box"] { XCTAssertNil(Spot(text), text) }
    }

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
