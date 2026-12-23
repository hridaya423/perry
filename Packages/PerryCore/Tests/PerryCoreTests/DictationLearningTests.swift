import XCTest
@testable import PerryCore

final class PersonalDictionaryLearnerTests: XCTestCase {
    private let t0 = Date()

    func testSingleSubstitutionLearned() {
        let learned = PersonalDictionaryLearner.learn(
            inserted: "meet wright at noon",
            observed: "meet right at noon",
            insertedAt: t0, observedAt: t0.addingTimeInterval(5)
        )
        XCTAssertEqual(learned, ["wright": "right"])
    }

    func testUnequalCountsLearnNothing() {
        XCTAssertTrue(PersonalDictionaryLearner.learn(
            inserted: "meet wright at noon",
            observed: "meet right there at noon",
            insertedAt: t0, observedAt: t0.addingTimeInterval(5)
        ).isEmpty)
    }
}
