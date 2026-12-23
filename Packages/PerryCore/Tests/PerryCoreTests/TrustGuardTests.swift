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

    func testAPrivateWindowIsUsedOnlyOnceTheUserSaidYes() {
        let task = UUID()
        XCTAssertTrue(isBlocked("com.example.shop", "Apple Store: Checkout"))
        XCTAssertFalse(isBlocked("com.apple.finder", "Embankment"))
        TrustGuard.allow("com.example.shop", for: task)
        XCTAssertFalse(isBlocked("com.example.shop", "Apple Store: Checkout"))
        XCTAssertTrue(isBlocked("com.example.bank", "Online Banking"))
        TrustGuard.allow("com.lastpass.LastPass", for: task)
        XCTAssertTrue(isBlocked("com.lastpass.LastPass", "Vault"))
        TrustGuard.forget(task)
        XCTAssertTrue(isBlocked("com.example.shop", "Apple Store: Checkout"))
    }

    func testCustomBlocklistIsHonored() {
        let custom = TrustGuard(blockedBundleIDs: ["com.example.secretapp"], sensitiveTitleKeywords: [])
        XCTAssertTrue(isBlocked("com.example.SecretApp", "Vault", by: custom))
        XCTAssertFalse(isBlocked("com.apple.Safari", "Checkout", by: custom))
    }
}
