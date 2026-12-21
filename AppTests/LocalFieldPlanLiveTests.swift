import AppKit
import ApplicationServices
import XCTest
import PerryBrain
import PerryCore
@testable import Perry

private struct UnreadableField: Error { let label: String }

@MainActor
private final class PlanRig {
    let fixture: Fixture
    let target: ScreenWindowTarget
    let provider: GroundingTestProvider
    let coordinator: AgentCoordinator

    private init(fixture: Fixture, target: ScreenWindowTarget, threads: URL) {
        let provider = GroundingTestProvider()
        self.fixture = fixture
        self.target = target
        self.provider = provider
        let store = AgentObservationStore()
        let workers = ScreenWorkerService()
        let lease = ForegroundWorkerLease()
        let screen = ScreenTools(workers: workers, lease: lease, observations: store)
        let plan = VerifiedPlanTool(worker: ToolWorkerContext(workers: workers, lease: lease, observations: store))
        coordinator = AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: screen.executors + [plan]),
            threads: ThreadStore(directory: threads), consent: ToolConsentStore(directory: nil),
            observations: store, workers: workers, workerLease: lease
        )
    }

    static func launch(_ title: String, threads: URL) async throws -> PlanRig {
        guard let path = ProcessInfo.processInfo.environment["PERRY_PLAN_FIXTURE"] else {
            throw XCTSkip("Run scripts/lab/verified-plan-bench.sh --fields on the mini")
        }
        let fixture = try await Fixture.launch(URL(fileURLWithPath: path), title: title, activate: true)
        do {
            let pid = fixture.app.processIdentifier
            let app = AXUIElementCreateApplication(pid)
            let id = try XCTUnwrap(fixture.hint.windowID)
            let deadline = ContinuousClock.now.advanced(by: .seconds(3))
            while !fixture.app.isFinishedLaunching || !fixture.app.isActive || !AXQuery.bool(app, kAXFrontmostAttribute)
                    || !VerifiedAXSession.isFrontWindow(pid: pid, windowID: id) {
                guard ContinuousClock.now < deadline else { throw XCTSkip("Fixture never came to front") }
                try await Task.sleep(for: .milliseconds(5))
            }
            let window = try XCTUnwrap(AXQuery.element(app, kAXFocusedWindowAttribute))
            let bounds = try XCTUnwrap(AXQuery.frame(of: window))
            let target = ScreenWindowTarget(
                bundleID: "dev.perry.torture-fixture", processID: pid, windowID: id,
                connectionGeneration: 1, sessionID: "local-plan", title: title, x: bounds.minX, y: bounds.minY,
                width: bounds.width, height: bounds.height, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
            )
            return PlanRig(fixture: fixture, target: target, threads: threads)
        } catch {
            fixture.quit()
            throw error
        }
    }

    func run(_ goal: String) async -> (result: AgentCoordinator.RunResult, tools: [String]) {
        var tools: [String] = []
        let result = await coordinator.runToEnd(threadID: UUID(), goal: goal, kind: .doTask, target: fixture.hint) { event in
            if case .toolCallStarted(let call) = event { tools.append(call.name) }
        }
        return (result, tools)
    }

    func values(_ labels: [String]) async throws -> [String: String] {
        let controls = try await VerifiedAXSession(target: target).read(valueLabels: Set(labels), budget: .seconds(2))
        var found: [String: String] = [:]
        for control in controls where labels.contains(control.label) {
            guard found[control.label] == nil, let value = control.value else { throw UnreadableField(label: control.label) }
            found[control.label] = value
        }
        return found
    }
}

@MainActor
final class LocalFieldPlanLiveTests: XCTestCase {
    private let form = ["City", "Region", "Country", "Color", "Season"]

    private func rig(_ title: String = "Perry Plan Fixture") async throws -> PlanRig {
        let rig = try await PlanRig.launch(title, threads: try directory())
        addTeardownBlock { rig.fixture.quit() }
        return rig
    }

    func testSpokenCorrectionUsesOnlyTheFinalFieldValueAndRequiresConfirmation() async throws {
        let rig = try await rig()
        let capture = TalkObservationCapture(workers: ScreenWorkerService(), targetHint: { rig.fixture.hint }, appBundleID: { $0.bundleID })
        var spatial = AgentCoordinator.SpatialContext(observation: try await capture.capture(), bindings: [], skill: nil)
        spatial.preparedSpeech = VerifiedPlanCompiler.compile("Set city to Oslo")
        let goal = "Set city to Lyon."
        _ = await rig.coordinator.runToEnd(threadID: UUID(), goal: goal, kind: .talk(spatial))
        let before = try await rig.values(["City"])
        XCTAssertEqual(before["City"], "")
        XCTAssertEqual(rig.provider.requests.count, 1)
        spatial.allowsSpeechPlan = true
        let result = await rig.coordinator.runToEnd(threadID: UUID(), goal: goal, kind: .talk(spatial))
        let after = try await rig.values(["City"])
        XCTAssertEqual(result.receipt, "Set one field.")
        XCTAssertEqual(after["City"], "Lyon")
        XCTAssertEqual(rig.provider.requests.count, 1)
        XCTAssertTrue(rig.fixture.lines("form").isEmpty)
    }

    func testExplicitFieldEditsRunLocallyAndVerifyExactValues() async throws {
        let rig = try await rig()
        let first = await rig.run("Set City to Oslo")
        XCTAssertEqual(first.result.finish, .completed)
        XCTAssertEqual(first.result.receipt, "Set one field.")
        XCTAssertEqual(first.tools, [VerifiedPlanTool.name])
        let afterFirst = try await rig.values(form)
        XCTAssertEqual(afterFirst, ["City": "Oslo", "Region": "", "Country": "", "Color": "", "Season": ""])
        XCTAssertTrue(rig.fixture.lines("form").isEmpty, "a field-only edit must not press anything")

        let second = await rig.run(#"Set the Region field to "North Sea", Country to Norway, then click Overview and wait for Details"#)
        XCTAssertEqual(second.result.finish, .completed)
        XCTAssertEqual(second.result.receipt, "Set 2 fields. Clicked Overview. Details appeared.")
        XCTAssertEqual(rig.fixture.last("form"), "Oslo|North Sea|Norway||")
        XCTAssertEqual(rig.fixture.lines("form").count, 1)

        let third = await rig.run("Set City from Oslo to Rome")
        XCTAssertEqual(third.result.finish, .completed)
        let afterThird = try await rig.values(["City"])
        XCTAssertEqual(afterThird, ["City": "Rome"])
        XCTAssertEqual(rig.provider.requests.count, 0, "no local edit may reach a model")
    }

    func testRequestsThatAreNotExactAndCurrentTakeTheModelPathAndChangeNothing() async throws {
        let rig = try await rig()
        _ = await rig.run("Set City to Rome")
        var requests = rig.provider.requests.count
        XCTAssertEqual(requests, 0)
        for goal in ["Set City to Rome", "Set City from Oslo to Paris", "Set City to Paris if it is empty", "Set City to Paris Texas",
                     "Set Password to hunter2", "Set Missing to Paris", "Set City to Paris, then send it"] {
            let outcome = await rig.run(goal)
            XCTAssertEqual(outcome.tools, [], goal)
            requests += 1
            XCTAssertEqual(rig.provider.requests.count, requests, goal)
            let city = try await rig.values(["City"])
            XCTAssertEqual(city, ["City": "Rome"], goal)
        }
        XCTAssertTrue(rig.fixture.lines("form").isEmpty)
    }

    func testAFieldThatTurnsAmbiguousMidPlanStopsOnceWithoutReplay() async throws {
        let rig = try await rig("Perry Plan Ambiguity Fixture")
        let outcome = await rig.run("Set City to Lyon, Region to Rhone")
        await rig.fixture.settle()
        guard case .failed = outcome.result.finish else { return XCTFail("Expected failure, got \(outcome.result.finish)") }
        XCTAssertNil(outcome.result.receipt)
        XCTAssertEqual(outcome.tools, [VerifiedPlanTool.name], "a failed plan is neither retried nor handed to the model")
        XCTAssertEqual(rig.provider.requests.count, 0)
        XCTAssertEqual(rig.fixture.lines("field City").count, 1)
        XCTAssertEqual(rig.fixture.lines("duplicate-region").count, 1)
        XCTAssertTrue(rig.fixture.lines("field Region").isEmpty, "Region was written although its label became ambiguous")
    }

    func testPlainFieldIsEditedButSecureFieldIsLeftToTheModelPath() async throws {
        let plain = try await rig("Perry Input Field Fixture")
        let edited = await plain.run("Set Input to Ada")
        XCTAssertEqual(edited.result.finish, .completed)
        let value = try await plain.values(["Input"])
        XCTAssertEqual(value, ["Input": "Ada"])
        XCTAssertEqual(plain.provider.requests.count, 0)

        let secure = try await rig("Perry Input Secure Fixture")
        let refused = await secure.run("Set Input to Ada")
        XCTAssertEqual(refused.tools, [])
        XCTAssertEqual(secure.provider.requests.count, 1)
        XCTAssertTrue(secure.fixture.lines("password").isEmpty)
    }

    func testFiveFieldFormMatchesTheSignedInWorkloadWithoutInference() async throws {
        let rig = try await rig()
        for trial in 0..<10 {
            let even = trial.isMultiple(of: 2)
            let values = even ? ["Oslo", "East", "Norway", "Red", "Spring"] : ["Milan", "Lombardy", "Italy", "Green", "Summer"]
            let assignments = zip(form, values).map { "\($0) to \($1)" }.joined(separator: ", ")
            let transition = even ? "Overview and wait for Details" : "Details and wait for Overview"
            let start = DispatchTime.now().uptimeNanoseconds
            let outcome = await rig.run("Set \(assignments), then click \(transition)")
            let elapsed = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6
            guard outcome.result.finish == .completed, outcome.result.receipt != nil,
                  outcome.tools == [VerifiedPlanTool.name], rig.provider.requests.isEmpty else {
                return XCTFail("Unexpected plan result at trial \(trial): \(outcome.result.finish), calls \(rig.provider.requests.count)")
            }
            XCTAssertEqual(rig.fixture.lines("form").count, trial + 1)
            XCTAssertEqual(rig.fixture.last("form"), values.joined(separator: "|"))
            print("FIVEFIELD", trial, elapsed)
        }
    }

    func testFieldAndTransitionLatency() async throws {
        guard let trials = ProcessInfo.processInfo.environment["PERRY_FIELD_TRIALS"].flatMap(Int.init) else {
            throw XCTSkip("Set PERRY_FIELD_TRIALS, or run scripts/lab/verified-plan-bench.sh --fields")
        }
        guard (1...200).contains(trials) else { return XCTFail("Expected 1 to 200 trials") }
        let rig = try await rig()
        for trial in 0..<trials {
            let city = trial.isMultiple(of: 2) ? "Oslo" : "Rome"
            let start = DispatchTime.now().uptimeNanoseconds
            var prepared: UInt64?
            let outcome = await rig.coordinator.runToEnd(
                threadID: UUID(), goal: "Set City to \(city)", kind: .doTask, target: rig.fixture.hint
            ) { event in
                if case .toolCallFinished(let result) = event { XCTAssertFalse(result.isError, "\(result)") }
                if case .toolCallStarted = event { prepared = DispatchTime.now().uptimeNanoseconds }
            }
            let end = DispatchTime.now().uptimeNanoseconds
            XCTAssertEqual(outcome.finish, .completed)
            guard let prepared, outcome.receipt != nil, rig.provider.requests.isEmpty else {
                return XCTFail("Expected one verified local edit, got \(outcome.finish) and \(rig.provider.requests.count) model requests")
            }
            let value = try await rig.values(["City"])
            XCTAssertEqual(value, ["City": city])
            print("FIELDONLY", trial, Double(prepared - start) / 1e6, Double(end - start) / 1e6)
        }
        for trial in 0..<trials {
            let even = trial.isMultiple(of: 2)
            let goal = even
                ? "Set City to Madrid, Region to East, then click Overview and wait for Details"
                : "Set City to Berlin, Region to West, then click Details and wait for Overview"
            let before = rig.fixture.lines("form").count
            let start = DispatchTime.now().uptimeNanoseconds
            var prepared: UInt64?
            let outcome = await rig.coordinator.runToEnd(threadID: UUID(), goal: goal, kind: .doTask, target: rig.fixture.hint) { event in
                if case .toolCallFinished(let result) = event { XCTAssertFalse(result.isError, "\(result)") }
                if case .toolCallStarted = event { prepared = DispatchTime.now().uptimeNanoseconds }
            }
            let end = DispatchTime.now().uptimeNanoseconds
            XCTAssertEqual(outcome.finish, .completed)
            guard let prepared, outcome.receipt != nil, rig.provider.requests.isEmpty,
                  let accepted = rig.fixture.last("accepted").flatMap(UInt64.init), accepted >= start, accepted <= end
            else { return XCTFail("Expected one verified local edit and press, got \(outcome.finish)") }
            XCTAssertEqual(rig.fixture.lines("form").count, before + 1)
            XCTAssertEqual(rig.fixture.last("form")?.hasPrefix(even ? "Madrid|East|" : "Berlin|West|"), true)
            print("FIELDPRESS", trial, Double(prepared - start) / 1e6, Double(accepted - start) / 1e6, Double(end - start) / 1e6)
        }
    }
}
