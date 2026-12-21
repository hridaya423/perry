import XCTest
@testable import Perry

final class DocumentToolsTests: XCTestCase {
    func testTheCharacterLimitNeverTrapsOnModelSuppliedNumbers() {
        XCTAssertEqual(DocumentReadExecutor.characterLimit(nil), 20_000)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(500), 500)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(500.9), 500)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(1e300), 20_000)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(.infinity), 20_000)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(.nan), 20_000)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(-1), 1)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(0), 1)
        XCTAssertEqual(DocumentReadExecutor.characterLimit(-.infinity), 20_000)
    }
}
