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
                name: "files.select", description: "select",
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

    func testAQuestionBeingTypedIsPreparedWithWhatItIsThenAskedWith() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let provider = PreparingProvider()
        let threads = ThreadStore(directory: root.appendingPathComponent("threads"))
        let perrys = PerryStore(directory: root.appendingPathComponent("perrys"))
        let coordinator = AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: [observeTool(CallCounter())]),
            threads: threads, consent: ToolConsentStore(directory: nil), perrys: perrys,
            memoryContext: { _ in (true, "Likes tea") }
        )
        let perry = try await perrys.create(job: "Watch my inbox")
        let own = UUID()
        try await threads.upsert(PerryThread(id: own, title: perry.name, perryID: perry.id.uuidString))
        for (typedIn, sentTo) in [(nil, UUID()), (own, own)] {
            await coordinator.prepareTypedQuestion(threadID: typedIn)
            _ = await collect(coordinator.run(threadID: sentTo, goal: "What should I drink?"))
            let prepared = try XCTUnwrap(provider.prepared.last), asked = try XCTUnwrap(provider.asked.last)
            XCTAssertEqual(prepared.system, asked.system)
            XCTAssertEqual(prepared.tools, asked.tools)
            XCTAssertEqual(prepared.tier, asked.tier)
        }
    }

    func testWhatTheLocalModelMaySaveCarriesNothingAboutTheUser() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let provider = PreparingProvider(capabilities: [.vision, .tools, .streaming, .local])
        for text in [nil, "Likes tea"] {
            await coordinator(provider: provider, tools: [observeTool(CallCounter())], root: root, memory: { _ in (text != nil, text) })
                .prepareSpokenTask(using: provider)
        }
        XCTAssertEqual(provider.prepared.count, 2)
        XCTAssertEqual(provider.prepared.first, provider.prepared.last)
    }

    func testAnUnprovenPressGoesToTheModelAndIsNeverSentAgain() async throws {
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
            XCTAssertEqual(events.last, .finished(.completed))
            XCTAssertEqual(provider.requests.count, steered ? 2 : 1)
            XCTAssertEqual(counter.value, 1)
        }
    }

    func testWhatAPasswordManagerShowsNeverReachesTheModel() {
        func shown(_ bundleID: String, _ title: String, _ goal: String) -> [String] {
            let secret = AXElement(stableID: "1", role: .staticText, label: "hunter2", frame: AXElementFrame(x: 0, y: 0, width: 9, height: 9), isActionable: false)
            let observation = GuideObservation(snapshot: AXSnapshot(appBundleID: bundleID, windowTitle: title, elements: [secret]), processID: 9, windowID: 9)
            let spatial = AgentCoordinator.SpatialContext(observation: observation, bindings: [], skill: nil)
            return AgentCoordinator.shown(spatial, for: goal, runID: UUID())?.observation.snapshot.elements.compactMap(\.label) ?? []
        }
        XCTAssertEqual(shown("com.agilebits.onepassword-osx", "Vault", "What is this?"), [])
        XCTAssertEqual(shown("com.example.a", "My Bank", "Open my notes"), [], "Nobody asked about the bank")
        XCTAssertEqual(shown("com.example.b", "My Bank", "What is on this page?"), ["hunter2"], "The user pointed at it")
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

    func testOfflineSpokenActionCommitsExactlyOnceAndSavesTheReceipt() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let threads = ThreadStore(directory: root)
        let id = UUID(), counter = CallCounter()
        let command = try XCTUnwrap(VerifiedPlanCompiler.compile("Click Overview and wait for Details"))
        let window = ScreenWindowTarget(bundleID: "com.example.Editor", processID: 123, windowID: 12,
                                        title: "Editor", x: 0, y: 0, width: 400, height: 300)
        var spatial = AgentCoordinator.SpatialContext(observation: GuideObservation(
            snapshot: AXSnapshot(appBundleID: window.bundleID, windowTitle: window.title, elements: []),
            processID: window.processID, windowID: window.windowID
        ), bindings: [], skill: nil, allowsSpeechPlan: true)
        spatial.preparedPlan = .init(command: command, preparation: Task {
            .init(window: window, session: VerifiedAXSession(target: window), callID: command.call.id, values: [:])
        })
        let tool = FakeTool(spec: .init(name: VerifiedPlanTool.name, description: "plan",
            inputSchema: .object(["type": .string("object")]), tier: .yellow, surfaces: [.agent],
            requiredCapabilities: [.tools, .vision]), counter: counter, result: { .text($0.id, "verified") })
        let launch = FakeTool(spec: AppTools(observations: AgentObservationStore()).executors[0].spec,
                              counter: counter, result: { .text($0.id, "launched") })
        let coordinator = AgentCoordinator(
            provider: { _ in throw URLError(.notConnectedToInternet) }, host: PerryToolHost(executors: [tool, launch]),
            threads: threads, consent: ToolConsentStore(directory: nil)
        )
        let events = await collect(coordinator.run(threadID: id, goal: command.goal, kind: .talk(spatial)))
        let saved = await threads.thread(id: id)
        XCTAssertEqual(events.last, .finished(.completed))
        XCTAssertEqual(counter.value, 1)
        XCTAssertEqual(saved?.turns.last?.answer, command.receipt)

        spatial.preparedPlan = nil
        spatial.early = [.init(step: "open calendar", receipt: "Opened Calendar.")]
        let done = await collect(coordinator.run(threadID: id, goal: "Open Calendar", kind: .talk(spatial)))
        XCTAssertEqual(done.last, .finished(.completed))
        let reopened = await ThreadStore(directory: root).thread(id: id)
        XCTAssertEqual(reopened?.turns.last?.answer, spatial.early[0].receipt)
        let extra = await collect(coordinator.run(threadID: id, goal: "Open Calendar and explain the next event", kind: .talk(spatial)))
        XCTAssertNotEqual(extra.last, .finished(.completed))
        for words in ["Open Clock unless it’s late", "Open Clock, no, Calendar", "Open Clock and start a timer"] {
            _ = await collect(coordinator.run(threadID: UUID(), goal: words, kind: .doTask))
        }
        _ = await collect(coordinator.run(threadID: UUID(), goal: "Open Clock", kind: .chat))
        XCTAssertEqual(counter.value, 1)
        let launchID = UUID()
        let launched = await collect(coordinator.run(threadID: launchID, goal: "Open Clock", kind: .doTask))
        let stored = await threads.thread(id: launchID)
        XCTAssertEqual(launched.last, .finished(.completed))
        XCTAssertEqual(counter.value, 2)
        XCTAssertEqual(stored?.turns.last?.answer, "Opened Clock.")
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
                      "Don't click Open and wait for Details", "Click Open and wait for Details, then send", "Click Open and wait for Details?",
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
}

final class CallCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var value: Int { lock.withLock { count } }
    func increment() { lock.withLock { count += 1 } }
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

private final class PreparingProvider: ModelProvider, @unchecked Sendable {
    let id: ProviderID = .claudeCode
    let displayName = "Claude Code"
    let capabilities: ModelCapabilities
    init(capabilities: ModelCapabilities = [.vision, .tools, .streaming]) { self.capabilities = capabilities }
    private let lock = NSLock()
    private var requests: (prepared: [ModelRequest], asked: [ModelRequest]) = ([], [])
    var prepared: [ModelRequest] { lock.withLock { requests.prepared } }
    var asked: [ModelRequest] { lock.withLock { requests.asked } }

    func warm() async {}
    func prepare(for request: ModelRequest) async { lock.withLock { requests.prepared.append(request) } }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        lock.withLock { requests.asked.append(request) }
        return AsyncThrowingStream { continuation in
            continuation.yield(.textDelta("Tea."))
            continuation.yield(.done(.endTurn))
            continuation.finish()
        }
    }
}
