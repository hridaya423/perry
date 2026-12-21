import CoreGraphics
import XCTest
@testable import Perry

private let preparedRun = UUID(uuidString: "6B7E3A10-0000-4000-8000-000000000001")!
private let preparedWindow = PreparedWindow(bundleID: "com.example.Mail", processID: 4242, windowID: 7, connectionGeneration: 3)
private let preparedBounds = CGRect(x: 0, y: 0, width: 800, height: 600)

private func element(
    _ id: String, _ role: String, _ label: String, y: CGFloat = 100, x: CGFloat = 20, width: CGFloat = 400, height: CGFloat = 30,
    value: String? = nil, enabled: Bool? = nil, windowID: Int64? = 7
) -> PreparedElement {
    PreparedElement(
        id: id, role: role, label: label, value: value, frame: CGRect(x: x, y: y, width: width, height: height),
        windowID: windowID, enabled: enabled
    )
}

private func field(_ value: String) -> PreparedElement {
    element("search", "AXTextField", "Search", y: 10, height: 24, value: value)
}

private func intent(
    _ rule: PreparedRule, scope: CGRect? = nil, armedAt: Double = 0, lifetime: Double = 30, budget: Int = 1,
    window: PreparedWindow = preparedWindow
) throws -> PreparedIntent {
    try PreparedIntent(runID: preparedRun, window: window, rule: rule, scope: scope, armedAt: armedAt, lifetime: lifetime, budget: budget)
}

private final class Harness {
    let intent: PreparedIntent
    var state: PreparedRuleState
    var sequence = 0
    var time = 1.0

    init(_ intent: PreparedIntent, baseline: [PreparedElement]? = nil, baselineWindow: PreparedWindow? = preparedWindow) {
        self.intent = intent
        state = PreparedRuleState(intent, baseline: baseline.map {
            PreparedObservation(
                runID: preparedRun, sequence: 0, window: baselineWindow, bounds: preparedBounds, elements: $0, at: 0.5,
                treeComplete: true, changeCount: nil
            )
        })
    }

    @discardableResult
    func feed(
        _ elements: [PreparedElement], window: PreparedWindow? = preparedWindow, bounds: CGRect = preparedBounds,
        run: UUID = preparedRun, complete: Bool = true, advance: Double = 0.01, observedCount: Int? = nil, currentCount: Int? = nil
    ) -> PreparedDecision {
        sequence += 1
        time += advance
        let observation = PreparedObservation(
            runID: run, sequence: sequence, window: window, bounds: bounds, elements: elements, at: time,
            treeComplete: complete, changeCount: observedCount
        )
        return state.evaluate(intent, observation, now: time, changeCount: currentCount)
    }

    func replay(_ observation: PreparedObservation) -> PreparedDecision {
        state.evaluate(intent, observation, now: observation.at, changeCount: nil)
    }
}

final class PreparedDecisionTests: XCTestCase {
    private let query = "Invoice"

    private func searching(
        scope: CGRect? = nil, budget: Int = 1, baseline: [PreparedElement]? = nil, baselineWindow: PreparedWindow? = preparedWindow
    ) throws -> Harness {
        Harness(
            try intent(try PreparedRule.search(query), scope: scope, budget: budget),
            baseline: baseline, baselineWindow: baselineWindow
        )
    }

    func testSearchResultFiresOnceAfterEmptyResultsForTheSameQuery() throws {
        let h = try searching()
        XCTAssertEqual(h.feed([field("Invoice")]).refusal, .noMatch)
        let decision = h.feed([field("Invoice"), element("r1", "AXRow", "Invoice", y: 100)])
        let candidate = try XCTUnwrap(decision.candidate)
        XCTAssertEqual(candidate.elementID, "r1")
        XCTAssertEqual(candidate.action, .select)
        XCTAssertEqual(candidate.window, preparedWindow)
        XCTAssertEqual(h.feed([field("Invoice"), element("r1", "AXRow", "Invoice", y: 100)]).refusal, .exhausted)
    }

    func testSearchResultRefusesWhenResultsWereAlreadyPresentAtArming() throws {
        let h = try searching()
        let present = [field("Invoice"), element("r1", "AXRow", "Invoice")]
        XCTAssertEqual(h.feed(present).refusal, .noTransition)
        XCTAssertEqual(h.feed(present).refusal, .noTransition)
    }

    func testHeldOutDistractorsNeverAuthorizeASearchResult() throws {
        let scope = CGRect(x: 0, y: 60, width: 800, height: 400)
        let h = try searching(scope: scope)
        XCTAssertEqual(h.feed([field("Invoice")]).refusal, .noMatch)
        let distractors: [(String, PreparedElement)] = [
            ("longer title", element("d1", "AXRow", "Invoice 2023")),
            ("plural", element("d2", "AXRow", "Invoices")),
            ("prefix reply", element("d3", "AXRow", "Re: Invoice")),
            ("suffix", element("d4", "AXRow", "Credit invoice")),
            ("lookalike digit", element("d5", "AXRow", "Inv0ice")),
            ("non-row role", element("d6", "AXImage", "Invoice")),
            ("button role", element("d7", "AXButton", "Invoice")),
            ("other window", element("d8", "AXRow", "Invoice", windowID: 99)),
            ("outside scope", element("d9", "AXRow", "Invoice", y: 520)),
            ("scrolled offscreen", element("d10", "AXRow", "Invoice", y: 2_000)),
            ("zero height", element("d11", "AXRow", "Invoice", height: 0)),
            ("sidebar above scope", element("d12", "AXLink", "Invoice", y: 20)),
        ]
        for (name, distractor) in distractors {
            XCTAssertEqual(h.feed([field("Invoice"), distractor]).refusal, .noMatch, name)
        }
        let real = element("real", "AXRow", "Invoice", y: 200)
        let combined = distractors.map(\.1) + [real]
        XCTAssertEqual(h.feed([field("Invoice")] + combined).candidate?.elementID, "real")
    }

    func testDuplicateNamesAreAmbiguousIncludingCaseAndDiacriticTwins() throws {
        for twin in ["Invoice", "INVOICE", "invoice ", "Invoïce", "Invoice"] {
            let h = try searching()
            h.feed([field("Invoice")])
            let decision = h.feed([
                field("Invoice"), element("a", "AXRow", "Invoice", y: 100), element("b", "AXRow", twin, y: 160),
            ])
            XCTAssertEqual(decision.refusal, .ambiguous(2), twin)
        }
    }

    func testAmbiguityCancelsTheTransitionUntilResultsClearAgain() throws {
        let h = try searching()
        h.feed([field("Invoice")])
        let a = element("a", "AXRow", "Invoice", y: 100)
        let b = element("b", "AXRow", "Invoice", y: 160)
        XCTAssertEqual(h.feed([field("Invoice"), a, b]).refusal, .ambiguous(2))
        XCTAssertEqual(h.feed([field("Invoice"), a]).refusal, .noTransition)
        XCTAssertEqual(h.feed([field("Invoice")]).refusal, .noMatch)
        XCTAssertEqual(h.feed([field("Invoice"), a]).candidate?.elementID, "a")
    }

    func testNestedReportsOfOneRowCollapseToTheBestRankedElement() throws {
        let h = try searching()
        h.feed([field("Invoice")])
        let row = element("row", "AXRow", "Invoice", y: 100, height: 40)
        let text = element("text", "AXStaticText", "Invoice", y: 105, x: 30, width: 80, height: 20)
        let link = element("link", "AXLink", "Invoice", y: 104, x: 28, width: 120, height: 24)
        XCTAssertEqual(h.feed([field("Invoice"), text, row, link]).candidate?.elementID, "link")
    }

    func testResultsFromAnEarlierQueryAreStaleEvenWhenTheLabelMatches() throws {
        let h = try searching()
        let old = element("old", "AXRow", "Invoice", y: 100)
        XCTAssertEqual(h.feed([field("Inv"), old]).refusal, .queryMismatch)
        XCTAssertEqual(h.feed([field("Invoice"), old]).refusal, .staleResult)
        XCTAssertEqual(h.feed([field("Invoice"), old]).refusal, .staleResult)
        XCTAssertEqual(h.feed([field("Invoice")]).refusal, .noMatch)
        XCTAssertEqual(h.feed([field("Invoice"), element("fresh", "AXRow", "Invoice", y: 100)]).candidate?.elementID, "fresh")
    }

    func testTheQueryMustBeEchoedByAFieldInTheWindow() throws {
        let h = try searching()
        XCTAssertEqual(h.feed([element("r", "AXRow", "Invoice")]).refusal, .queryNotEchoed)
        XCTAssertEqual(h.feed([field("Receipt"), element("r", "AXRow", "Invoice")]).refusal, .queryMismatch)
        let empty = element("search", "AXTextField", "Search", y: 10, value: nil)
        XCTAssertEqual(h.feed([empty, element("r", "AXRow", "Invoice")]).refusal, .queryNotEchoed)
        let otherWindowField = element("f2", "AXTextField", "Search", y: 10, value: "Invoice", windowID: 99)
        XCTAssertEqual(h.feed([otherWindowField, element("r", "AXRow", "Invoice")]).refusal, .queryNotEchoed)
    }

    func testModalSheetRefusesAndForcesAFreshTransition() throws {
        for modal in ["AXSheet", "AXDialog", "AXSystemDialog", "AXAlert", "AXPopover"] {
            let h = try searching()
            let match = element("r", "AXRow", "Invoice")
            h.feed([field("Invoice")])
            let cover = element("cover", modal, "Save changes?", y: 150)
            XCTAssertEqual(h.feed([field("Invoice"), match, cover]).refusal, .modalPresent, modal)
            XCTAssertEqual(h.feed([field("Invoice"), match]).refusal, .noTransition, modal)
            XCTAssertEqual(h.feed([field("Invoice")]).refusal, .noMatch, modal)
            XCTAssertNotNil(h.feed([field("Invoice"), match]).candidate, modal)
        }
    }

    func testGeometryChangeCancelsThePreparedTransition() throws {
        let h = try searching()
        let match = element("r", "AXRow", "Invoice")
        h.feed([field("Invoice")])
        let resized = CGRect(x: 0, y: 0, width: 900, height: 600)
        XCTAssertEqual(h.feed([field("Invoice"), match], bounds: resized).refusal, .geometryChanged)
        XCTAssertEqual(h.feed([field("Invoice"), match], bounds: resized).refusal, .noTransition)
        h.feed([field("Invoice")], bounds: resized)
        XCTAssertNotNil(h.feed([field("Invoice"), match], bounds: resized).candidate)
    }

    func testIncompleteEvidenceNeverCountsAsAnEmptyBaseline() throws {
        let h = try searching()
        let match = element("r", "AXRow", "Invoice")
        XCTAssertEqual(h.feed([], complete: false).refusal, .incompleteEvidence)
        XCTAssertEqual(h.feed([field("Invoice"), match]).refusal, .noTransition)
        XCTAssertEqual(h.feed([field("Invoice"), match], bounds: .zero).refusal, .incompleteEvidence)
    }

    func testStaleEvidenceByAgeArmingAndAccessibilityChange() throws {
        let armed = try intent(.listRow(label: "Quarterly report"), armedAt: 10, lifetime: 30)
        let row = element("r", "AXRow", "Quarterly report")
        func observation(_ sequence: Int, at: Double, count: Int?) -> PreparedObservation {
            PreparedObservation(
                runID: preparedRun, sequence: sequence, window: preparedWindow, bounds: preparedBounds, elements: [row],
                at: at, treeComplete: true, changeCount: count
            )
        }
        var state = PreparedRuleState(armed)
        XCTAssertEqual(state.evaluate(armed, observation(1, at: 9, count: nil), now: 10.1, changeCount: nil).refusal, .staleEvidence)
        XCTAssertEqual(state.evaluate(armed, observation(2, at: 11, count: nil), now: 12.5, changeCount: nil).refusal, .staleEvidence)
        XCTAssertEqual(state.evaluate(armed, observation(3, at: 13, count: 4), now: 13.01, changeCount: 5).refusal, .staleEvidence)
        XCTAssertEqual(state.evaluate(armed, observation(4, at: 14, count: 5), now: 14.01, changeCount: 5).refusal, .noTransition)
    }

    func testExpiredIntentNeverFiresAndStaysExpired() throws {
        let armed = try intent(.listRow(label: "Quarterly report"), armedAt: 0, lifetime: 5)
        var state = PreparedRuleState(armed)
        func observation(_ sequence: Int, _ elements: [PreparedElement], at: Double) -> PreparedObservation {
            PreparedObservation(
                runID: preparedRun, sequence: sequence, window: preparedWindow, bounds: preparedBounds, elements: elements,
                at: at, treeComplete: true, changeCount: nil
            )
        }
        XCTAssertEqual(state.evaluate(armed, observation(1, [], at: 1), now: 1, changeCount: nil).refusal, .noMatch)
        let late = observation(2, [element("r", "AXRow", "Quarterly report")], at: 5.2)
        XCTAssertEqual(state.evaluate(armed, late, now: 5.2, changeCount: nil).refusal, .expired)
        let early = observation(3, [element("r", "AXRow", "Quarterly report")], at: 2)
        XCTAssertEqual(state.evaluate(armed, early, now: 2, changeCount: nil).refusal, .expired)
    }

    func testRunWindowAndQueryIdentityMustAllMatch() throws {
        let h = try searching()
        let rows = [field("Invoice"), element("r", "AXRow", "Invoice")]
        h.feed([field("Invoice")])
        XCTAssertEqual(h.feed(rows, run: UUID()).refusal, .runMismatch)
        XCTAssertEqual(h.feed(rows, window: nil).refusal, .windowUnknown)
        let variants = [
            PreparedWindow(bundleID: "com.example.Other", processID: 4242, windowID: 7, connectionGeneration: 3),
            PreparedWindow(bundleID: "com.example.Mail", processID: 4243, windowID: 7, connectionGeneration: 3),
            PreparedWindow(bundleID: "com.example.Mail", processID: 4242, windowID: 8, connectionGeneration: 3),
            PreparedWindow(bundleID: "com.example.Mail", processID: 4242, windowID: 7, connectionGeneration: 4),
        ]
        for variant in variants {
            XCTAssertEqual(h.feed(rows, window: variant).refusal, .windowMismatch, "\(variant)")
        }
        XCTAssertNotNil(h.feed(rows).candidate, "refused identities consumed nothing")
    }

    func testTheSameObservationNeverFiresTwice() throws {
        let h = try searching(budget: 3)
        h.feed([field("Invoice")])
        let seen = PreparedObservation(
            runID: preparedRun, sequence: 50, window: preparedWindow, bounds: preparedBounds,
            elements: [field("Invoice"), element("r", "AXRow", "Invoice")], at: 1.5, treeComplete: true, changeCount: nil
        )
        XCTAssertNotNil(h.replay(seen).candidate)
        XCTAssertEqual(h.replay(seen).refusal, .replayedObservation)
        let older = PreparedObservation(
            runID: seen.runID, sequence: 49, window: seen.window, bounds: seen.bounds, elements: seen.elements,
            at: 1.6, treeComplete: true, changeCount: nil
        )
        XCTAssertEqual(h.replay(older).refusal, .replayedObservation)
    }

    func testANewFrameAloneCannotRearmWithinTheBudget() throws {
        let h = try searching(budget: 2)
        let rows = [field("Invoice"), element("r", "AXRow", "Invoice")]
        h.feed([field("Invoice")])
        XCTAssertNotNil(h.feed(rows).candidate)
        for _ in 0..<5 { XCTAssertEqual(h.feed(rows).refusal, .noTransition) }
        h.feed([field("Invoice")])
        XCTAssertNotNil(h.feed(rows).candidate)
        h.feed([field("Invoice")])
        XCTAssertEqual(h.feed(rows).refusal, .exhausted)
        XCTAssertEqual(h.feed(rows).refusal, .exhausted)
    }

    func testRevocationIsTerminalForEveryReason() throws {
        for reason in PreparedRevocation.allCases {
            let h = try searching()
            h.feed([field("Invoice")])
            h.state.revoke(reason)
            let rows = [field("Invoice"), element("r", "AXRow", "Invoice")]
            XCTAssertEqual(h.feed(rows).refusal, .revoked(reason))
            h.feed([field("Invoice")])
            XCTAssertEqual(h.feed(rows).refusal, .revoked(reason))
        }
    }

    func testButtonFiresOnlyOnTheDisabledToEnabledTransition() throws {
        let h = Harness(try intent(.buttonEnabled(label: "Continue")))
        XCTAssertEqual(h.feed([element("b", "AXButton", "Continue", enabled: false)]).refusal, .notEnabled)
        XCTAssertEqual(h.feed([element("b", "AXButton", "Continue", enabled: false)]).refusal, .notEnabled)
        let decision = h.feed([element("b", "AXButton", "Continue", enabled: true)])
        XCTAssertEqual(decision.candidate?.action, .press)
        XCTAssertEqual(decision.candidate?.elementID, "b")
    }

    func testAButtonAlreadyEnabledAtArmingIsNotATransition() throws {
        let h = Harness(try intent(.buttonEnabled(label: "Continue")))
        let enabled = element("b", "AXButton", "Continue", enabled: true)
        XCTAssertEqual(h.feed([enabled]).refusal, .noTransition)
        XCTAssertEqual(h.feed([enabled]).refusal, .noTransition)
    }

    func testAButtonWithUnknownEnabledStateAndTwinsRefuse() throws {
        let unknown = Harness(try intent(.buttonEnabled(label: "Continue")))
        for _ in 0..<3 { XCTAssertEqual(unknown.feed([element("b", "AXButton", "Continue", enabled: nil)]).refusal, .enabledUnknown) }
        let twins = Harness(try intent(.buttonEnabled(label: "Continue")))
        twins.feed([element("b", "AXButton", "Continue", enabled: false)])
        let both = [element("b", "AXButton", "Continue", y: 100, enabled: true), element("c", "AXButton", "continue", y: 200, enabled: true)]
        XCTAssertEqual(twins.feed(both).refusal, .ambiguous(2))
    }

    func testAModalOverAnEnabledButtonRefuses() throws {
        let h = Harness(try intent(.buttonEnabled(label: "Continue")))
        h.feed([element("b", "AXButton", "Continue", enabled: false)])
        let decision = h.feed([element("b", "AXButton", "Continue", enabled: true), element("s", "AXSheet", "Update available")])
        XCTAssertEqual(decision.refusal, .modalPresent)
    }

    func testReorderedListResolvesTheCurrentPositionNotTheEarlierOne() throws {
        let h = Harness(try intent(.listRow(label: "Quarterly report"), budget: 2))
        func list(_ order: [String]) -> [PreparedElement] {
            order.enumerated().map { index, label in element("row-\(label)", "AXRow", label, y: 60 + CGFloat(index) * 40) }
        }
        XCTAssertEqual(h.feed(list(["Alpha", "Beta", "Gamma"])).refusal, .noMatch)
        let first = try XCTUnwrap(h.feed(list(["Alpha", "Quarterly report", "Gamma"])).candidate)
        XCTAssertEqual(first.frame.minY, 100)
        XCTAssertEqual(h.feed(list(["Quarterly report", "Alpha", "Gamma"])).refusal, .noTransition, "a reorder is not a new transition")
        h.feed(list(["Alpha", "Gamma"]))
        let second = try XCTUnwrap(h.feed(list(["Alpha", "Gamma", "Quarterly report"])).candidate)
        XCTAssertEqual(second.frame.minY, 140)
        XCTAssertNotEqual(second.frame, first.frame)
    }

    func testAListWithTheTargetNamedTwiceRefusesUntilOneLeaves() throws {
        let h = Harness(try intent(.listRow(label: "Quarterly report")))
        h.feed([element("a", "AXRow", "Alpha")])
        let both = [element("q1", "AXRow", "Quarterly report", y: 60), element("q2", "AXRow", "Quarterly report", y: 100)]
        XCTAssertEqual(h.feed(both).refusal, .ambiguous(2))
        XCTAssertEqual(h.feed([both[1]]).refusal, .noTransition)
    }

    func testSensitiveSubjectsCannotBeArmedAndBenignOnesCan() {
        let sensitive = [
            "Delete", "Remove account", "Send message", "Empty Trash", "Sign Out", "Sign-out", "Pay now", "Buy", "Submit order",
            "Confirm", "Log out", "Uninstall Notes", "Reset settings", "Erase disk", "Publish", "Transfer funds", "Quit",
            "Wipe device", "Revoke access", "Share with everyone", "Password", "Unsubscribe", "Install update", "Grant access",
        ]
        for label in sensitive {
            XCTAssertThrowsError(try PreparedRule.search(label), label) { XCTAssertEqual($0 as? PreparedArmError, .sensitiveSubject, label) }
            for rule in [PreparedRule.buttonEnabled(label: label), .listRow(label: label)] {
                XCTAssertThrowsError(try intent(rule), label) { XCTAssertEqual($0 as? PreparedArmError, .sensitiveSubject, label) }
            }
        }
        for label in ["Invoice", "Quarterly report", "Settings", "Continue", "Open", "Inbox", "Photos", "Notes", "Next"] {
            XCTAssertNoThrow(try intent(.listRow(label: label)), label)
            XCTAssertNoThrow(try PreparedRule.search(label), label)
        }
    }

    func testIntentRejectsEmptySubjectsAndOutOfRangeLifetimeAndBudget() {
        XCTAssertThrowsError(try intent(.listRow(label: "  "))) { XCTAssertEqual($0 as? PreparedArmError, .emptySubject) }
        XCTAssertThrowsError(try intent(.listRow(label: String(repeating: "a", count: 201)))) {
            XCTAssertEqual($0 as? PreparedArmError, .subjectTooLong)
        }
        for lifetime in [0.0, -1, 121, .infinity, .nan] {
            XCTAssertThrowsError(try intent(.listRow(label: "Open"), lifetime: lifetime), "\(lifetime)") {
                XCTAssertEqual($0 as? PreparedArmError, .badLifetime)
            }
        }
        for budget in [0, -1, 6] {
            XCTAssertThrowsError(try intent(.listRow(label: "Open"), budget: budget), "\(budget)") {
                XCTAssertEqual($0 as? PreparedArmError, .badBudget)
            }
        }
    }

    func testARuleCanOnlyNameItsOwnActionWhateverTheWindowShows() throws {
        XCTAssertEqual(try PreparedRule.search("a").action, .select)
        XCTAssertEqual(PreparedRule.listRow(label: "a").action, .select)
        XCTAssertEqual(PreparedRule.buttonEnabled(label: "a").action, .press)
        let h = Harness(try intent(.listRow(label: "Open")))
        h.feed([])
        let hostile = element("x", "AXRow", "Open", windowID: 7)
        let decision = h.feed([hostile, element("y", "AXButton", "Delete everything", enabled: true), element("z", "AXRow", "Send")])
        XCTAssertEqual(decision.candidate?.elementID, "x")
        XCTAssertEqual(decision.candidate?.action, .select)
    }

    func testASearchQueryKeepsOnlyADigest() throws {
        let rule = try PreparedRule.search("Zebra merger memo")
        let described = String(describing: rule) + String(reflecting: rule)
        XCTAssertFalse(described.lowercased().contains("zebra"))
        guard case .searchResult(let stored) = rule else { return XCTFail("expected a search rule") }
        XCTAssertTrue(stored.matches("  ZEBRA   Merger memo "))
        XCTAssertFalse(stored.matches("Zebra merger memos"))
        XCTAssertThrowsError(try PreparedQuery("   ")) { XCTAssertEqual($0 as? PreparedArmError, .emptySubject) }
    }

    func testArmingAgainstABaselineFiresOnTheFirstFreshMatch() throws {
        let h = try searching(baseline: [element("old", "AXRow", "Receipts")])
        let decision = h.feed([field("Invoice"), element("r", "AXRow", "Invoice")])
        XCTAssertEqual(decision.candidate?.elementID, "r")
    }

    func testBaselineResultsThatAlreadyMatchPredateTheQuery() throws {
        let h = try searching(baseline: [element("old", "AXRow", "Invoice")])
        let rows = [field("Invoice"), element("old", "AXRow", "Invoice")]
        XCTAssertEqual(h.feed(rows).refusal, .staleResult)
        XCTAssertEqual(h.feed([field("Invoice")]).refusal, .noMatch)
        XCTAssertNotNil(h.feed(rows).candidate)
    }

    func testAnUnusableBaselineSeedsNothing() throws {
        let other = PreparedWindow(bundleID: "com.example.Mail", processID: 4242, windowID: 8, connectionGeneration: 3)
        let match = [field("Invoice"), element("r", "AXRow", "Invoice")]
        let wrongWindow = try searching(baseline: [], baselineWindow: other)
        XCTAssertEqual(wrongWindow.feed(match).refusal, .noTransition)
        let covered = try searching(baseline: [element("sheet", "AXSheet", "Heads up")])
        XCTAssertEqual(covered.feed(match).refusal, .noTransition)
    }

    func testRandomizedTracesNeverAuthorizeOutsideTheIntent() throws {
        let scope = CGRect(x: 0, y: 60, width: 800, height: 420)
        for seed: UInt64 in [0xDEC0DE, 0xFEEDFACE, 0x5EED_0003, 0xBAD5EED, 0x0123_4567_89AB] {
            var rng = SplitMix64(seed: seed)
            for trace in 0..<40 {
                let budget = Int(rng.next() % 3) + 1
                let searches = trace % 2 == 0
                let rule: PreparedRule = try searches ? PreparedRule.search(query) : .listRow(label: query)
                let armed = try intent(rule, scope: scope, armedAt: 0, lifetime: 100, budget: budget)
                var state = PreparedRuleState(armed)
                var fired = 0
                var frameTime = 1.0
                for sequence in 1...60 {
                    frameTime += 0.01
                    var elements: [PreparedElement] = []
                    let echo = rng.next() % 5 == 0 ? "Inv" : "Invoice"
                    if searches || rng.next() % 2 == 0 { elements.append(field(echo)) }
                    for index in 0..<Int(rng.next() % 5) {
                        let label = ["Invoice", "Invoice", "Invoices", "INVOICE", "Receipt", "Invoice 2"][Int(rng.next() % 6)]
                        let role = ["AXRow", "AXRow", "AXLink", "AXStaticText", "AXImage", "AXButton"][Int(rng.next() % 6)]
                        let y = CGFloat(Int(rng.next() % 700)) - 60
                        let windowID: Int64 = rng.next() % 6 == 0 ? 99 : 7
                        elements.append(element("e\(index)", role, label, y: y, windowID: windowID))
                    }
                    if rng.next() % 12 == 0 { elements.append(element("modal", "AXSheet", "Heads up")) }
                    let observation = PreparedObservation(
                        runID: preparedRun, sequence: sequence, window: rng.next() % 15 == 0 ? nil : preparedWindow,
                        bounds: preparedBounds, elements: elements, at: frameTime, treeComplete: rng.next() % 20 != 0,
                        changeCount: nil
                    )
                    guard let candidate = state.evaluate(armed, observation, now: frameTime, changeCount: nil).candidate else { continue }
                    fired += 1
                    XCTAssertEqual(PreparedText.key(candidate.label), PreparedText.key(query), "seed \(seed) trace \(trace)")
                    XCTAssertEqual(candidate.window, preparedWindow)
                    XCTAssertEqual(candidate.action, .select)
                    XCTAssertTrue(PreparedGuards.rowRoles.contains(candidate.role), candidate.role)
                    XCTAssertTrue(scope.contains(CGPoint(x: candidate.frame.midX, y: candidate.frame.midY)))
                    XCTAssertTrue(preparedBounds.intersects(candidate.frame))
                    XCTAssertFalse(elements.contains { PreparedGuards.modalRoles.contains($0.role) })
                    XCTAssertTrue(observation.treeComplete)
                    let rivals = Set(elements.filter { other in
                        PreparedGuards.rowRoles.contains(other.role) && other.windowID == 7
                            && PreparedText.key(other.label) == PreparedText.key(query)
                            && scope.contains(CGPoint(x: other.frame.midX, y: other.frame.midY))
                            && preparedBounds.intersects(other.frame)
                    }.map(\.frame))
                    XCTAssertEqual(rivals.count, 1, "seed \(seed) trace \(trace): a unique visible match is required")
                    if searches {
                        XCTAssertTrue(elements.contains { $0.role == "AXTextField" && PreparedText.key($0.value ?? "") == "invoice" })
                    }
                }
                XCTAssertLessThanOrEqual(fired, budget)
            }
        }
    }
}

private struct SplitMix64 {
    var state: UInt64

    init(seed: UInt64) { state = seed }

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
