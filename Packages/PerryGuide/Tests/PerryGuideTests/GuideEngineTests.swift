import XCTest
@testable import PerryGuide
import PerryCore

private actor StubObserver: GuideObserving {
    private let observations: [GuideObservation]
    private let failureAtRead: Int?
    private let failureAtProbe: Int?
    private let holdSignals: Bool
    private var index = 0
    private var elementReads = 0
    private var probeReads = 0
    private var scriptedSignals: [Bool]
    private var heldValues: [Bool] = []
    private var heldSignalWaiter: CheckedContinuation<Bool, Never>?
    private var waitingForSignal = false
    private var waitingObserver: CheckedContinuation<Void, Never>?

    init(observations: [GuideObservation], failureAtRead: Int? = nil, failureAtProbe: Int? = nil, signals: [Bool] = [], holdSignals: Bool = false) {
        self.observations = observations
        self.failureAtRead = failureAtRead
        self.failureAtProbe = failureAtProbe
        self.scriptedSignals = signals
        self.holdSignals = holdSignals
    }

    init(snapshots: [AXSnapshot], failureAtRead: Int? = nil, failureAtProbe: Int? = nil, signals: [Bool] = [], holdSignals: Bool = false) {
        self.init(
            observations: snapshots.map {
                GuideObservation(snapshot: $0, processID: 42, windowID: 7, connectionGeneration: 1)
            },
            failureAtRead: failureAtRead,
            failureAtProbe: failureAtProbe,
            signals: signals,
            holdSignals: holdSignals
        )
    }

    func observe() async throws -> GuideObservation {
        if index == failureAtRead {
            index += 1
            throw GuideReaderTestError.captureUnavailable
        }
        let observation = observations[min(index, observations.count - 1)]
        index += 1
        return observation
    }

    func observeElements() async throws -> GuideObservation {
        elementReads += 1
        return try await observe()
    }

    func probeTarget() async throws -> GuideObservation {
        if probeReads == failureAtProbe {
            probeReads += 1
            throw GuideReaderTestError.captureUnavailable
        }
        probeReads += 1
        return observations[min(index, observations.count - 1)]
    }

    func awaitUIChange(within: Duration) async -> Bool {
        if !scriptedSignals.isEmpty { return scriptedSignals.removeFirst() }
        if !heldValues.isEmpty { return heldValues.removeFirst() }
        guard holdSignals else { return false }
        waitingForSignal = true
        waitingObserver?.resume()
        waitingObserver = nil
        return await withCheckedContinuation { heldSignalWaiter = $0 }
    }

    func emit(_ signaled: Bool) {
        if let waiter = heldSignalWaiter {
            heldSignalWaiter = nil
            waitingForSignal = false
            waiter.resume(returning: signaled)
        } else {
            heldValues.append(signaled)
        }
    }

    func untilWaiting() async {
        if waitingForSignal { return }
        await withCheckedContinuation { waitingObserver = $0 }
    }

    func readCount() -> Int {
        index
    }
}

private enum GuideReaderTestError: Error {
    case captureUnavailable
}

private struct QueueGuidePlanner: GuidePlanner {
    let steps: [GuideStep?]
    private let position = PositionBox()

    final class PositionBox: @unchecked Sendable {
        var index = 0
    }

    func nextStep(goal: String, observation: GuideObservation, progress: GuideProgress, context: GuideContext) async throws -> GuideDecision {
        defer { position.index += 1 }
        guard position.index < steps.count, let step = steps[position.index] else {
            return .complete(evidence: .explanationOnly)
        }
        return .step(step)
    }

    func visiblePath(goal: String, observation: GuideObservation, context: GuideContext) async throws -> [GuideStep] {
        defer { position.index = steps.count }
        return steps.compactMap { $0 }
    }
}

final class GuideEngineTests: XCTestCase {
    private func button(_ id: String, label: String? = nil) -> AXElement {
        AXElement(
            stableID: id,
            role: .button,
            label: label,
            frame: AXElementFrame(x: 10, y: 20, width: 90, height: 30),
            isActionable: true
        )
    }

    private func snapshot(_ elements: [AXElement], bundleID: String = "com.apple.finder", title: String = "Desktop") -> AXSnapshot {
        AXSnapshot(appBundleID: bundleID, windowTitle: title, elements: elements)
    }

    private func observation(
        _ elements: [AXElement],
        bundleID: String = "com.apple.finder",
        title: String = "Desktop",
        processID: Int32? = 42,
        windowID: Int64? = 7,
        generation: UInt64? = 1
    ) -> GuideObservation {
        GuideObservation(
            snapshot: snapshot(elements, bundleID: bundleID, title: title),
            processID: processID,
            windowID: windowID,
            connectionGeneration: generation
        )
    }

    func testSecondStepIsPlannedFromTheChangedUI() async throws {
        let first = snapshot([button("open", label: "Open")])
        let changed = snapshot([button("insert", label: "Insert Row")])
        let observer = StubObserver(snapshots: [first, changed])

        let planner = ObservationPlanner { observation, _ in
            if observation.snapshot.element(withStableID: "open") != nil {
                return GuideStep(instruction: "open it", target: .axElement(stableID: "open"), postcondition: .elementAbsent(stableID: "open"))
            }
            if observation.snapshot.element(withStableID: "insert") != nil {
                return GuideStep(instruction: "insert a row", target: .axElement(stableID: "insert"))
            }
            return nil
        }
        let engine = GuideEngine(planner: planner, observer: observer)

        let firstStep = try await engine.start(goal: "add a row")
        XCTAssertEqual(firstStep?.instruction, "open it")

        let result = await engine.acceptClick(at: CGPointShim(x: 55, y: 35))
        guard case .advanced(let next, let index) = result else {
            return XCTFail("expected advance, got \(result)")
        }
        XCTAssertEqual(index, 1)
        XCTAssertEqual(next.instruction, "insert a row")
    }

    func testWrongClickDoesNotAdvance() async throws {
        let initial = snapshot([button("target", label: "Open")])
        let observer = StubObserver(snapshots: [initial])
        let planner = QueueGuidePlanner(steps: [
            GuideStep(instruction: "open it", target: .axElement(stableID: "target")),
        ])
        let engine = GuideEngine(planner: planner, observer: observer)
        _ = try await engine.start(goal: "open the file")

        let miss = await engine.acceptClick(at: CGPointShim(x: 400, y: 400))
        XCTAssertEqual(miss, .ignoredClick(stepIndex: 0))
        let reads = await observer.readCount()
        XCTAssertEqual(reads, 1, "a missed click must not consume an observation")
        let phase = await engine.phase
        XCTAssertEqual(phase, .presenting(stepIndex: 0))
    }

    func testAPlannedStepRingsItsOwnControlAfterTheReadsIndexesShift() async throws {
        func row(_ id: String, _ label: String, y: Double) -> AXElement {
            AXElement(stableID: id, role: .button, label: label,
                      frame: AXElementFrame(x: 10, y: y, width: 180, height: 24), isActionable: true)
        }
        let first = snapshot([row("s1:12", "Appearance", y: 200), row("s1:20", "Dark", y: 300)])
        let second = snapshot([row("s2:12", "Light", y: 300), row("s2:20", "Accent", y: 340), row("s2:25", "Dark", y: 320)])
        let engine = GuideEngine(
            planner: QueueGuidePlanner(steps: [
                GuideStep(instruction: "Click Appearance", target: .axElement(stableID: "s1:12")),
                GuideStep(instruction: "Click Dark", target: .axElement(stableID: "s1:20")),
            ]),
            observer: StubObserver(snapshots: [first, second])
        )
        _ = try await engine.start(goal: "dark mode")

        let result = await engine.acceptClick(at: CGPointShim(x: 100, y: 212))
        guard case .advanced(let next, _) = result else { return XCTFail("expected advance, got \(result)") }
        XCTAssertEqual(next.instruction, "Click Dark")
        let presentation = await engine.currentPresentation()
        XCTAssertEqual(presentation?.target?.stableID, "s2:25")
        XCTAssertEqual(presentation?.target?.label, "Dark")
    }

    func testAMenuItemClickAdvancesWhenItsProofCloseWithTheMenu() async throws {
        let item = AXElement(stableID: "s1:245", role: .menuItem, label: "Show Path Bar",
                             frame: AXElementFrame(x: 10, y: 20, width: 90, height: 30), isActionable: true)
        let engine = GuideEngine(
            planner: QueueGuidePlanner(steps: [
                GuideStep(instruction: "Click Show Path Bar", target: .axElement(stableID: "s1:245"),
                          postcondition: .elementLabelEquals(stableID: "s1:245", label: "Hide Path Bar")),
            ]),
            observer: StubObserver(snapshots: [snapshot([item]), snapshot([button("s2:3", label: "Back")])])
        )
        _ = try await engine.start(goal: "show the path bar")

        let result = await engine.acceptClick(at: CGPointShim(x: 55, y: 35))
        XCTAssertEqual(result, .explanationEnded)
        let progress = await engine.progress
        XCTAssertEqual(progress.userConfirmedInstructions, ["Click Show Path Bar"])
    }

    func testAClickOnAStepWithoutProofCountsAsTheUserDoingIt() async throws {
        let initial = snapshot([button("target", label: "Open")])
        let observer = StubObserver(snapshots: [initial])
        let planner = QueueGuidePlanner(steps: [
            GuideStep(instruction: "open it", target: .axElement(stableID: "target")),
        ])
        let engine = GuideEngine(planner: planner, observer: observer)
        _ = try await engine.start(goal: "open the file")

        let result = await engine.acceptClick(at: CGPointShim(x: 55, y: 35))
        XCTAssertEqual(result, .explanationEnded)
        let progress = await engine.progress
        XCTAssertEqual(progress.userConfirmedInstructions, ["open it"])
        XCTAssertTrue(progress.completedInstructions.isEmpty)
    }

    func testStaleVerificationCannotAdvancePastStop() async throws {
        let initial = snapshot([button("target", label: "Open")])
        let done = snapshot([button("target", label: "Open"), button("done", label: "Done")])
        let observer = StubObserver(snapshots: [initial, done], holdSignals: true)
        let step = GuideStep(
            instruction: "open it",
            target: .axElement(stableID: "target"),
            postcondition: .elementExists(stableID: "done")
        )
        let engine = GuideEngine(planner: QueueGuidePlanner(steps: [step]), observer: observer)
        _ = try await engine.start(goal: "open the file")

        async let pending = engine.acceptClick(at: CGPointShim(x: 55, y: 35))
        await observer.untilWaiting()
        await engine.stop()
        await observer.emit(true)

        let result = await pending
        let phase = await engine.phase
        XCTAssertEqual(result, .notPresenting)
        XCTAssertEqual(phase, .idle)
    }

    private func postconditionEngine(before: GuideObservation, after: GuideObservation, opensWindow: Bool = false) -> GuideEngine {
        let step = GuideStep(
            instruction: "open it",
            target: .axElement(stableID: "target"),
            postcondition: .elementExists(stableID: "done"),
            opensWindow: opensWindow
        )
        return GuideEngine(
            planner: QueueGuidePlanner(steps: [step]),
            observer: StubObserver(observations: [before, after])
        )
    }

    private func assertBlockedWithoutProgress(
        _ result: AdvanceResult,
        engine: GuideEngine,
        file: StaticString = #filePath,
        line: UInt = #line
    ) async {
        guard case .blocked = result else {
            return XCTFail("expected blocked, got \(result)", file: file, line: line)
        }
        let progress = await engine.progress
        XCTAssertTrue(progress.completedInstructions.isEmpty, file: file, line: line)
    }

    func testVerificationBlocksWhenProcessChanges() async throws {
        let engine = postconditionEngine(
            before: observation([button("target", label: "Open")]),
            after: observation(
                [button("target", label: "Open"), button("done", label: "Done")],
                processID: 43
            )
        )
        _ = try await engine.start(goal: "open the file")

        let result = await engine.acceptClick(at: CGPointShim(x: 55, y: 35))
        await assertBlockedWithoutProgress(result, engine: engine)
    }

    func testInventedElementIDIsRejectedAtStart() async throws {
        let observer = StubObserver(snapshots: [snapshot([button("real")])])
        let planner = QueueGuidePlanner(steps: [
            GuideStep(instruction: "ghost", target: .axElement(stableID: "invented")),
        ])
        let engine = GuideEngine(planner: planner, observer: observer)

        do {
            _ = try await engine.start(goal: "g")
            XCTFail("expected invalidTarget")
        } catch GuidePlannerError.invalidTarget(let detail) {
            XCTAssertTrue(detail.contains("invented"))
        }
    }

    func testProtectedWindowRefusesToGuide() async throws {
        let protected = snapshot([button("unlock")], bundleID: "com.agilebits.onepassword-osx", title: "Vault")
        let observer = StubObserver(snapshots: [protected])
        let planner = QueueGuidePlanner(steps: [
            GuideStep(instruction: "never", target: .axElement(stableID: "unlock")),
        ])
        let engine = GuideEngine(planner: planner, observer: observer)

        do {
            _ = try await engine.start(goal: "unlock it")
            XCTFail("expected protectedWindow")
        } catch GuidePlannerError.protectedWindow {}
    }

    func testMaximumStepsBoundsTheWholeSession() async throws {
        let first = snapshot([button("a", label: "A")])
        let changed = snapshot([button("b", label: "B")])
        let observer = StubObserver(snapshots: [first, changed])
        let planner = ObservationPlanner { observation, _ in
            if observation.snapshot.element(withStableID: "a") != nil {
                return GuideStep(instruction: "one", target: .axElement(stableID: "a"), postcondition: .elementAbsent(stableID: "a"))
            }
            return GuideStep(instruction: "again", target: .axElement(stableID: "b"))
        }
        let engine = GuideEngine(planner: planner, observer: observer)
        _ = try await engine.start(goal: "g", maximumSteps: 1)

        let result = await engine.acceptClick(at: CGPointShim(x: 55, y: 35))
        guard case .blocked(let reason) = result else {
            return XCTFail("expected blocked, got \(result)")
        }
        XCTAssertTrue(reason.contains("step limit"))
    }

    func testNeedsInputDuringStartPausesAndResumeFeedsAnswer() async throws {
        let planner = DecisionQueuePlanner(decisions: [
            .needsInput(prompt: "Which account?", choices: ["Work", "Personal"]),
            .step(GuideStep(instruction: "click Save", target: .axElement(stableID: "target"))),
        ])
        let engine = GuideEngine(
            planner: planner,
            observer: StubObserver(snapshots: [snapshot([button("target", label: "Save")])])
        )

        do {
            _ = try await engine.start(goal: "save the file")
            XCTFail("expected needsInput")
        } catch GuidePlannerError.needsInput(let prompt, let choices) {
            XCTAssertEqual(prompt, "Which account?")
            XCTAssertEqual(choices, ["Work", "Personal"])
        }

        let result = await engine.resume(withAnswer: "Work")
        guard case .advanced(let step, _) = result else {
            return XCTFail("expected advance, got \(result)")
        }
        XCTAssertEqual(step.instruction, "click Save")
        XCTAssertNil(planner.recorded.contexts[0].inputAnswer)
        XCTAssertEqual(planner.recorded.contexts[1].inputAnswer, "Work")
    }
}

private struct ObservationPlanner: GuidePlanner {
    let decide: @Sendable (GuideObservation, GuideProgress) -> GuideStep?

    init(decide: @escaping @Sendable (GuideObservation, GuideProgress) -> GuideStep?) {
        self.decide = decide
    }

    func nextStep(goal: String, observation: GuideObservation, progress: GuideProgress, context: GuideContext) async throws -> GuideDecision {
        if let step = decide(observation, progress) { return .step(step) }
        return .complete(evidence: .explanationOnly)
    }

    func visiblePath(goal: String, observation: GuideObservation, context: GuideContext) async throws -> [GuideStep] {
        []
    }
}

private struct DecisionQueuePlanner: GuidePlanner {
    let decisions: [GuideDecision]
    private let position = PositionBox()
    let recorded = ContextBox()

    final class PositionBox: @unchecked Sendable {
        var index = 0
    }

    final class ContextBox: @unchecked Sendable {
        var contexts: [GuideContext] = []
    }

    func nextStep(goal: String, observation: GuideObservation, progress: GuideProgress, context: GuideContext) async throws -> GuideDecision {
        defer { position.index += 1 }
        recorded.contexts.append(context)
        guard position.index < decisions.count else { return .complete(evidence: .explanationOnly) }
        return decisions[position.index]
    }

    func visiblePath(goal: String, observation: GuideObservation, context: GuideContext) async throws -> [GuideStep] {
        []
    }
}
