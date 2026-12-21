import CoreGraphics
import PerryBrain
import PerryGuide
import XCTest
@testable import Perry

private let actRun = UUID(uuidString: "6B7E3A10-0000-4000-8000-0000000000C1")!
private let actWindow = PreparedWindow(bundleID: "com.apple.finder", processID: 321, windowID: 9, connectionGeneration: 2)
private let actBounds = CGRect(x: 0, y: 0, width: 900, height: 600)
private let actScope = CGRect(x: 200, y: 60, width: 700, height: 540)
private let actQuery = "Budget 2026.xlsx"

private func actElement(
    _ id: String, _ role: String, _ label: String, x: CGFloat = 220, y: CGFloat = 120, value: String? = nil
) -> PreparedElement {
    PreparedElement(
        id: id, role: role, label: label, value: value, frame: CGRect(x: x, y: y, width: 400, height: 24),
        windowID: 9, enabled: nil
    )
}

private func actField(_ value: String) -> PreparedElement {
    actElement("search", "AXTextField", "Search", x: 600, y: 20, value: value)
}

private func actRow(_ id: String = "r1", y: CGFloat = 120, label: String = actQuery) -> PreparedElement {
    actElement(id, "AXRow", label, y: y)
}

private struct ActStep {
    var elements: [PreparedElement]
    var countBefore = 0
    var duringCapture = 0
    var nilCount = false
}

private final class ActScript: @unchecked Sendable {
    private let lock = NSLock()
    private var steps: [ActStep]
    private var time = 1.0
    private var changes = 0
    private(set) var observed = 0

    init(_ steps: [ActStep]) { self.steps = steps }

    func ports() -> PreparedActPorts {
        PreparedActPorts(
            observe: { [self] sequence in lock.withLock {
                observed += 1
                time += 0.05
                let step = steps.count > 1 ? steps.removeFirst() : steps[0]
                changes += step.countBefore
                let seen = changes
                changes += step.duringCapture
                return PreparedObservation(
                    runID: actRun, sequence: sequence, window: actWindow, bounds: actBounds, elements: step.elements,
                    at: time, treeComplete: true, changeCount: step.nilCount ? nil : seen
                )
            } },
            changeCount: { [self] in lock.withLock { changes } },
            now: { [self] in lock.withLock { time } },
            waitForChange: { [self] seconds in lock.withLock { time += seconds } },
            pause: { [self] seconds in lock.withLock { time += seconds } }
        )
    }
}

private func actIntent(lifetime: Double = 20) throws -> PreparedIntent {
    try PreparedIntent(runID: actRun, window: actWindow, rule: .search(actQuery), scope: actScope, armedAt: 1.0, lifetime: lifetime)
}

private func actBaseline(_ elements: [PreparedElement]? = nil) -> PreparedObservation {
    PreparedObservation(
        runID: actRun, sequence: 0, window: actWindow, bounds: actBounds, elements: elements ?? [actField("")], at: 1.0,
        treeComplete: true, changeCount: 0
    )
}

private func await_(_ steps: [ActStep], baseline: [PreparedElement]? = nil) async throws -> (PreparedAwaitResult, ActScript) {
    let script = ActScript(steps)
    let result = try await PreparedAwait.result(try actIntent(), baseline: actBaseline(baseline), ports: script.ports())
    return (result, script)
}

private struct SearchFixtureTool: ToolExecutor {
    let spec: ToolSpec

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard let query = call.arguments["query"]?.stringValue else { return .text(call.id, "missing query", isError: true) }
        let intent = try PreparedIntent(runID: actRun, window: actWindow, rule: .search(query), scope: actScope, armedAt: 1, lifetime: 20)
        let script = ActScript([ActStep(elements: [actField(query), actRow("old", label: "Budget 2025.xlsx"), actRow(y: 180)])])
        let result = try await PreparedAwait.result(intent, baseline: actBaseline(), ports: script.ports())
        guard case .ready(let row, _) = result, row.label == actQuery else {
            return .text(call.id, "no matching row", isError: true)
        }
        return .text(call.id, "Synthetic fixture selected " + row.label)
    }
}

final class PreparedActTests: XCTestCase {
    @MainActor
    func testLiveModelPreparesOneExactSearchAgainstSyntheticResults() async throws {
        let process = try liveChatGPTProcess(root: directory())
        let provider = CodexAppServerProvider(process: process)
        let tools = SearchSelectTools(
            workers: ScreenWorkerService(configuration: nil), lease: nil, observations: AgentObservationStore(), enabled: true
        )
        let tool = SearchFixtureTool(spec: try XCTUnwrap(tools.executors.first?.spec))
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [tool]))
        let start = ContinuousClock.now
        var calls = 0
        var successes = 0
        var finish: AgentFinish?
        for await event in loop.run(
            system: "This is a synthetic test. screen.observe already ran. Finder is in front with an empty search field. Use the available tool to fulfill the request.",
            messages: [.user([.text("Find and select Budget 2026.xlsx without opening it.")])],
            context: ToolContext(surface: .agent), tier: .fast
        ) {
            switch event {
            case .toolCallStarted(let call):
                print("Live synthetic search time to model call", start.duration(to: .now))
                XCTAssertEqual(call.arguments["query"], .string(actQuery))
                calls += 1
            case .toolCallFinished(let result): if !result.isError { successes += 1 }
            case .finished(let reason): finish = reason
            default: break
            }
        }
        await provider.shutdown()
        XCTAssertEqual(finish, .completed)
        XCTAssertEqual(calls, 1)
        XCTAssertEqual(successes, 1)
    }

    func testReadyOnlyAfterTheSameRowHoldsStillAcrossTheQuietWindow() async throws {
        let (result, script) = try await await_([
            ActStep(elements: [actField(actQuery)]),
            ActStep(elements: [actField(actQuery), actRow()]),
            ActStep(elements: [actField(actQuery), actRow()]),
        ])
        guard case .ready(let candidate, let count) = result else { return XCTFail("\(result)") }
        XCTAssertEqual(candidate.label, actQuery)
        XCTAssertEqual(candidate.action, .select)
        XCTAssertEqual(count, 0)
        XCTAssertEqual(script.observed, 3)
    }

    func testARowSeenOnceIsHeldUntilALaterSightingAgrees() async throws {
        let (result, script) = try await await_([
            ActStep(elements: [actField(actQuery)]),
            ActStep(elements: [actField(actQuery), actRow()]),
        ])
        guard case .ready = result else { return XCTFail("\(result)") }
        XCTAssertGreaterThanOrEqual(script.observed, 3)
    }

    func testADuplicateStreamingInAfterTheFirstHitRefuses() async throws {
        let (result, _) = try await await_([
            ActStep(elements: [actField(actQuery)]),
            ActStep(elements: [actField(actQuery), actRow("r1", y: 120)]),
            ActStep(elements: [actField(actQuery), actRow("r1", y: 120), actRow("r2", y: 160)]),
        ])
        XCTAssertEqual(result, .refused(.ambiguous(2)))
    }

    func testAnAccessibilityChangeBetweenSightingsRestartsTheQuietWindow() async throws {
        let (result, script) = try await await_([
            ActStep(elements: [actField(actQuery)]),
            ActStep(elements: [actField(actQuery), actRow()]),
            ActStep(elements: [actField(actQuery), actRow()], countBefore: 1),
            ActStep(elements: [actField(actQuery), actRow()]),
        ])
        guard case .ready(_, let count) = result else { return XCTFail("\(result)") }
        XCTAssertEqual(count, 1)
        XCTAssertEqual(script.observed, 4)
    }

    func testAChangeDuringCaptureMakesThatObservationStale() async throws {
        let (result, _) = try await await_([
            ActStep(elements: [actField(actQuery)]),
            ActStep(elements: [actField(actQuery), actRow()], duringCapture: 1),
            ActStep(elements: [actField(actQuery), actRow()]),
            ActStep(elements: [actField(actQuery), actRow()]),
        ])
        guard case .ready(_, let count) = result else { return XCTFail("\(result)") }
        XCTAssertEqual(count, 1)
    }

    func testARowThatMovesAfterTheFirstSightingRefusesAsUnstable() async throws {
        let (result, _) = try await await_([
            ActStep(elements: [actField(actQuery)]),
            ActStep(elements: [actField(actQuery), actRow(y: 120)]),
            ActStep(elements: [actField(actQuery), actRow(y: 150)]),
        ])
        XCTAssertEqual(result, .refused(.staleEvidence))
    }

    func testTimesOutWithoutAnyRow() async throws {
        let (result, _) = try await await_([ActStep(elements: [actField(actQuery)])])
        XCTAssertEqual(result, .timedOut(last: .noMatch))
    }

    func testAFieldThatDoesNotShowTheQueryNeverReleasesARow() async throws {
        let (wrong, _) = try await await_([ActStep(elements: [actField("Budget"), actRow()])])
        XCTAssertEqual(wrong, .timedOut(last: .queryMismatch))
        let (absent, _) = try await await_([ActStep(elements: [actRow()])])
        XCTAssertEqual(absent, .timedOut(last: .queryNotEchoed))
    }

    func testARowAlreadyShowingBeforeTheSearchWaitsForTheListToChange() async throws {
        let (result, _) = try await await_(
            [ActStep(elements: [actField(actQuery), actRow()])], baseline: [actField(""), actRow()]
        )
        XCTAssertEqual(result, .timedOut(last: .staleResult))
    }

    func testSidebarRowsOutsideTheResultsScopeNeverMatch() async throws {
        let sidebar = actElement("side", "AXRow", actQuery, x: -150, y: 120)
        let (result, _) = try await await_([ActStep(elements: [actField(actQuery), sidebar])])
        XCTAssertEqual(result, .timedOut(last: .noMatch))
    }

    func testADialogRefusesAtOnce() async throws {
        let (result, script) = try await await_([
            ActStep(elements: [actField(actQuery)]),
            ActStep(elements: [actField(actQuery), actRow(), actElement("sheet", "AXSheet", "Unable")]),
        ])
        XCTAssertEqual(result, .refused(.modalPresent))
        XCTAssertEqual(script.observed, 2)
    }

    func testObservationsWithoutAChangeCountRefuse() async throws {
        let (result, _) = try await await_([ActStep(elements: [actField(actQuery), actRow()], nilCount: true)])
        XCTAssertEqual(result, .refused(.incompleteEvidence))
    }

    func testCancellationStopsTheWaitInsteadOfAnswering() async throws {
        let script = ActScript([ActStep(elements: [actField(actQuery), actRow()])])
        let intent = try actIntent()
        let ports = script.ports()
        let baseline = actBaseline()
        let task = Task<PreparedAwaitResult, Error> {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await PreparedAwait.result(intent, baseline: baseline, ports: ports)
        }
        do {
            _ = try await task.value
            XCTFail("a cancelled wait must not return a result")
        } catch is CancellationError {}
        XCTAssertEqual(script.observed, 0)
    }
}

private struct Fired {
    let intent: PreparedIntent
    var state: PreparedRuleState
    let candidate: PreparedCandidate

    init() throws {
        intent = try actIntent()
        var state = PreparedRuleState(intent, baseline: actBaseline())
        let first = PreparedObservation(
            runID: actRun, sequence: 1, window: actWindow, bounds: actBounds, elements: [actField(actQuery), actRow()], at: 1.1,
            treeComplete: true, changeCount: 0
        )
        guard let candidate = state.evaluate(intent, first, now: 1.1, changeCount: 0).candidate else {
            XCTFail("expected the rule to fire")
            throw CancellationError()
        }
        self.state = state
        self.candidate = candidate
    }

    mutating func confirm(_ observation: PreparedObservation, now: Double? = nil, changeCount: Int? = 0) -> PreparedDecision {
        state.confirm(candidate, intent, observation, now: now ?? observation.at, changeCount: changeCount)
    }
}

final class PreparedConfirmTests: XCTestCase {
    private func later(_ sequence: Int, _ elements: [PreparedElement]) -> PreparedObservation {
        PreparedObservation(
            runID: actRun, sequence: sequence, window: actWindow, bounds: actBounds, elements: elements,
            at: 1.0 + Double(sequence) / 10, treeComplete: true, changeCount: 0
        )
    }

    func testConfirmingSpendsNoBudgetAndAFurtherFiringIsStillExhausted() throws {
        var fired = try Fired()
        for sequence in 2...4 {
            XCTAssertNotNil(fired.confirm(later(sequence, [actField(actQuery), actRow()])).candidate)
        }
        let again = later(5, [actField(actQuery), actRow()])
        XCTAssertEqual(fired.state.evaluate(fired.intent, again, now: again.at, changeCount: 0).refusal, .exhausted)
    }

    func testConfirmRefusesAMovedRow() throws {
        var fired = try Fired()
        XCTAssertEqual(fired.confirm(later(2, [actField(actQuery), actRow(y: 200)])).refusal, .staleResult)
    }

    func testConfirmRefusesAfterRevocationAndExpiry() throws {
        var revoked = try Fired()
        revoked.state.revoke(.stopped)
        XCTAssertEqual(revoked.confirm(later(2, [actField(actQuery), actRow()])).refusal, .revoked(.stopped))

        var expired = try Fired()
        XCTAssertEqual(expired.confirm(later(2, [actField(actQuery), actRow()]), now: 99).refusal, .expired)
    }

    func testConfirmRefusesWhenTheAppChangedSinceTheObservation() throws {
        var fired = try Fired()
        XCTAssertEqual(fired.confirm(later(2, [actField(actQuery), actRow()]), changeCount: 3).refusal, .staleEvidence)
    }

    func testCandidatesAreTheSameRowOnlyAtTheSameSpot() throws {
        let candidate = try Fired().candidate
        func copy(frame: CGRect, label: String? = nil) -> PreparedCandidate {
            PreparedCandidate(
                intentID: candidate.intentID, runID: candidate.runID, window: candidate.window, elementID: "other",
                role: candidate.role, label: label ?? candidate.label, frame: frame, action: .select, sequence: 9
            )
        }
        XCTAssertTrue(candidate.isSame(as: copy(frame: candidate.frame.offsetBy(dx: 1, dy: 1))))
        XCTAssertFalse(candidate.isSame(as: copy(frame: candidate.frame.offsetBy(dx: 0, dy: 30))))
        XCTAssertFalse(candidate.isSame(as: copy(frame: candidate.frame, label: "Budget 2027.xlsx")))
    }
}

private final class SelectRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private(set) var selects = 0
    private(set) var clicks = 0
    private(set) var probes = 0

    func ports(
        select: PreparedAXSelectResult, click: (@Sendable () throws -> Void)? = nil, probe: PreparedSelectionState = .selected
    ) -> PreparedSelectionPorts {
        PreparedSelectionPorts(
            select: { [self] _ in lock.withLock { selects += 1 }; return select },
            click: { [self] _ in lock.withLock { clicks += 1 }; try click?() },
            probe: { [self] _ in lock.withLock { probes += 1 }; return probe }
        )
    }
}

private struct ClickFailure: Error {}

final class PreparedSelectTests: XCTestCase {
    private let candidate = PreparedCandidate(
        intentID: UUID(), runID: actRun, window: actWindow, elementID: "r1", role: "AXRow", label: actQuery,
        frame: CGRect(x: 220, y: 120, width: 400, height: 24), action: .select, sequence: 3
    )

    func testAccessibilitySelectionNeedsNoClick() async throws {
        let recorder = SelectRecorder()
        let outcome = try await PreparedSelect.perform(candidate, ports: recorder.ports(select: .selected))
        XCTAssertEqual(outcome, .verified(.accessibility))
        XCTAssertEqual(recorder.clicks, 0)
    }

    func testAnUnconfirmedAccessibilityWriteNeverFallsBackToAClick() async throws {
        let recorder = SelectRecorder()
        let outcome = try await PreparedSelect.perform(candidate, ports: recorder.ports(select: .unconfirmed))
        XCTAssertEqual(outcome, .unconfirmed(.accessibility))
        XCTAssertEqual(recorder.clicks, 0)
    }

    func testAContradictedRowNeverFallsBackToAClick() async throws {
        let recorder = SelectRecorder()
        let outcome = try await PreparedSelect.perform(candidate, ports: recorder.ports(select: .contradicted("not it")))
        XCTAssertEqual(outcome, .notAttempted("not it"))
        XCTAssertEqual(recorder.clicks, 0)
    }

    func testTheDriverClicksOnceWhenAccessibilityWroteNothingAndVerifiesTheRow() async throws {
        let recorder = SelectRecorder()
        let outcome = try await PreparedSelect.perform(candidate, ports: recorder.ports(select: .unavailable("icon view")))
        XCTAssertEqual(outcome, .verified(.driver))
        XCTAssertEqual(recorder.clicks, 1)
    }

    func testAClickThatDoesNotShowAsSelectedIsUnconfirmedNotRetried() async throws {
        for state in [PreparedSelectionState.notSelected, .unknown] {
            let recorder = SelectRecorder()
            let outcome = try await PreparedSelect.perform(candidate, ports: recorder.ports(select: .unavailable("x"), probe: state))
            XCTAssertEqual(outcome, .unconfirmed(.driver))
            XCTAssertEqual(recorder.clicks, 1)
        }
    }

    func testAClickCertainToHaveNotBeenSentIsReportedAsNotAttempted() async throws {
        let recorder = SelectRecorder()
        let ports = recorder.ports(select: .unavailable("icon view"), click: { throw PreparedClickError.notSent("window changed") })
        let outcome = try await PreparedSelect.perform(candidate, ports: ports)
        XCTAssertEqual(outcome, .notAttempted("icon view; window changed"))
        XCTAssertEqual(recorder.probes, 0)
    }

    func testAnyOtherClickErrorMeansTheEffectIsUnknown() async throws {
        let recorder = SelectRecorder()
        let outcome = try await PreparedSelect.perform(candidate, ports: recorder.ports(select: .unavailable("x"), click: { throw ClickFailure() }))
        XCTAssertEqual(outcome, .unconfirmed(.driver))
        XCTAssertEqual(recorder.clicks, 1)
        XCTAssertEqual(recorder.probes, 0)
    }

    func testAStopBeforeSelectionTouchesNothing() async throws {
        let recorder = SelectRecorder()
        let ports = recorder.ports(select: .selected)
        let candidate = self.candidate
        let task = Task<PreparedSelectionOutcome, Error> {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await PreparedSelect.perform(candidate, ports: ports)
        }
        do {
            _ = try await task.value
            XCTFail("a stopped run must not select")
        } catch is CancellationError {}
        XCTAssertEqual(recorder.selects, 0)
        XCTAssertEqual(recorder.clicks, 0)
    }
}

final class PreparedActSupportTests: XCTestCase {
    private func observed(_ id: String, _ role: String, _ label: String, value: String? = nil) -> ObservedElement {
        ObservedElement(id: id, role: role, label: label, frame: CGRect(x: 600, y: 20, width: 200, height: 24), windowID: 9, value: value)
    }

    func testSearchFieldNeedsExactlyOneEmptyField() {
        let one = observed("f", "AXTextField", "Search")
        guard case .success(let found) = PreparedAct.searchField(in: [one, observed("b", "AXButton", "Search")], hint: nil) else {
            return XCTFail("expected the one search field")
        }
        XCTAssertEqual(found.id, "f")
        XCTAssertEqual(PreparedAct.searchField(in: [observed("b", "AXButton", "Search")], hint: nil), .failure(.missing))
        XCTAssertEqual(
            PreparedAct.searchField(in: [one, observed("g", "AXSearchField", "Find")], hint: nil), .failure(.ambiguous(2))
        )
        XCTAssertEqual(PreparedAct.searchField(in: [observed("f", "AXTextField", "Search", value: "old")], hint: nil), .failure(.notEmpty))
    }

    func testSearchFieldHintNamesTheFieldByRoleAndLabel() {
        let elements = [observed("f", "AXTextField", "Search"), observed("g", "AXSearchField", "Find in folder")]
        guard case .success(let found) = PreparedAct.searchField(in: elements, hint: PreparedFieldHint(role: "AXSearchField", label: "find in folder")) else {
            return XCTFail("expected the hinted field")
        }
        XCTAssertEqual(found.id, "g")
        XCTAssertEqual(PreparedAct.searchField(in: elements, hint: PreparedFieldHint(role: "AXTextField", label: "Name")), .failure(.missing))
    }

    private func capture(scrollAreas: [CGRect], extra: [AXElement] = []) -> ScreenCapturedWindow {
        let areas = scrollAreas.enumerated().map { index, frame in
            AXElement(
                stableID: "area\(index)", role: .other, label: nil,
                frame: AXElementFrame(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height),
                isActionable: false, rawRole: "AXScrollArea", sensitivity: .ordinary
            )
        }
        return ScreenCapturedWindow(
            target: ScreenWindowTarget(
                bundleID: "com.apple.finder", processID: 321, windowID: 9, connectionGeneration: 2, sessionID: "test",
                title: "Search", x: 0, y: 0, width: 900, height: 600, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
            ),
            screenshotData: Data(), screenshotMIMEType: "image/jpeg", accessibilitySnapshot: nil,
            accessibilitySnapshotModel: AXSnapshot(appBundleID: "com.apple.finder", windowTitle: "Search", elements: areas + extra),
            snapshotID: nil
        )
    }

    func testResultsRegionIsTheLargestScrollAreaNotTheSidebar() {
        let sidebar = CGRect(x: 0, y: 60, width: 180, height: 540)
        let content = CGRect(x: 200, y: 60, width: 700, height: 540)
        XCTAssertEqual(PreparedAct.resultsRegion(in: capture(scrollAreas: [sidebar, content])), content)
    }

    func testResultsRegionIsMissingWhenNoScrollAreaIsBigEnough() {
        XCTAssertNil(PreparedAct.resultsRegion(in: capture(scrollAreas: [])))
        XCTAssertNil(PreparedAct.resultsRegion(in: capture(scrollAreas: [CGRect(x: 0, y: 60, width: 180, height: 300)])))
    }

    func testObservationMappingKeepsFieldValuesAndTheWindowIdentity() {
        let field = AXElement(
            stableID: "f", role: .textField, label: "Search", frame: AXElementFrame(x: 600, y: 20, width: 200, height: 24),
            isActionable: true, rawRole: "AXTextField", sensitivity: .ordinary
        )
        var captured = capture(scrollAreas: [], extra: [field])
        captured.elementDetails = ["f": ScreenElementDetail(value: actQuery)]
        let observation = PreparedObservation(captured: captured, runID: actRun, sequence: 4, at: 2, changeCount: 7)
        XCTAssertEqual(observation.window, actWindow)
        XCTAssertEqual(observation.sequence, 4)
        XCTAssertEqual(observation.changeCount, 7)
        XCTAssertEqual(observation.elements.first?.value, actQuery)
        XCTAssertEqual(observation.elements.first?.role, "AXTextField")
        XCTAssertTrue(observation.treeComplete)
    }

    func testEveryRefusalHasAnExplanationTheModelCanRead() {
        let all: [PreparedRefusal] = [
            .expired, .exhausted, .runMismatch, .windowUnknown, .windowMismatch, .replayedObservation, .staleEvidence,
            .incompleteEvidence, .geometryChanged, .modalPresent, .queryNotEchoed, .queryMismatch, .staleResult, .noMatch,
            .ambiguous(3), .notEnabled, .enabledUnknown, .noTransition, .sensitiveTarget, .sensitiveSubject, .unsupportedRole,
        ] + PreparedRevocation.allCases.map { .revoked($0) }
        for refusal in all { XCTAssertFalse(refusal.explanation.isEmpty, refusal.key) }
        XCTAssertTrue(PreparedRefusal.ambiguous(3).explanation.contains("3"))
    }

    func testSearchSelectToolExistsOnlyWhenOptedIn() {
        let workers = ScreenWorkerService(configuration: nil)
        let off = SearchSelectTools(workers: workers, lease: nil, observations: AgentObservationStore(), enabled: false)
        XCTAssertTrue(off.executors.isEmpty)

        let on = SearchSelectTools(workers: workers, lease: nil, observations: AgentObservationStore(), enabled: true)
        XCTAssertEqual(on.executors.map(\.spec.name), ["ui.searchSelect"])
        let spec = on.executors[0].spec
        XCTAssertEqual(spec.tier, .yellow)
        XCTAssertEqual(spec.surfaces, [.agent])
        XCTAssertFalse(spec.readOnly)
        XCTAssertEqual(spec.inputSchema["required"]?.arrayValue?.compactMap(\.stringValue), ["query"])
        XCTAssertNil(PerryToolHost.validate(.object(["query": .string(actQuery)]), against: spec.inputSchema))
        XCTAssertNotNil(PerryToolHost.validate(.object([:]), against: spec.inputSchema))
        XCTAssertNotNil(PerryToolHost.validate(.object(["query": .string(actQuery), "x": .number(1)]), against: spec.inputSchema))
    }

    func testTheToolRefusesToRunWhenTheEnvironmentFlagIsOff() async throws {
        try XCTSkipIf(PreparedAct.enabledInEnvironment, "PERRY_PREPARED_ACT is set")
        let tool = SearchSelectTools(
            workers: ScreenWorkerService(configuration: nil), lease: nil, observations: AgentObservationStore(), enabled: true
        ).executors[0]
        let result = try await tool.run(
            ToolCall(id: "c1", name: "ui.searchSelect", arguments: .object(["query": .string(actQuery)])),
            context: ToolContext(surface: .agent)
        )
        XCTAssertTrue(result.isError)
    }

    func testPreparedActIsOffByDefault() throws {
        try XCTSkipIf(ProcessInfo.processInfo.environment[PreparedAct.environmentKey] != nil, "flag set in this environment")
        XCTAssertFalse(PreparedAct.enabledInEnvironment)
    }
}
