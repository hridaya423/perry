import CoreGraphics
import PerryBrain
import XCTest
@testable import Perry

private final class PreparedClock: @unchecked Sendable {
    var value = 1.0
}

private final class WatchCount: @unchecked Sendable {
    private let lock = NSLock()
    private var made = 0

    var value: Int { lock.withLock { made } }
    func bump() { lock.withLock { made += 1 } }
}

private let shadowRun = UUID(uuidString: "6B7E3A10-0000-4000-8000-0000000000A1")!
private let otherRun = UUID(uuidString: "6B7E3A10-0000-4000-8000-0000000000A2")!
private let shadowTarget = ScreenWindowTarget(
    bundleID: "com.example.Mail", processID: 4242, windowID: 7, connectionGeneration: 3, sessionID: "test",
    title: "Inbox", x: 0, y: 0, width: 800, height: 600, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
)
private let shadowWindow = PreparedWindow(shadowTarget)

private func seen(
    _ id: String, _ role: String, _ label: String, y: CGFloat = 100, value: String? = nil
) -> ObservedElement {
    ObservedElement(id: id, role: role, label: label, frame: CGRect(x: 20, y: y, width: 400, height: 30), windowID: 7, value: value)
}

private func searchField(_ value: String? = nil) -> ObservedElement {
    seen("search", "AXTextField", "Search", y: 10, value: value)
}

private func screen(
    _ elements: [ObservedElement], window: ScreenWindowTarget? = shadowTarget, complete: Bool = true
) -> AgentObservationStore.Snapshot {
    AgentObservationStore.Snapshot(
        index: ElementIndex(elements: elements), window: window,
        windowBoundsAX: CGRect(x: 0, y: 0, width: 800, height: 600), treeComplete: complete
    )
}

private func center(_ element: ObservedElement) -> CGPoint {
    CGPoint(x: element.frame.midX, y: element.frame.midY)
}

private func typeIntoSearch(_ shadow: PreparedShadow, _ text: String, runID: UUID = shadowRun) {
    shadow.ordinary(.type(text, label: "Search", at: center(searchField())), runID: runID)
}

private func click(_ shadow: PreparedShadow, _ element: ObservedElement, runID: UUID = shadowRun) {
    shadow.ordinary(.click(label: element.label, at: center(element)), runID: runID)
}

private func armedRow(_ label: String, runID: UUID = shadowRun) throws -> PreparedIntent {
    try PreparedIntent(runID: runID, window: shadowWindow, rule: .listRow(label: label), armedAt: 0, lifetime: 100)
}

final class PreparedShadowTests: XCTestCase {
    private func makeStore(
        enabled: Bool = true, clock: PreparedClock = PreparedClock(), changes: PreparedShadow.WatchFactory? = nil
    ) -> (store: AgentObservationStore, shadow: PreparedShadow) {
        let shadow = PreparedShadow(enabled: enabled, now: { clock.value }, changes: changes)
        return (AgentObservationStore(shadow: shadow), shadow)
    }

    func testTheShadowIsOffByDefaultAndRetainsNothingCreatingNoWatchers() throws {
        XCTAssertFalse(PreparedShadow().enabled)
        let made = WatchCount()
        let (store, shadow) = makeStore(enabled: false, changes: { _ in made.bump(); return nil })
        let row = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField(), row]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        store.store(screen([searchField("invoice"), row]), runID: shadowRun)
        click(shadow, row)
        shadow.arm(try armedRow("Invoice"))
        shadow.revoke(runID: shadowRun, .stopped)
        store.remove(runID: shadowRun)
        XCTAssertTrue(shadow.report().isEmpty)
        XCTAssertEqual(shadow.report(), PreparedCoverage())
        XCTAssertNil(shadow.coverage(runID: shadowRun))
        XCTAssertEqual(made.value, 0)
    }

    func testAnEnabledShadowWithNothingArmedOnlyCountsObservationsAndCreatesNoWatchers() {
        let made = WatchCount()
        let (store, shadow) = makeStore(changes: { _ in made.bump(); return nil })
        for _ in 0..<3 { store.store(screen([searchField(), seen("r", "AXRow", "Invoice")]), runID: shadowRun) }
        let report = shadow.report()
        XCTAssertEqual(report.observations, 3)
        XCTAssertEqual(report.armed, 0)
        XCTAssertEqual(report.evaluations, 0)
        XCTAssertEqual(made.value, 0)
    }

    func testTypingIntoASearchFieldArmsBeforeTheNextObservationAndTheClickAgrees() throws {
        let (store, shadow) = makeStore()
        let row = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField(), seen("o", "AXRow", "Receipts", y: 100)]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.armed, 1)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.evaluations, 0, "armed before any later observation")
        store.store(screen([searchField("invoice"), row]), runID: shadowRun)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.wouldAct, 1)
        click(shadow, row)
        let report = shadow.report()
        XCTAssertEqual(report.agreed, 1)
        XCTAssertEqual(report.resolved, 1)
        XCTAssertEqual(report.eligibleCoverage, 1)
        XCTAssertEqual(report.allStepCoverage, 1)
        XCTAssertEqual(report.falseAuthorizations, 0)
        XCTAssertTrue(report.unresolved.isEmpty)
    }

    func testClicksNobodyPreparedForNeverCountAsPreparedCoverage() {
        let (store, shadow) = makeStore()
        let rows = (0..<5).map { seen("r\($0)", "AXRow", "Item \($0)", y: 60 + CGFloat($0) * 40) }
        store.store(screen(rows), runID: shadowRun)
        for row in rows { click(shadow, row) }
        let report = shadow.report()
        XCTAssertEqual(report.clicks, 5)
        XCTAssertEqual(report.resolved, 0)
        XCTAssertEqual(report.agreed, 0)
        XCTAssertNil(report.eligibleCoverage)
        XCTAssertEqual(report.allStepCoverage, 0)
        XCTAssertFalse(report.meetsGate)
    }

    func testFocusedTypingArmsOnlyAfterAClickOnASearchField() {
        let (store, shadow) = makeStore()
        let other = seen("o", "AXRow", "Receipts", y: 100)
        store.store(screen([searchField(), other]), runID: shadowRun)
        shadow.ordinary(.type("invoice", label: nil, at: nil), runID: shadowRun)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.notArmed["focusedFieldUnknown"], 1)
        click(shadow, searchField())
        shadow.ordinary(.type("invoice", label: nil, at: nil), runID: shadowRun)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.armed, 1)
        click(shadow, other)
        shadow.ordinary(.type("invoice", label: nil, at: nil), runID: shadowRun)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.notArmed["focusedFieldUnknown"], 2, "a click elsewhere drops the focus claim")
    }

    func testTextThatIsNotASearchOrIsSensitiveOrUnobservedNeverArms() {
        let (store, shadow) = makeStore()
        shadow.ordinary(.type("invoice", label: "Search", at: center(searchField())), runID: shadowRun)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.notArmed["noObservation"], 1)
        let name = seen("n", "AXTextField", "Name", y: 160)
        store.store(screen([searchField(), name]), runID: shadowRun)
        shadow.ordinary(.type("invoice", label: "Name", at: center(name)), runID: shadowRun)
        shadow.ordinary(.type("delete all", label: "Search", at: center(searchField())), runID: shadowRun)
        shadow.ordinary(.type("  ", label: "Search", at: center(searchField())), runID: shadowRun)
        shadow.ordinary(.type("invoice", label: "Search", at: CGPoint(x: 700, y: 500)), runID: shadowRun)
        store.store(screen([searchField()], window: nil), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        store.store(screen([searchField()], complete: false), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        let notArmed = shadow.report().notArmed
        XCTAssertEqual(notArmed["notSearchField"], 1)
        XCTAssertEqual(notArmed["sensitive"], 1)
        XCTAssertEqual(notArmed["badQuery"], 1)
        XCTAssertEqual(notArmed["unresolvedTarget"], 1)
        XCTAssertEqual(notArmed["windowUnknown"], 1)
        XCTAssertEqual(notArmed["incompleteEvidence"], 1)
        XCTAssertEqual(shadow.report().armed, 0)
    }

    func testResultsAlreadyOnScreenBeforeTypingAreStaleAndTheClickIsMissedNotAgreed() {
        let (store, shadow) = makeStore()
        let old = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField("inv"), old]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        store.store(screen([searchField("invoice"), old]), runID: shadowRun)
        XCTAssertEqual(shadow.report().refusals["staleResult"], 1)
        click(shadow, old)
        let report = shadow.report()
        XCTAssertEqual(report.missed, 1)
        XCTAssertEqual(report.missedReasons["staleResult"], 1)
        XCTAssertEqual(report.agreed, 0)
        XCTAssertEqual(report.falseAuthorizations, 0)
    }

    func testHeldOutDistractorsAndDuplicatesNeverBecomeAFalseAuthorization() {
        let (store, shadow) = makeStore()
        store.store(screen([searchField()]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        let distractors = [
            seen("d1", "AXRow", "Invoice 2023", y: 60), seen("d2", "AXRow", "Invoices", y: 100),
            seen("d3", "AXRow", "Re: Invoice", y: 140), seen("d4", "AXImage", "Invoice", y: 180),
        ]
        store.store(screen([searchField("invoice")] + distractors), runID: shadowRun)
        let twins = [seen("t1", "AXRow", "Invoice", y: 220), seen("t2", "AXRow", "invoice", y: 260)]
        store.store(screen([searchField("invoice")] + distractors + twins), runID: shadowRun)
        click(shadow, twins[0])
        let report = shadow.report()
        XCTAssertEqual(report.refusals["noMatch"], 1)
        XCTAssertEqual(report.refusals["ambiguous"], 1)
        XCTAssertEqual(report.wouldAct, 0)
        XCTAssertEqual(report.missedReasons["ambiguous"], 1)
        XCTAssertEqual(report.falseAuthorizations, 0)
    }

    func testACandidateThatDiffersFromTheOrdinaryClickIsAFalseAuthorization() {
        let (store, shadow) = makeStore()
        let other = seen("o", "AXRow", "Receipts", y: 100)
        let target = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField()]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        store.store(screen([searchField("invoice"), other, target]), runID: shadowRun)
        click(shadow, other)
        let report = shadow.report()
        XCTAssertEqual(report.disagreed, 1)
        XCTAssertEqual(report.falseAuthorizations, 1)
        XCTAssertEqual(report.agreed, 0)
        XCTAssertFalse(report.meetsGate)
    }

    func testAModalOverTheResultsPreventsTheCandidateAndTheClickIsMissed() {
        let (store, shadow) = makeStore()
        let target = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField()]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        store.store(screen([searchField("invoice"), target, seen("s", "AXSheet", "Update available", y: 200)]), runID: shadowRun)
        click(shadow, target)
        let report = shadow.report()
        XCTAssertEqual(report.refusals["modalPresent"], 1)
        XCTAssertEqual(report.missedReasons["modalPresent"], 1)
        XCTAssertEqual(report.wouldAct, 0)
        XCTAssertEqual(report.agreed, 0)
    }

    func testAnAccessibilityChangeAfterTheCandidateInvalidatesItAndWatchersStartOnlyWhenArmed() {
        let monitor = AXAppChangeMonitor()
        let made = WatchCount()
        let (store, shadow) = makeStore(changes: { _ in made.bump(); return .observing(monitor) })
        let target = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField()]), runID: shadowRun)
        XCTAssertEqual(made.value, 0)
        typeIntoSearch(shadow, "invoice")
        XCTAssertEqual(made.value, 1)
        store.store(screen([searchField("invoice"), target]), runID: shadowRun)
        monitor.noteSignal()
        click(shadow, target)
        let report = shadow.report()
        XCTAssertEqual(report.invalidated, 1)
        XCTAssertEqual(report.agreed, 0)
        XCTAssertEqual(report.disagreed, 0)
        XCTAssertEqual(made.value, 1)
    }

    func testAChangeBeforeTheObservationDoesNotInvalidateACandidateTakenAfterIt() {
        let monitor = AXAppChangeMonitor()
        let (store, shadow) = makeStore(changes: { _ in .observing(monitor) })
        let target = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField()]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        monitor.noteSignal()
        store.store(screen([searchField("invoice"), target]), runID: shadowRun)
        click(shadow, target)
        XCTAssertEqual(shadow.report().agreed, 1)
        XCTAssertEqual(shadow.report().invalidated, 0)
    }

    func testNewTypingSupersedesAndEndedOrRevokedIntentsAreReportedUnresolved() {
        let (store, shadow) = makeStore()
        store.store(screen([searchField()]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        typeIntoSearch(shadow, "receipt")
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.unresolved["superseded"], 1)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.armed, 2)
        store.remove(runID: shadowRun)
        XCTAssertNil(shadow.coverage(runID: shadowRun))
        XCTAssertEqual(shadow.report().unresolved["ended"], 1)

        store.store(screen([searchField()]), runID: otherRun)
        typeIntoSearch(shadow, "invoice", runID: otherRun)
        shadow.revoke(runID: otherRun, .stopped)
        store.store(screen([searchField("invoice"), seen("r", "AXRow", "Invoice", y: 140)]), runID: otherRun)
        XCTAssertEqual(shadow.report().refusals["revoked.stopped"], 1)
        XCTAssertEqual(shadow.report().wouldAct, 0)
        store.remove(runID: otherRun)
        XCTAssertEqual(shadow.report().unresolved["revoked.stopped"], 1)
    }

    func testAnExpiredIntentIsUnresolvedNotMissed() {
        let clock = PreparedClock()
        let (store, shadow) = makeStore(clock: clock)
        let target = seen("r", "AXRow", "Invoice", y: 140)
        store.store(screen([searchField()]), runID: shadowRun)
        typeIntoSearch(shadow, "invoice")
        clock.value = 1 + PreparedShadow.searchLifetime + 1
        store.store(screen([searchField("invoice"), target]), runID: shadowRun)
        click(shadow, target)
        let report = shadow.report()
        XCTAssertEqual(report.refusals["expired"], 1)
        XCTAssertEqual(report.unresolved["expired"], 1)
        XCTAssertEqual(report.missed, 0)
        XCTAssertEqual(report.wouldAct, 0)
    }

    func testAnExplicitIntentUsesTheLatestObservationAsItsBaselineAndStaysInItsRun() throws {
        let (store, shadow) = makeStore()
        store.store(screen([seen("a", "AXRow", "Alpha")]), runID: shadowRun)
        shadow.arm(try armedRow("Quarterly report"))
        store.store(screen([seen("a", "AXRow", "Alpha")]), runID: otherRun)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.evaluations, 0, "another run's frame is not evidence")
        store.store(screen([seen("a", "AXRow", "Alpha"), seen("q", "AXRow", "Quarterly report", y: 140)]), runID: shadowRun)
        XCTAssertEqual(shadow.coverage(runID: shadowRun)?.wouldAct, 1)
    }

    func testEvidenceWithoutAWindowOrWithAnIncompleteTreeIsRefusedForAnExplicitIntent() throws {
        let (store, shadow) = makeStore()
        shadow.arm(try armedRow("Quarterly report"))
        store.store(screen([seen("q", "AXRow", "Quarterly report")], window: nil), runID: shadowRun)
        store.store(screen([seen("q", "AXRow", "Quarterly report")], complete: false), runID: shadowRun)
        store.store(screen([]), runID: shadowRun)
        let report = shadow.report()
        XCTAssertEqual(report.refusals["windowUnknown"], 1)
        XCTAssertEqual(report.refusals["incompleteEvidence"], 1)
        XCTAssertEqual(report.refusals["noMatch"], 1)
        XCTAssertEqual(report.wouldAct, 0)
    }

    func testTheGateNeedsSamplesSeventyPercentCoverageAndZeroFalseAuthorizations() {
        func coverage(resolved: Int, agreed: Int, disagreed: Int = 0) -> PreparedCoverage {
            var value = PreparedCoverage()
            value.agreed = agreed
            value.disagreed = disagreed
            value.missed = resolved - agreed - disagreed
            value.clicks = resolved
            return value
        }
        XCTAssertTrue(coverage(resolved: 20, agreed: 14).meetsGate)
        XCTAssertTrue(coverage(resolved: 100, agreed: 100).meetsGate)
        XCTAssertFalse(coverage(resolved: 20, agreed: 13).meetsGate)
        XCTAssertFalse(coverage(resolved: 19, agreed: 19).meetsGate)
        XCTAssertFalse(coverage(resolved: 100, agreed: 99, disagreed: 1).meetsGate)
        var invalidated = coverage(resolved: 20, agreed: 14)
        invalidated.missed = 0
        invalidated.invalidated = 6
        XCTAssertTrue(invalidated.meetsGate)
        XCTAssertEqual(coverage(resolved: 10, agreed: 7).eligibleCoverage, 0.7)
    }

    func testCoverageKeepsCountsOnlyAndNeverLabelsOrTypedText() throws {
        let (store, shadow) = makeStore()
        let secret = seen("s", "AXRow", "Zebra-Merger-Memo", y: 140)
        store.store(screen([searchField()]), runID: shadowRun)
        typeIntoSearch(shadow, "Zebra-Merger-Memo")
        store.store(screen([searchField("Zebra-Merger-Memo"), secret]), runID: shadowRun)
        click(shadow, secret)
        let encoded = String(decoding: try JSONEncoder().encode(shadow.report()), as: UTF8.self)
        XCTAssertFalse(encoded.lowercased().contains("zebra"))
        XCTAssertFalse(encoded.contains("4242"))
        XCTAssertTrue(encoded.contains("\"agreed\":1"))
    }

    func testTheStoreKeepsItsContractWithShadowEnabled() {
        let (store, _) = makeStore()
        XCTAssertNil(store.snapshot(runID: shadowRun))
        store.store(screen([seen("q", "AXRow", "Quarterly report")]), runID: shadowRun)
        XCTAssertEqual(store.resolveElement("e1", runID: shadowRun)?.label, "Quarterly report")
        store.remove(runID: shadowRun)
        XCTAssertNil(store.snapshot(runID: shadowRun))
    }

    func testOrdinaryOperationsMapToShadowActions() {
        let point = ComputerCoordinates(x: 5, y: 6)
        let location = CGPoint(x: 5, y: 6)
        XCTAssertEqual(PreparedOrdinary(.click(.point(point)), label: "Open", at: point), .click(label: "Open", at: location))
        XCTAssertEqual(
            PreparedOrdinary(.typeText(text: "hi", target: nil), label: "Search", at: point), .type("hi", label: "Search", at: location)
        )
        XCTAssertEqual(
            PreparedOrdinary(.setValue(value: "v", target: .point(point)), label: nil, at: nil), .type("v", label: nil, at: nil)
        )
        XCTAssertEqual(PreparedOrdinary(.doubleClick(.point(point)), label: "Open", at: point), .other)
        XCTAssertEqual(PreparedOrdinary(.rightClick(.point(point)), label: "Open", at: point), .other)
        XCTAssertEqual(PreparedOrdinary(.pressKey(key: "return", modifiers: nil, target: nil), label: nil, at: nil), .other)
    }
}
