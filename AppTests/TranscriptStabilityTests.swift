import XCTest
@testable import Perry

final class TranscriptStabilityTests: XCTestCase {
    private func stable(_ updates: [(String, TimeInterval)]) -> TranscriptStability {
        var stability = TranscriptStability()
        for (text, time) in updates { stability.record(text, at: time) }
        return stability
    }

    func testNumbersAndNegationsWaitLongerBeforeTheyAreTrusted() {
        let plain = stable([("open the file", 0)])
        let number = stable([("set a timer for five", 0)])
        let digits = stable([("set a timer for 25", 0)])
        let negated = stable([("do not open it", 0)])
        let base = plain.settleDelay(afterRelease: false, now: 1)
        let corrected = stable([("change city to Paris", 0.8), ("change city", 0.9)])
        let spoken = stable([("don’t click reply", 0)])
        let amount = stable([("pay 25 dollars", 0)])
        for risky in [number, digits, negated, corrected, spoken, amount] {
            XCTAssertEqual(risky.settleDelay(afterRelease: false, now: 1), base * 1.75, accuracy: 1e-9)
        }
    }
}
