import XCTest
@testable import Perry

final class TranscriptStabilityTests: XCTestCase {
    private func stable(_ updates: [(String, TimeInterval)]) -> TranscriptStability {
        var stability = TranscriptStability()
        for (text, time) in updates { stability.record(text, at: time) }
        return stability
    }

    func testWithoutEvidenceItUsesTheDefaultCadence() {
        let stability = stable([("open the file", 0)])
        XCTAssertEqual(stability.settleDelay(afterRelease: false, now: 1), 0.2, accuracy: 1e-9)
        XCTAssertEqual(stability.settleDelay(afterRelease: true, now: 1), 0.4, accuracy: 1e-9)
    }

    func testASlowRecognizerGetsALongerWaitThanAFastOne() {
        let slow = stable([("open", 0), ("open the", 0.3), ("open the file", 0.6), ("open the file now", 0.9)])
        XCTAssertEqual(slow.cadence, 0.3, accuracy: 1e-9)
        XCTAssertEqual(slow.settleDelay(afterRelease: false, now: 2), 0.4, accuracy: 1e-9)
        let fast = stable([("open", 0), ("open the", 0.05), ("open the file", 0.1), ("open the file now", 0.15)])
        XCTAssertEqual(fast.settleDelay(afterRelease: false, now: 2), 0.15, accuracy: 1e-9)
        XCTAssertLessThan(fast.settleDelay(afterRelease: true, now: 2), slow.settleDelay(afterRelease: true, now: 2))
    }

    func testNumbersAndNegationsWaitLongerBeforeTheyAreTrusted() {
        let plain = stable([("open the file", 0)])
        let number = stable([("set a timer for five", 0)])
        let digits = stable([("set a timer for 25", 0)])
        let negated = stable([("do not open it", 0)])
        let base = plain.settleDelay(afterRelease: false, now: 1)
        for risky in [number, digits, negated] {
            XCTAssertEqual(risky.settleDelay(afterRelease: false, now: 1), base * 1.75, accuracy: 1e-9)
        }
    }

    func testARevisedEarlierWordIsRiskyOnlyForAShortWhile() {
        let revised = stable([("send at to Mia", 1), ("send it to Mia", 1.2)])
        XCTAssertTrue(revised.endsRisky(now: 1.5))
        XCTAssertFalse(revised.endsRisky(now: 1.9))
    }

    func testTheWaitIsBounded() {
        let slowRisky = stable([("one", 0), ("one two", 0.3), ("one two three", 0.6), ("one two three four five", 0.9)])
        XCTAssertEqual(slowRisky.settleDelay(afterRelease: true, now: 2), TranscriptStability.riskyCeiling, accuracy: 1e-9)
    }

    func testResetForgetsEverything() {
        var stability = stable([("one", 0), ("one two", 0.3), ("one two three", 0.6), ("four", 0.9)])
        stability.reset()
        XCTAssertEqual(stability, TranscriptStability())
        XCTAssertEqual(stability.cadence, TranscriptStability.defaultCadence)
    }
}
