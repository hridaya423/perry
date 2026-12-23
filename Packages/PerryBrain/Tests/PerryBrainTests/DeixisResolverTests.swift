@testable import PerryBrain
import CoreGraphics
import XCTest

final class DeixisResolverTests: XCTestCase {
    private func element(_ id: String, role: String = "AXButton", label: String = "Export",
                         frame: CGRect, windowID: Int = 42) -> ObservedElement {
        ObservedElement(id: id, role: role, label: label, frame: frame, windowID: windowID)
    }

    func testMoveThisHereBindsTwoElements() {
        let source = element("source", label: "Source", frame: CGRect(x: 0, y: 0, width: 50, height: 50))
        let target = element("target", label: "Target", frame: CGRect(x: 300, y: 300, width: 50, height: 50))
        let trace = [
            TraceSample(t: 0, point: CGPoint(x: 25, y: 25), windowID: 42),
            TraceSample(t: 1.0, point: CGPoint(x: 25, y: 25), windowID: 42),
            TraceSample(t: 2.0, point: CGPoint(x: 325, y: 325), windowID: 42),
        ]
        let words = [
            SpokenWord(text: "move", start: 0.8, duration: 0.2),
            SpokenWord(text: "this", start: 1.0, duration: 0.2),
            SpokenWord(text: "over", start: 1.4, duration: 0.2),
            SpokenWord(text: "here", start: 2.0, duration: 0.2),
        ]
        let bindings = DeixisResolver.resolve(words: words, trace: trace, elements: [source, target])
        XCTAssertEqual(bindings.count, 2)
        XCTAssertEqual(bindings[0].element?.id, "source")
        XCTAssertEqual(bindings[1].element?.id, "target")
    }

    func testOverPerrySamplesIgnored() {
        let real = element("real", label: "Real", frame: CGRect(x: 0, y: 0, width: 50, height: 50))
        let overlay = element("overlay", label: "Overlay", frame: CGRect(x: 200, y: 200, width: 50, height: 50))
        let trace = [
            TraceSample(t: 0, point: CGPoint(x: 25, y: 25), windowID: 42),
            TraceSample(t: 1.0, point: CGPoint(x: 225, y: 225), windowID: 42, overPerry: true),
            TraceSample(t: 1.1, point: CGPoint(x: 25, y: 25), windowID: 42),
            TraceSample(t: 2.0, point: CGPoint(x: 300, y: 300), windowID: 42),
        ]
        let words = [SpokenWord(text: "this", start: 1.05, duration: 0.1)]
        let bindings = DeixisResolver.resolve(words: words, trace: trace, elements: [real, overlay])
        XCTAssertEqual(bindings[0].element?.id, "real")
    }
}
