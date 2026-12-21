import XCTest
@testable import Perry

final class SettingsPageTests: XCTestCase {
    func testSidebarMakesEveryPageReachableExactlyOnce() {
        let pages = SettingsPage.groups.flatMap(\.pages)
        XCTAssertEqual(Set(pages), Set(SettingsPage.allCases))
        XCTAssertEqual(pages.count, SettingsPage.allCases.count)
    }

    func testEveryOldTabOpensItsNewPage() {
        let expected: [String: SettingsPage] = [
            "general": .general,
            "voice": .voice,
            "runtimes": .brain,
            "integrations": .apps,
            "memory": .you,
            "safety": .privacy,
        ]
        for (old, page) in expected {
            XCTAssertEqual(SettingsPage(stored: old), page, old)
        }
        XCTAssertEqual(SettingsPage(stored: "unknown"), .general)
        for page in SettingsPage.allCases {
            XCTAssertEqual(SettingsPage(stored: page.rawValue), page)
        }
    }

    func testPerryToolPagesOpenTheMatchingPage() {
        XCTAssertEqual(SettingsPage(perryPage: "voice"), .voice)
        XCTAssertEqual(SettingsPage(perryPage: "apps"), .apps)
        XCTAssertEqual(SettingsPage(perryPage: "memory"), .you)
        XCTAssertEqual(SettingsPage(perryPage: "brain"), .brain)
        XCTAssertEqual(SettingsPage(perryPage: "perrys"), .brain)
        XCTAssertEqual(SettingsPage(perryPage: nil), .general)
    }
}
