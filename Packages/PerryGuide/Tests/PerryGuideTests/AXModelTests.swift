import XCTest
@testable import PerryGuide
import PerryCore

final class AXModelTests: XCTestCase {
    func testSensitiveAndUnknownValuesAreDiscardedBeforeEncoding() throws {
        for sensitivity in [AXSensitivity.secure, .unknown] {
            let field = AXElement(
                stableID: "f1", role: .textField, label: "Input",
                frame: AXElementFrame(x: 0, y: 0, width: 100, height: 24),
                isActionable: true, value: "private-sentinel", sensitivity: sensitivity
            )
            XCTAssertNil(field.value)
            XCTAssertFalse(String(decoding: try JSONEncoder().encode(field), as: UTF8.self).contains("private-sentinel"))
            let json = """
            {"stableID":"f1","role":"textField","label":"Input","value":"private-sentinel","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":"\(sensitivity.rawValue)"}
            """
            let decoded = try JSONDecoder().decode(AXElement.self, from: Data(json.utf8))
            XCTAssertNil(decoded.value)
            XCTAssertFalse(String(decoding: try JSONEncoder().encode(decoded), as: UTF8.self).contains("private-sentinel"))
        }
    }
}
