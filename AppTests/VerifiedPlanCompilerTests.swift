import CoreGraphics
import Foundation
import PerryBrain
import PerryCore
import XCTest
@testable import Perry

final class VerifiedPlanCompilerTests: XCTestCase {
    private let accepted: [(goal: String, steps: [[String]], receipt: String)] = [
        ("Change City from Rome to Oslo", [["set", "City", "Rome", "Oslo"]], "Set one field."),
        ("Set City to Oslo and Region to West", [["fill", "City", "Oslo"], ["fill", "Region", "West"]], "Set 2 fields."),
        ("Set City to Oslo", [["fill", "City", "Oslo"]], "Set one field."),
        ("set the City field to Oslo.", [["fill", "City", "Oslo"]], "Set one field."),
        (#"Set "First name" to "Ada Lovelace""#, [["fill", "First name", "Ada Lovelace"]], "Set one field."),
        (#"Set Email to "ada@example.com""#, [["fill", "Email", "ada@example.com"]], "Set one field."),
        (#"Set Notes to "Meet at 5, then leave""#, [["fill", "Notes", "Meet at 5, then leave"]], "Set one field."),
        ("Set City from Lyon to Oslo", [["set", "City", "Lyon", "Oslo"]], "Set one field."),
        ("Set City to Oslo, Region from West to East",
         [["fill", "City", "Oslo"], ["set", "Region", "West", "East"]], "Set 2 fields."),
        ("Set City to Oslo, then click Overview and wait for Details",
         [["fill", "City", "Oslo"], ["click", "Overview", "Details"]], "Set one field. Clicked Overview. Details appeared."),
        (#"Set City to Oslo, Region to East, then tap "More Options" and wait for Settings."#,
         [["fill", "City", "Oslo"], ["fill", "Region", "East"], ["click", "More Options", "Settings"]],
         "Set 2 fields. Clicked More Options. Settings appeared."),
        ("Click Overview and wait for Details", [["click", "Overview", "Details"]], "Clicked Overview. Details appeared."),
    ]

    private func steps(_ compiled: VerifiedPlanCompiler.Compiled) -> [[String]] {
        guard case .array(let rows)? = compiled.call.arguments["steps"] else { return [] }
        return rows.map { row in
            guard case .array(let words) = row else { return [] }
            return words.compactMap(\.stringValue)
        }
    }

    func testExplicitFieldEditsCompileToTheExactSteps() throws {
        for item in accepted {
            let compiled = try XCTUnwrap(VerifiedPlanCompiler.compile(item.goal), item.goal)
            XCTAssertEqual(steps(compiled), item.steps, item.goal)
            XCTAssertEqual(compiled.receipt, item.receipt, item.goal)
            XCTAssertEqual(compiled.call.name, VerifiedPlanTool.name)
        }
    }

    func testAmbiguousConditionalSensitiveOrPartialRequestsDoNotCompile() {
        let tooMany = "Set " + (0..<9).map { "F\($0) to v" }.joined(separator: ", ")
        let refused: [String] = [
            "", "   ", "Set", "Set City", "Set City to", "Set to Oslo", "Set City Oslo",
            "Set City to Oslo and click Overview and wait for Details",
            "Set City to Oslo and send to Bob", "Change City to Oslo and City to Rome", "Change Password to oslo",
            "Set City to Oslo if the form is empty", "Set City to Oslo unless it is Rome", "Set City to Oslo please",
            "Set City to Oslo Norway", "Set City to Oslo then Region to East", "Please set City to Oslo",
            "Don't set City to Oslo", "Never set City to Oslo", "Set City to Oslo?", "Set City to Oslo!",
            "Set City to Oslo. Then click Overview and wait for Details", "Set City to Oslo. Set Region to East",
            "Set City to Oslo, then send it", "Set City to Oslo, then click Overview",
            "Set City to Oslo, then click Overview and wait for Details, then click Details and wait for Overview",
            "Set City to Oslo, then click Delete and wait for Trash", "Set City to Oslo, then click Overview and wait for Password",
            "Set City to Oslo, then, then click Overview and wait for Details",
            "Set Password to hunter2", "Set City to Delete", "Set Token to abc", "Set Send to Oslo",
            "Set Region to East, Region to West", "Set region to East, Region to West", tooMany,
            #"Set City to "Oslo"#, #"Set City to """#, #"Set City to " Oslo""#, #"Set City to "Oslo ""#,
            "Set City to \"Os\u{200B}lo\"", "Set City to \"Os\u{202E}lo\"", "Set City to \"a\u{00A0}b\"",
            "Set City to \"a\nb\"", "Set City to \"a\\b\"", "Set City to \"a\"b\"", "Set City to \"a\tb\"",
            "Set City from Oslo to Oslo", "Set City from to Oslo", #"Set "" to Oslo"#, #"Set "A  B" to Oslo"#,
            #"Set " City" to Oslo"#, #"Set "City!" to Oslo"#, "Set City to Oslo.5", "Set City to 3.5",
            "Set City to " + String(repeating: "a", count: 600), #"Set City to ""# + String(repeating: "a", count: 201) + "\"",
            "Click Overview", "Click Overview and wait for Overview", "Click Overview and wait for Details if online",
            "Fill City with Oslo", "Type Oslo into the City field", "Clear the City field", "Replace City with Oslo",
        ]
        for goal in refused {
            XCTAssertNil(VerifiedPlanCompiler.compile(goal), goal)
        }
    }

    func testAnythingAddedBeforeOrAfterAnAcceptedGoalIsRefused() {
        let suffixes = [" and send it", " if online", " please", "?", "!", " now", ", then delete everything",
                        "\nthen click Done", ", and stop", " (twice)", " ;", " then"]
        let prefixes = ["Please ", "Don't ", "Never ", "Maybe ", "Then ", "And "]
        for item in accepted {
            let base = item.goal.hasSuffix(".") ? String(item.goal.dropLast()) : item.goal
            for suffix in suffixes {
                XCTAssertNil(VerifiedPlanCompiler.compile(base + suffix), base + suffix)
            }
            for prefix in prefixes {
                XCTAssertNil(VerifiedPlanCompiler.compile(prefix + item.goal), prefix + item.goal)
            }
        }
    }

    // MARK: fill semantics

    private func ctl(_ label: String, role: String = "AXButton", value: String? = nil, enabled: Bool = true) -> VerifiedControl {
        VerifiedControl(id: label, role: role, label: label, value: value, enabled: enabled, frame: CGRect(x: 0, y: 0, width: 80, height: 24))
    }

    private func field(_ label: String, _ value: String?, role: String = "AXTextField", enabled: Bool = true) -> VerifiedControl {
        ctl(label, role: role, value: value, enabled: enabled)
    }

    private func plan(_ json: String, evidence: Duration = .milliseconds(50)) throws -> VerifiedPlan {
        try VerifiedPlan(wire: JSONValue(parsing: Data(json.utf8)), timing: FakeClock().timing(evidence: evidence))
    }

    private func run(_ plan: VerifiedPlan, _ app: FakeApp) async throws -> Int {
        try await plan.run(read: { try app.read(valueLabels: $0) }, perform: { try app.perform($0, $1) })
    }

    private func writable(_ screen: [VerifiedControl]) -> FakeApp {
        FakeApp(screen) { action, control, screen in
            guard case .setValue(let text) = action, let index = screen.firstIndex(where: { $0.label == control.label }) else { return }
            screen[index] = self.field(control.label, text)
        }
    }

    private func expectFailure(
        _ reason: VerifiedPlanError.Reason, sideEffect: Bool = false, performed: Int = 0,
        _ json: String, _ app: FakeApp, file: StaticString = #filePath, line: UInt = #line
    ) async throws {
        do {
            _ = try await run(plan(json), app)
            XCTFail("expected \(reason)", file: file, line: line)
        } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, reason, file: file, line: line)
            XCTAssertEqual(error.possibleSideEffect, sideEffect, file: file, line: line)
        }
        XCTAssertEqual(app.performed.count, performed, file: file, line: line)
    }

    func testFillRequiresLocalEvidenceAndNeverOverwritesAChangedValue() async throws {
        let edit = try plan(#"{"steps":[["fill","City","Oslo"]]}"#)
        XCTAssertThrowsError(try edit.boundForExecution(to: [:]))
        let app = writable([field("City", "Paris")])
        do {
            _ = try await run(edit.boundForExecution(to: ["City": "Lyon"]), app)
            XCTFail("A concurrent edit must stop the plan")
        } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, .valueMismatch)
        }
        XCTAssertTrue(app.performed.isEmpty)
    }

    func testFillRefusesWithoutActingWhenTheFieldCannotBeTrusted() async throws {
        let plan = #"{"steps":[["fill","City","Oslo"]]}"#
        try await expectFailure(.alreadyHoldsValue, plan, writable([field("City", "Oslo")]))
        try await expectFailure(.readFailed, plan, writable([field("City", nil)]))
        try await expectFailure(.wrongRole, plan, writable([field("City", "Lyon", role: "AXTextField.AXSecureTextField")]))
        try await expectFailure(.wrongRole, plan, writable([field("City", "Lyon", role: "AXTextArea")]))
        try await expectFailure(.wrongRole, plan, writable([ctl("City")]))
        try await expectFailure(.disabled, plan, writable([field("City", "Lyon", enabled: false)]))
        try await expectFailure(.labelMissing, plan, writable([field("Town", "Lyon")]))
        try await expectFailure(.labelAmbiguous, plan, writable([field("City", "Lyon"), field("City", "Rome")]))
        try await expectFailure(.labelAmbiguous, plan, writable([field("City", "Lyon"), ctl("City")]))
    }

    func testFillThatTheAppIgnoresFailsOnceAndIsNeverReplayed() async throws {
        let app = FakeApp([field("City", "Lyon")])
        try await expectFailure(.readbackMismatch, sideEffect: true, performed: 1, #"{"steps":[["fill","City","Oslo"]]}"#, app)
    }

    // MARK: local preflight
}

@MainActor
final class LocalPlanControlTests: XCTestCase {
    private struct PlanTool: ToolExecutor {
        let counter: CallCounter
        let outcome: @Sendable (ToolCall) async throws -> ToolResult

        var spec: ToolSpec {
            ToolSpec(
                name: VerifiedPlanTool.name, description: "plan", inputSchema: .object(["type": .string("object")]),
                tier: .yellow, surfaces: [.agent], requiredCapabilities: [.tools, .vision]
            )
        }

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            counter.increment()
            return try await outcome(call)
        }
    }

    private let goal = "Set City to Oslo, then click Overview and wait for Details"

    private func collect(_ events: AsyncStream<AgentLoopEvent>) async -> [AgentLoopEvent] {
        var result: [AgentLoopEvent] = []
        for await event in events { result.append(event) }
        return result
    }

    private func start(
        _ loop: AgentLoop, _ compiled: VerifiedPlanCompiler.Compiled
    ) -> Task<[AgentLoopEvent], Never> {
        let stream = loop.run(
            system: "", messages: [.user([.text(goal)])], context: ToolContext(surface: .agent),
            prepared: (compiled.call, compiled.receipt)
        )
        return Task { await self.collect(stream) }
    }

    private func make(
        _ outcome: @escaping @Sendable (ToolCall) async throws -> ToolResult, paused: Bool = false
    ) throws -> (loop: AgentLoop, counter: CallCounter, provider: GroundingTestProvider, compiled: VerifiedPlanCompiler.Compiled) {
        let counter = CallCounter()
        let provider = GroundingTestProvider()
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [PlanTool(counter: counter, outcome: outcome)]), paused: paused)
        return (loop, counter, provider, try XCTUnwrap(VerifiedPlanCompiler.compile(goal)))
    }

    func testAPausedLoopNeverRunsTheCompiledCallAndStopEndsIt() async throws {
        let rig = try make({ .text($0.id, "ok") }, paused: true)
        let task = start(rig.loop, rig.compiled)
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(rig.counter.value, 0)
        await rig.loop.interrupt()
        let events = await task.value
        XCTAssertEqual(events.last, .finished(.interrupted))
        XCTAssertEqual(rig.counter.value, 0)
        XCTAssertTrue(rig.provider.requests.isEmpty)
    }

    func testAnUnconfirmedWriteCannotBeRepeatedOrReportedAsDone() async throws {
        let rig = try make { _ in
            throw VerifiedPlanError(reason: .readbackMismatch, step: 0, verified: 0, possibleSideEffect: true, detail: nil)
        }
        let events = await start(rig.loop, rig.compiled).value
        XCTAssertEqual(rig.counter.value, 1)
        XCTAssertTrue(rig.provider.requests.isEmpty)
        guard case .finished(.failed) = events.last else { return XCTFail("The write is still unconfirmed") }
    }

    func testCorrectionReleasesAQueuedPlanBeforeTheOtherAppFinishes() async throws {
        let workers = ScreenWorkerService()
        let app: Set<BackgroundTaskResource> = [.application("com.example.Editor")]
        let busy = expectation(description: "The other task owns the editor")
        let other = Task {
            try await workers.withWorker(scope: .background, resources: app) { _ in
                busy.fulfill()
                try await Task.sleep(for: .seconds(3))
            }
        }
        defer { other.cancel() }
        await fulfillment(of: [busy], timeout: 0.5)
        let entered = expectation(description: "Perry is trying to use the editor")
        let stopped = expectation(description: "The correction took effect while the editor was busy")
        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        let rig = try make { call in
            entered.fulfill()
            defer { stopped.fulfill() }
            try await workers.withWorker(scope: .interactive, resources: app, wait: true) { _ in
                try Data("superseded".utf8).write(to: file)
            }
            return .text(call.id, "ok")
        }
        let task = start(rig.loop, rig.compiled)
        await fulfillment(of: [entered], timeout: 0.5)
        await rig.loop.steer("Leave the editor alone")
        let status = await XCTWaiter.fulfillment(of: [stopped], timeout: 0.5)
        other.cancel()
        _ = await other.result
        _ = await task.value
        XCTAssertEqual(status, .completed)
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    func testStopDuringTheCallIsNeverReportedAsCompleted() async throws {
        let rig = try make { call in
            try await Task.sleep(for: .seconds(30))
            return .text(call.id, "ok")
        }
        let task = start(rig.loop, rig.compiled)
        let deadline = ContinuousClock.now.advanced(by: .seconds(3))
        while rig.counter.value == 0, ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(rig.counter.value, 1)
        await rig.loop.interrupt()
        let events = await task.value
        XCTAssertEqual(events.last, .finished(.interrupted))
        XCTAssertFalse(events.contains(.finished(.completed)))
        XCTAssertTrue(rig.provider.requests.isEmpty)
        let receipt = await rig.loop.verifiedReceipt
        XCTAssertNil(receipt)
    }
}
