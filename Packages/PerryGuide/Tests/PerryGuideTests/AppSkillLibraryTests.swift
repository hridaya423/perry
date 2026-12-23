import XCTest
@testable import PerryGuide

final class AppSkillLibraryTests: XCTestCase {
    func testInvalidBundleIDsCannotEscapeTheSkillDirectory() {
        let library = AppSkillLibrary(storageDirectory: FileManager.default.temporaryDirectory)

        XCTAssertNil(library.skill(for: "../../secrets"))
        XCTAssertThrowsError(try library.save("bad", for: "../../secrets"))
    }
}
