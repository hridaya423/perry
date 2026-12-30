import PerryBrain
import PerryGuide
import XCTest
@testable import Perry

@MainActor
final class EarlyTurnTests: XCTestCase {
    private struct Press: ToolExecutor {
        let pressed: @Sendable () -> Void
        var spec: ToolSpec { ToolSpec(name: "ui.press", description: "", inputSchema: .object(["type": .string("object")]), tier: .green, surfaces: [.talk, .agent]) }
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            pressed()
            return .text(call.id, "Pressed.")
        }
    }

    private final class Presses: @unchecked Sendable {
        private let lock = NSLock()
        private var made = 0
        var count: Int { lock.withLock { made } }
        func add() { lock.withLock { made += 1 } }
    }

    private let observation = GuideObservation(
        snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: []), processID: 42, windowID: 7, screenshotData: Data([1, 2, 3])
    )

    private func coordinator(_ provider: any ModelProvider, _ presses: Presses) throws -> AgentCoordinator {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: folder) }
        return AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: [Press { presses.add() }]), threads: ThreadStore(directory: folder), consent: ToolConsentStore(directory: nil)
        )
    }

    private func run(_ coordinator: AgentCoordinator, _ goal: String, in thread: UUID, unreadableWindow: Int64? = nil) async -> String {
        let elements = GuideObservation(snapshot: observation.snapshot, processID: observation.processID,
                                        windowID: observation.windowID, observationID: observation.observationID)
        var spatial = AgentCoordinator.SpatialContext(observation: elements, bindings: [], skill: nil)
        spatial.picture = { [observation] _ in observation }
        if let unreadableWindow {
            var front = spatial.target
            front.windowID = unreadableWindow
            spatial.reading = Task { WindowLook.View(text: "", isReadable: false, unreadableWindow: front) }
        }
        var text = ""
        for await event in coordinator.run(threadID: thread, goal: goal, kind: .talk(spatial)) {
            if case .textDelta(let delta) = event { text += delta }
        }
        return text
    }

    private let script: [[ModelEvent]] = [
        [.toolCall(ToolCall(id: "1", name: "ui.press", arguments: .object([:]))), .done(.toolUse)], [.textDelta("All neat."), .done(.endTurn)],
    ]

    func testMoreWordsAnotherConversationOrAnotherWindowAsksAgain() async throws {
        let original = "would the layout look tidier"
        let earlier = GuideObservation(snapshot: observation.snapshot, processID: observation.processID, windowID: observation.windowID)
        for (goal, isSameThread, capture) in [(original + " in blue", true, observation), (original, false, observation), (original, true, earlier)] {
            let provider = GroundingTestProvider(script: [[.textDelta("Early."), .done(.endTurn)], [.textDelta("Asked again."), .done(.endTurn)]])
            let thread = UUID(), coordinator = try coordinator(provider, Presses())
            await coordinator.askAhead(original, observation: capture, skill: nil, threadID: thread)
            let said = await run(coordinator, goal, in: isSameThread ? thread : UUID())
            XCTAssertEqual(said, "Asked again.")
        }
    }

    /// Runs its tools itself, as Claude Code does.
    private final class Agent: ModelProvider, @unchecked Sendable {
        let id: ProviderID = .claudeCode, displayName = "Agent", capabilities: ModelCapabilities = [.vision, .tools, .streaming], executesTools = true
        let asked = Presses()
        func warm() async {}
        func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> { stream(request) { .text($0.id, "") } }
        func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
            asked.add()
            return AsyncThrowingStream { events in
                let task = Task {
                    do {
                        let result = try await executeTool(ToolCall(id: "1", name: "ui.press", arguments: .object([:])))
                        events.yield(.textDelta(result.isError ? "Failed." : "Pressed it."))
                        events.yield(.done(.endTurn))
                        events.finish()
                    } catch { events.finish(throwing: error) }
                }
                events.onTermination = { _ in task.cancel() }
            }
        }
    }

    func testABrainThatRunsItsOwnToolsPressesNothingUntilTheUserHasLetGo() async throws {
        let goal = "would the layout look tidier"
        let refreshed = GuideObservation(snapshot: observation.snapshot, processID: 42, windowID: 7, screenshotData: observation.screenshotData)
        let changed = GuideObservation(snapshot: observation.snapshot, processID: 42, windowID: 7, screenshotData: Data([1, 2, 4]), observationID: observation.observationID)
        for (said, capture, front, asks) in [
            (goal, observation, 8, 1), (goal, refreshed, 8, 1), (goal, observation, 7, 2),
            (goal, changed, 8, 2), (goal + " in blue", observation, 8, 2),
        ] {
            let brain = Agent(), presses = Presses(), thread = UUID(), coordinator = try coordinator(brain, presses)
            await coordinator.askAhead(goal, observation: capture, skill: nil, threadID: thread)
            try await Task.sleep(for: .milliseconds(100))
            XCTAssertEqual([brain.asked.count, presses.count], [1, 0])
            let answer = await run(coordinator, said, in: thread, unreadableWindow: Int64(front))
            XCTAssertEqual(answer, "Pressed it.")
            XCTAssertEqual([brain.asked.count, presses.count], [asks, 1], "\(said), unreadable window \(front)")
        }
    }

    func testAChangedPageCannotReleaseAPressForTheSameWords() async throws {
        let goal = ModelMessage.user([.text("select the second account")])
        let old = ModelRequest(messages: [.context([.text("Guest, Work")]), goal])
        let updated = ModelRequest(messages: [.context([.text("Work, Guest")]), goal])
        let held = HeldTools(), agent = Agent(), presses = Presses()
        let turn = EarlyTurn(opening: .init(system: "", context: [], images: [], now: ""), request: old,
                             events: agent.stream(old) { try await held.run($0) }, tools: held)
        let fresh = GroundingTestProvider(script: [[.textDelta("Which account?"), .done(.endTurn)]])
        let provider = EarlyTurnProvider(base: fresh, turn: turn)
        var answer = ""
        for try await event in provider.stream(updated, executeTool: { call in
            presses.add()
            return .text(call.id, "Pressed.")
        }) {
            if case .textDelta(let text) = event { answer += text }
        }
        XCTAssertEqual(presses.count, 0)
        XCTAssertEqual(answer, "Which account?")
    }

    func testPerryNeverReadsItsOwnWindowsOffTheMainThread() async {
        let read = await Task.detached {
            let app = AXUIElementCreateApplication(getpid())
            return AXQuery.string(app, kAXRoleAttribute) != nil || AXQuery.batch(app, [kAXRoleAttribute]) != nil
                || AXQuery.answer(app, at: .zero).error == .success || Keys.isAnswering(getpid())
        }.value
        XCTAssertFalse(read, "SwiftUI can lock up for good, and the request with it")
    }
}
