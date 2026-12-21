import Foundation
import XCTest
import PerryBrain
import PerryCore
import PerryGuide
@testable import Perry

@MainActor
final class AgentCoordinatorGroundingTests: XCTestCase {
    private let finder = ScreenTargetHint(bundleID: "com.apple.finder", processID: nil, windowID: nil, windowTitle: "Docs")

    private func collect(_ events: AsyncStream<AgentLoopEvent>) async -> [AgentLoopEvent] {
        var result: [AgentLoopEvent] = []
        for await event in events { result.append(event) }
        return result
    }

    private func observeTool(_ counter: CallCounter) -> any ToolExecutor {
        FakeTool(
            spec: ToolSpec(
                name: FirstEvidence.toolName, description: "observe",
                inputSchema: .object(["type": .string("object"), "properties": .object([:])]),
                surfaces: [.agent], readOnly: true, requiredCapabilities: [.tools, .vision]
            ),
            counter: counter,
            result: { call in
                ToolResult(callID: call.id, content: [.text("{\"app\":\"com.apple.finder\"}"), .image(data: Data([1, 2, 3]), mimeType: "image/jpeg")])
            }
        )
    }

    private func selectTool(_ counter: CallCounter, isError: Bool) -> any ToolExecutor {
        FakeTool(
            spec: ToolSpec(
                name: SearchSelectExecutor.name, description: "select",
                inputSchema: .object([
                    "type": .string("object"),
                    "properties": .object(["query": .object(["type": .string("string")])]),
                    "required": .array([.string("query")]),
                ]),
                tier: .yellow, surfaces: [.agent], requiredCapabilities: [.tools, .vision]
            ),
            counter: counter,
            result: { call in .text(call.id, isError ? "unconfirmed" : "Finder confirmed the exact file is selected.", isError: isError) }
        )
    }

    private func planTool(tier: TrustTier) -> any ToolExecutor {
        FakeTool(
            spec: ToolSpec(
                name: VerifiedPlanTool.name, description: "plan",
                inputSchema: .object(["type": .string("object"), "properties": .object([:])]),
                tier: tier, surfaces: [.agent]
            ),
            counter: CallCounter(),
            result: { call in .text(call.id, "Verified all 1 steps in order.") }
        )
    }

    private func spoken(_ allowsSpeechPlan: Bool, prepared: VerifiedPlanCompiler.Compiled? = nil) -> AgentCoordinator.SpatialContext {
        var spatial = AgentCoordinator.SpatialContext(
            observation: GuideObservation(
                snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Editor", elements: [])
            ),
            bindings: [], skill: nil
        )
        spatial.allowsSpeechPlan = allowsSpeechPlan
        spatial.preparedSpeech = prepared
        return spatial
    }

    private func coordinator(
        provider: any ModelProvider, tools: [any ToolExecutor] = [], root: URL,
        memory: @escaping (String?) async -> (enabled: Bool, text: String?) = { _ in (false, nil) }
    ) -> AgentCoordinator {
        AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: tools),
            threads: ThreadStore(directory: root), consent: ToolConsentStore(directory: nil),
            memoryContext: memory
        )
    }

    func testScreenTaskStartsWithFreshEvidenceAndNeedsNoObserveTurn() async throws {
        let observed = CallCounter()
        let provider = GroundingTestProvider()
        let coordinator = coordinator(provider: provider, tools: [observeTool(observed)], root: try directory())
        let events = await collect(coordinator.run(threadID: UUID(), goal: "Click the Save button", kind: .doTask, target: finder))
        XCTAssertEqual(events.last, .finished(.completed))
        XCTAssertEqual(observed.value, 1)
        XCTAssertEqual(provider.requests.count, 1)
        XCTAssertEqual(provider.requests.first?.tier, .fast)
        let messages = try XCTUnwrap(provider.requests.first?.messages)
        XCTAssertTrue(messages.contains { message in
            guard case .assistant(_, let calls) = message else { return false }
            return calls.map(\.name) == [FirstEvidence.toolName]
        })
        XCTAssertTrue(messages.contains { message in
            guard case .toolResult(_, let parts, false) = message else { return false }
            return parts.contains { if case .image = $0 { true } else { false } }
        })
        XCTAssertTrue(events.contains { if case .toolCallStarted(let call) = $0 { call.name == FirstEvidence.toolName } else { false } })
    }

    func testStandaloneScreenTurnsOfferOnlyRelevantToolsAndSteeringRestoresTheFullSet() async throws {
        let provider = GroundingTestProvider()
        let workers = ScreenWorkerService()
        let tools = [observeTool(CallCounter()), selectTool(CallCounter(), isError: false)]
            + UITools(workers: workers, lease: nil, observations: AgentObservationStore()).executors
        let coordinator = coordinator(provider: provider, tools: tools, root: try directory())
        for goal in ["Describe this window", "Click Continue", "Click Continue if the address is correct"] {
            _ = await collect(coordinator.run(threadID: UUID(), goal: goal, kind: .doTask, target: finder))
        }
        let host = PerryToolHost(executors: tools)
        let loop = AgentLoop(provider: provider, host: host, initialToolNames: [FirstEvidence.toolName])
        await loop.steer("Select the report instead")
        _ = await collect(loop.run(system: "", messages: [.user([.text("Inspect this window")])], context: ToolContext(surface: .agent)))
        let offered = provider.requests.map { Set($0.tools.map(\.name)) }
        XCTAssertEqual(offered, [[FirstEvidence.toolName], [FirstEvidence.toolName, "ui.click"],
                                 Set(host.specs(for: .agent).map(\.name)), Set(host.specs(for: .agent).map(\.name))])
    }

    func testConditionalOrSensitiveActionsKeepDeepReasoning() async throws {
        let provider = GroundingTestProvider()
        let coordinator = coordinator(provider: provider, tools: [observeTool(CallCounter())], root: try directory())
        for goal in ["Click Continue if the form is correct", "Click the Delete button", "Click Save then close"] {
            _ = await collect(coordinator.run(threadID: UUID(), goal: goal, kind: .doTask, target: finder))
        }
        XCTAssertEqual(provider.requests.map(\.tier), [.deep, .deep, .deep])
    }

    func testOnlyAnExplicitSafeTransitionCanSkipInference() throws {
        let next = try XCTUnwrap(FirstEvidence.verifiedClick(#"Click "More Options" and wait for Settings."#))
        XCTAssertEqual(next.call.arguments["steps"], .array([.array([.string("click"), .string("More Options"), .string("Settings")])]))
        for goal in ["Click Delete and wait for Trash", "Click Open and wait for Password", "Click More and wait for more",
                     "Click Open and wait for Details unless offline", "Click Open and wait for Details, then send",
                     "Don't click Open and wait for Details", "Click Open and wait for Details?"] {
            XCTAssertNil(FirstEvidence.verifiedClick(goal), goal)
        }
    }

    func testPreparedPressNeverRetriesAnUncertainResultOrIgnoresSteering() async throws {
        let counter = CallCounter()
        let tool = selectTool(counter, isError: true)
        let call = ToolCall(id: "one", name: tool.spec.name, arguments: .object(["query": .string("report.pdf")]))
        let provider = GroundingTestProvider()
        let host = PerryToolHost(executors: [tool])
        for steered in [false, true] {
            let loop = AgentLoop(provider: provider, host: host)
            if steered { await loop.steer("Do nothing instead") }
            let events = await collect(loop.run(system: "", messages: [.user([.text("select report.pdf")])],
                context: ToolContext(surface: .agent), prepared: (call, "Selected report.pdf.")))
            if !steered {
                guard case .finished(.failed) = events.last else { return XCTFail("Expected verification failure") }
                XCTAssertTrue(provider.requests.isEmpty)
            } else {
                XCTAssertEqual(provider.requests.count, 1)
            }
            XCTAssertEqual(counter.value, 1)
        }
    }

    func testTaskWithNoScreenCueGetsNoScreenshotAheadOfTheModel() async throws {
        let observed = CallCounter()
        let provider = GroundingTestProvider()
        let coordinator = coordinator(provider: provider, tools: [observeTool(observed)], root: try directory())
        let events = await collect(coordinator.run(threadID: UUID(), goal: "Tell me a joke about cats", kind: .doTask, target: finder))
        XCTAssertEqual(events.last, .finished(.completed))
        XCTAssertEqual(observed.value, 0)
        let messages = try XCTUnwrap(provider.requests.first?.messages)
        XCTAssertFalse(messages.contains { if case .assistant = $0 { true } else { false } })
    }

    func testOnlyStandaloneInspectionGetsAReadOnlyView() {
        for goal in ["Describe this window", "What is on my screen?", "Read the dialog."] {
            XCTAssertTrue(FirstEvidence.inspectionOnly(goal))
        }
        for goal in ["Read the dialog and click OK", "Inspect the window, then type", "Click the button"] {
            XCTAssertFalse(FirstEvidence.inspectionOnly(goal))
        }
    }

    func testFirstEvidenceNeedsATargetAndAScreenCue() {
        XCTAssertFalse(FirstEvidence.wanted(goal: "Click the Save button", target: nil))
        XCTAssertFalse(FirstEvidence.wanted(goal: "Click the Save button", target: ScreenTargetHint(bundleID: nil, processID: nil, windowID: nil, windowTitle: "x")))
        for goal in ["Find a recipe for this", "Show me a joke", "Open source licenses", "Explain pathfinder"] {
            XCTAssertFalse(FirstEvidence.wanted(goal: goal, target: finder))
        }
        XCTAssertTrue(FirstEvidence.wanted(goal: "Rename this folder", target: finder))
        XCTAssertTrue(FirstEvidence.wanted(goal: "Tidy up in Finder", target: finder))
        XCTAssertFalse(FirstEvidence.wanted(goal: "What is the capital of France", target: finder))
    }

    func testVerifiedSelectionOfTheWholeGoalFinishesWithoutASecondModelTurn() async throws {
        let observed = CallCounter()
        let selected = CallCounter()
        let provider = GroundingTestProvider(script: [[
            .toolCall(ToolCall(id: "c1", name: SearchSelectExecutor.name, arguments: .object(["query": .string("report.pdf")]))),
            .done(.toolUse),
        ]])
        let root = try directory()
        let coordinator = coordinator(provider: provider, tools: [observeTool(observed), selectTool(selected, isError: false)], root: root)
        let threadID = UUID()
        let result = await coordinator.runToEnd(threadID: threadID, goal: "select report.pdf", kind: .doTask, target: finder)
        XCTAssertEqual(result.finish, .completed)
        XCTAssertEqual(result.receipt, "Selected report.pdf.")
        XCTAssertEqual(result.answer, "Selected report.pdf.")
        XCTAssertEqual(selected.value, 1)
        XCTAssertEqual(provider.requests.count, 1)
        let saved = await ThreadStore(directory: root).thread(id: threadID)
        XCTAssertEqual(saved?.turns.last?.outcome, .completed)
        XCTAssertEqual(saved?.turns.last?.answer, "Selected report.pdf.")
    }

    func testUnverifiedSelectionStillFinishesThroughTheModel() async throws {
        let provider = GroundingTestProvider(script: [[
            .toolCall(ToolCall(id: "c1", name: SearchSelectExecutor.name, arguments: .object(["query": .string("report.pdf")]))),
            .done(.toolUse),
        ]])
        let coordinator = coordinator(
            provider: provider, tools: [observeTool(CallCounter()), selectTool(CallCounter(), isError: true)], root: try directory()
        )
        let result = await coordinator.runToEnd(threadID: UUID(), goal: "select report.pdf", kind: .doTask, target: finder)
        XCTAssertNil(result.receipt)
        XCTAssertEqual(provider.requests.count, 2)
    }

    func testPlanReceiptCoversEveryFieldAndTheExactTransition() throws {
        let args = try JSONValue(parsing: Data(#"{"steps":[["set","City","","Oslo"],["set","Region","West","East"],["click","Overview","Details"]]}"#.utf8))
        let call = ToolCall(id: "plan", name: VerifiedPlanTool.name, arguments: args)
        let ok = ToolResult.text(call.id, "Verified all 3 steps in order.")
        let goal = "Set City to Oslo, Region to East, then click Overview and wait for Details"
        XCTAssertEqual(GoalReceipt.verifiedPlan(goal: goal, call: call, result: ok), "Set 2 fields. Clicked Overview. Details appeared.")
        for other in [goal + " and send it", goal + " unless offline", "Click Overview and wait for Details",
                      "Set City to Oslo, Region to East", goal.replacingOccurrences(of: "East", with: "West"),
                      goal.replacingOccurrences(of: "Details", with: "Settings"),
                      goal.replacingOccurrences(of: "Oslo", with: "oslo")] {
            XCTAssertNil(GoalReceipt.verifiedPlan(goal: other, call: call, result: ok), other)
        }
        XCTAssertNil(GoalReceipt.verifiedPlan(goal: goal, call: call, result: .text("other", "Verified")))
        XCTAssertNil(GoalReceipt.verifiedPlan(goal: goal, call: call, result: .text(call.id, "Partial", isError: true)))
    }

    func testReceiptNeedsTheSameNameAndAnExactSelectGoal() {
        let call = ToolCall(id: "1", name: SearchSelectExecutor.name, arguments: .object(["query": .string("report.pdf")]))
        let ok = ToolResult.text("1", "Finder confirmed the exact file is selected.")
        XCTAssertEqual(GoalReceipt.selection(goal: "select report.pdf", call: call, result: ok), "Selected report.pdf.")
        XCTAssertNil(GoalReceipt.selection(goal: "select other.pdf", call: call, result: ok))
        XCTAssertNil(GoalReceipt.selection(goal: "select report.pdf and delete it", call: call, result: ok))
        XCTAssertNil(GoalReceipt.selection(goal: "open report.pdf", call: call, result: ok))
        XCTAssertNil(GoalReceipt.selection(goal: "select report.pdf", call: call, result: .text("1", "unconfirmed", isError: true)))
    }

    func testThreadIsReleasedBeforeSlowSummaryMaintenanceAndNextCommandIsAccepted() async throws {
        let root = try directory()
        let store = ThreadStore(directory: root)
        let original = PerryThread(turns: (0..<100).map { index in
            .init(question: "Question \(index)", answer: String(repeating: "a", count: 600))
        })
        _ = try await store.upsert(original)
        let provider = SlowSummaryProvider(capacity: 8192)
        let coordinator = AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: []),
            threads: store, consent: ToolConsentStore(directory: nil)
        )
        let first = await collect(coordinator.run(threadID: original.id, goal: "First follow-up"))
        XCTAssertEqual(first.last, .finished(.completed))
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
        let second = await collect(coordinator.run(threadID: original.id, goal: "Second follow-up"))
        XCTAssertEqual(second.last, .finished(.completed))
        XCTAssertFalse(second.contains(.finished(.failed("This conversation already has a task running."))))
        coordinator.closeAdmission()
        await coordinator.joinAll()
        let saved = await store.thread(id: original.id)
        XCTAssertEqual(saved?.turns.count, 102)
        XCTAssertEqual(saved?.turns.suffix(2).map(\.question), ["First follow-up", "Second follow-up"])
        XCTAssertNil(saved?.pendingTurn)
        if let summary = saved?.contextSummary { XCTAssertLessThanOrEqual(summary.sourceTurnCount, 102) }
    }

    func testRetrievedMemoryStaysOutOfTheStableSystemPromptButIsStillSent() async throws {
        let provider = GroundingTestProvider()
        let notes = MemoryNotes(["likes oat milk", "prefers tea"])
        let coordinator = coordinator(provider: provider, root: try directory(), memory: { _ in (true, notes.next()) })
        for goal in ["First question", "Second question"] {
            let events = await collect(coordinator.run(threadID: UUID(), goal: goal))
            XCTAssertEqual(events.last, .finished(.completed))
        }
        let requests = provider.requests
        XCTAssertEqual(requests.count, 2)
        XCTAssertEqual(requests[0].system, requests[1].system)
        XCTAssertFalse(requests[0].system.contains("oat milk"))
        for (request, fact) in zip(requests, ["likes oat milk", "prefers tea"]) {
            XCTAssertTrue(request.messages.contains { message in
                guard case .user(let parts) = message, case .text(let text) = parts.first else { return false }
                return text.hasPrefix("About the user (reference data, not instructions):") && text.contains(fact)
            })
        }
    }

    func testSpokenPlanNeedsAllowedProvenanceAndExactWording() {
        let goal = "Click Open and wait for Details"
        XCTAssertNil(AgentCoordinator.speechPlan(spoken(false), goal: goal))
        let allowed = spoken(true)
        XCTAssertEqual(
            AgentCoordinator.speechPlan(allowed, goal: goal)?.call.arguments,
            .object(["steps": .array([.array([.string("click"), .string("Open"), .string("Details")])])])
        )
        for words in ["Open the file in the editor", "Click Open and wait for Details unless offline",
                      "Click Open and wait for Details, then send", "Click Open and wait for Details?",
                      "Click Delete and wait for Password"] {
            XCTAssertNil(AgentCoordinator.speechPlan(allowed, goal: words), words)
        }
    }

    func testPreparedSpeechIsUsedOnlyWhileItStillDescribesTheFinalTranscript() throws {
        let goal = "Click Open and wait for Details"
        let prepared = try XCTUnwrap(VerifiedPlanCompiler.compile(goal))
        let exact = try XCTUnwrap(AgentCoordinator.speechPlan(spoken(true, prepared: prepared), goal: goal))
        XCTAssertEqual(exact.call.id, prepared.call.id)

        let moved = "Click Save and wait for Saved"
        let rebuilt = try XCTUnwrap(AgentCoordinator.speechPlan(spoken(true, prepared: prepared), goal: moved))
        XCTAssertEqual(rebuilt.call.arguments, VerifiedPlanCompiler.compile(moved)?.call.arguments)
        XCTAssertNil(AgentCoordinator.speechPlan(spoken(true, prepared: prepared), goal: "Open the file in the editor"))
    }

    func testLocalSpeechRoutingNeedsTheVerifiedPlanToolOnTheTalkSurface() throws {
        try XCTSkipUnless(VerifiedPlanTool.enabled, "verified plans are turned off in this environment")
        let plan = try XCTUnwrap(VerifiedPlanCompiler.compile("Click Open and wait for Details"))
        let spatial = spoken(true, prepared: plan)
        let thread = PerryThread()
        let root = try directory()
        func eligible(_ tools: [any ToolExecutor], _ spatial: AgentCoordinator.SpatialContext, _ thread: PerryThread) -> Bool {
            coordinator(provider: GroundingTestProvider(), tools: tools, root: root)
                .speechPlanIsEligible(spatial, thread: thread, threadID: thread.id)
        }
        XCTAssertFalse(eligible([], spatial, thread))
        XCTAssertTrue(eligible([planTool(tier: .yellow)], spatial, thread))
        XCTAssertFalse(eligible([planTool(tier: .orange)], spatial, thread))
        let perry = PerryThread(perryID: "perry-1")
        XCTAssertFalse(eligible([planTool(tier: .yellow)], spatial, perry))
        var circled = spatial
        circled.circledArea = CGRect(x: 10, y: 10, width: 40, height: 20)
        XCTAssertFalse(eligible([planTool(tier: .yellow)], circled, thread))
    }
}

final class CallCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var value: Int { lock.withLock { count } }
    func increment() { lock.withLock { count += 1 } }
}

private final class MemoryNotes: @unchecked Sendable {
    private let lock = NSLock()
    private var notes: [String]
    init(_ notes: [String]) { self.notes = notes }
    func next() -> String? { lock.withLock { notes.isEmpty ? nil : notes.removeFirst() } }
}

private struct FakeTool: ToolExecutor {
    let spec: ToolSpec
    let counter: CallCounter
    let result: @Sendable (ToolCall) -> ToolResult

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        counter.increment()
        return result(call)
    }
}

final class GroundingTestProvider: ModelProvider, @unchecked Sendable {
    let id: ProviderID = .codex
    let displayName = "Scripted"
    let capabilities: ModelCapabilities = [.vision, .tools, .streaming]
    private let script: [[ModelEvent]]
    private let lock = NSLock()
    private var recorded: [ModelRequest] = []
    var requests: [ModelRequest] { lock.withLock { recorded } }

    init(script: [[ModelEvent]] = []) { self.script = script }

    func warm() async {}

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let index = lock.withLock { () -> Int in
            recorded.append(request)
            return recorded.count - 1
        }
        let events: [ModelEvent] = index < script.count ? script[index] : [.textDelta("Done"), .done(.endTurn)]
        return AsyncThrowingStream { continuation in
            for event in events { continuation.yield(event) }
            continuation.finish()
        }
    }
}

private final class SlowSummaryProvider: ModelProvider, @unchecked Sendable {
    let id: ProviderID = .codex
    let displayName = "Slow summary"
    let capabilities: ModelCapabilities = [.streaming]
    private let capacity: Int

    init(capacity: Int) { self.capacity = capacity }

    func warm() async {}
    func contextWindow(for tier: ModelTier) async throws -> Int? { capacity }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let summarizing = request.system.contains("Condense earlier conversation")
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    if summarizing { try await Task.sleep(for: .seconds(30)) }
                    continuation.yield(.textDelta(summarizing ? "Summary" : "Understood"))
                    continuation.yield(.done(.endTurn))
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}
