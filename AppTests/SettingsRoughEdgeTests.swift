import AuthenticationServices
import Foundation
import PerryBrain
import PerryCore
import XCTest
@testable import Perry

@MainActor
final class SettingsRoughEdgeTests: XCTestCase {
    func testProfileFieldsSaveOnlyWhenTheyChanged() {
        XCTAssertFalse(YouSettingsPage.isUnsaved("Name", profile: ["Name": "Ada"], saved: ["Name": "Ada"]))
        XCTAssertFalse(YouSettingsPage.isUnsaved("Name", profile: [:], saved: ["Name": ""]))
        XCTAssertTrue(YouSettingsPage.isUnsaved("Name", profile: ["Name": "Ada L"], saved: ["Name": "Ada"]))
        XCTAssertTrue(YouSettingsPage.isUnsaved("Work", profile: ["Work": "Math"], saved: [:]))
    }
}
