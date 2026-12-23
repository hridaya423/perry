@testable import PerryBrain
import XCTest

final class InlineMarkupParserTests: XCTestCase {
    private func parser(_ ids: Set<String> = ["export", "field-1", "a", "b"]) -> InlineMarkupParser {
        InlineMarkupParser(validElementIDs: ids)
    }

    func testTagSplitAcrossThreeChunks() {
        var p = parser()
        let first = p.feed("Click ⟦ri")
        let second = p.feed("ng export \"Ex")
        let third = p.feed("port\"⟧ to save")
        XCTAssertEqual(first.text + second.text + third.text, "Click Export to save")
        XCTAssertEqual(first.commands + second.commands + third.commands,
                       [DrawCommand(verb: .ring, elementID: "export", label: "Export")])
    }

    func testUnterminatedFlushAt200Chars() {
        var p = parser()
        let inner = String(repeating: "x", count: 201)
        let (text, commands) = p.feed("⟦" + inner)
        XCTAssertEqual(text, "⟦" + inner)
        XCTAssertTrue(commands.isEmpty)
        let next = p.feed("more ⟦point a⟧")
        XCTAssertEqual(next.text, "more ")
        XCTAssertEqual(next.commands, [DrawCommand(verb: .point, elementID: "a")])
    }
}
