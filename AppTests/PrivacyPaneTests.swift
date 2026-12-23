import XCTest
@testable import Perry

final class PrivacyPaneTests: XCTestCase {
    func testEachPaneOpensItsListInPrivacyAndSecurity() {
        XCTAssertEqual(
            PrivacyPane.accessibility.url.absoluteString,
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility"
        )
        XCTAssertEqual(PrivacyPane.screenRecording.url.query, "Privacy_ScreenCapture")
        XCTAssertEqual(PrivacyPane.inputMonitoring.url.query, "Privacy_ListenEvent")
        XCTAssertEqual(PrivacyPane.microphone.url.query, "Privacy_Microphone")
        XCTAssertEqual(
            PrivacyPane.screenRecording.legacyURL.absoluteString,
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        )
    }
}
