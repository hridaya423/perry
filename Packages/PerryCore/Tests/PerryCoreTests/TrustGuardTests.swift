import XCTest
@testable import PerryCore

final class TrustGuardTests: XCTestCase {
    private func isBlocked(_ bundleID: String, _ title: String, by trust: TrustGuard = TrustGuard()) -> Bool {
        trust.isWindowBlocked(WindowContext(appBundleID: bundleID, title: title))
    }

    func testPasswordManagersAreBlocked() {
        XCTAssertTrue(isBlocked("com.agilebits.onepassword-osx", "1Password"))
        XCTAssertTrue(isBlocked("COM.LASTPASS.LASTPASS", "Vault"))
    }

    func testMacOSPermissionPromptsAreNeverPerrysToAnswer() {
        XCTAssertTrue(isBlocked("com.apple.UserNotificationCenter", ""))
        XCTAssertTrue(isBlocked("com.apple.SecurityAgent", ""))
    }

    func testASensitiveTitleIsBlocked() {
        XCTAssertTrue(isBlocked("com.apple.Safari", "Apple Store: Checkout"))
        XCTAssertFalse(isBlocked("com.apple.finder", "Desktop"))
    }

    func testNoWindowIsNeverBlocked() {
        XCTAssertFalse(TrustGuard().isWindowBlocked(nil))
    }

    func testCustomBlocklistIsHonored() {
        let custom = TrustGuard(blockedBundleIDs: ["com.example.secretapp"], sensitiveTitleKeywords: [])
        XCTAssertTrue(isBlocked("com.example.SecretApp", "Vault", by: custom))
        XCTAssertFalse(isBlocked("com.apple.Safari", "Checkout", by: custom))
    }
}
