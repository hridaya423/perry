import XCTest
@testable import Perry

@MainActor
final class RoutineOfferTests: XCTestCase {
    @MainActor private final class Harness {
        var onboarding = false
        var offered = false
        var presentations = 0
        lazy var offer = RoutineOffer(
            isOnboarding: { [unowned self] in onboarding },
            wasOffered: { [unowned self] in offered },
            markOffered: { [unowned self] in offered = true },
            present: { [unowned self] in presentations += 1 }
        )
    }

    func testTheCardAppearsOnceAfterTheFirstGUITask() {
        let harness = Harness()
        harness.offer.taskFinished(usedGUI: true)
        harness.offer.taskFinished(usedGUI: true)
        XCTAssertEqual(harness.presentations, 1)
        XCTAssertTrue(harness.offered)
    }
}
