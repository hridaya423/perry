import AppKit
import Foundation
import ImageIO
import PerryBrain
import XCTest
@testable import Perry

final class ProviderEvidenceTests: XCTestCase {
    func testOutcomeNeverCallsAnUnconfirmedSendAConfirmedOne() throws {
        func turn(_ outcome: ScreenLiveOutcome, unconfirmed: Bool, receipts: [ScreenLiveReceipt], completed: Int, attempted: Int) -> ScreenLiveTurn {
            ScreenLiveTurn(
                outcome: outcome, requested: 3, attempted: attempted, completed: completed, receipts: receipts,
                sentUnconfirmed: unconfirmed, messages: [], next: nil, durationMilliseconds: nil, timeline: nil
            )
        }
        let confirmed = LiveToolRoute.outcomeSummary(
            turn(.completed, unconfirmed: false, receipts: [], completed: 3, attempted: 3), next: nil, presented: true
        )
        XCTAssertEqual(confirmed["status"], .string("confirmed"))
        XCTAssertEqual(confirmed["confirmed"], .bool(true))
        XCTAssertEqual(confirmed["steps"]?["remaining"], .number(0))

        let receipt = ScreenLiveReceipt(index: 1, action: "click", status: .sentUnconfirmed, detail: "")
        let unconfirmed = LiveToolRoute.outcomeSummary(
            turn(.completed, unconfirmed: true, receipts: [receipt], completed: 3, attempted: 3), next: nil, presented: false
        )
        XCTAssertEqual(unconfirmed["status"], .string("sentUnconfirmed"))
        XCTAssertEqual(unconfirmed["confirmed"], .bool(false))
        XCTAssertEqual(unconfirmed["uncertain"], .bool(true))
        XCTAssertEqual(unconfirmed["retrySafe"], .bool(false))
        XCTAssertEqual(unconfirmed["unconfirmedSteps"], .array([.number(1)]))

        let stopped = LiveToolRoute.outcomeSummary(
            turn(.stoppedBeforeNext, unconfirmed: false, receipts: [], completed: 1, attempted: 1), next: nil, presented: true
        )
        XCTAssertEqual(stopped["confirmed"], .bool(false))
        XCTAssertEqual(stopped["steps"]?["remaining"], .number(2))
    }
}
