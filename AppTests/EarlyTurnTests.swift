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

    private struct Failing: Error {}

    private let observation = GuideObservation(
        snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: []), processID: 42, windowID: 7, screenshotData: Data([1, 2, 3])
    )

    private func coordinator(_ provider: GroundingTestProvider, _ presses: Presses) throws -> AgentCoordinator {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: folder) }
        return AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: [Press { presses.add() }]), threads: ThreadStore(directory: folder), consent: ToolConsentStore(directory: nil)
        )
    }

    private func run(_ coordinator: AgentCoordinator, _ goal: String, in thread: UUID) async -> String {
        var text = ""
        for await event in coordinator.run(threadID: thread, goal: goal, kind: .talk(.init(observation: observation, bindings: [], skill: nil))) {
            if case .textDelta(let delta) = event { text += delta }
        }
        return text
    }

    private let script: [[ModelEvent]] = [
        [.toolCall(ToolCall(id: "1", name: "ui.press", arguments: .object([:]))), .done(.toolUse)], [.textDelta("All neat."), .done(.endTurn)],
    ]

    func testTheFirstMoveIsReadyButWaitsForTheUserToFinish() async throws {
        let provider = GroundingTestProvider(script: script), presses = Presses(), thread = UUID(), coordinator = try coordinator(provider, presses)
        await coordinator.askAhead("would the layout look tidier", observation: observation, skill: nil, threadID: thread)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(provider.requests.count, 1)
        XCTAssertEqual(presses.count, 0, "Nothing runs while the user is talking")
        let said = await run(coordinator, "Would the layout look tidier?", in: thread)
        XCTAssertEqual(said, "All neat.")
        XCTAssertEqual(presses.count, 1)
        XCTAssertEqual(provider.requests.count, 2, "The first request was not sent again")
        guard case .toolResult? = provider.requests[1].messages.last else { return XCTFail("The second request carries what was done") }
        XCTAssertEqual(provider.requests[0].tools.map(\.name), provider.requests[1].tools.map(\.name))
        XCTAssertEqual(provider.requests[0].system, provider.requests[1].system)
        XCTAssertEqual(provider.requests[0].messages.count, provider.requests[1].messages.count - 2)
    }

    func testMoreWordsAnotherConversationOrAnotherWindowAsksAgain() async throws {
        for (goal, isSameThread) in [("would the layout look tidier in blue", true), ("would the layout look tidier", false)] {
            let provider = GroundingTestProvider(script: [[.textDelta("Early."), .done(.endTurn)], [.textDelta("Asked again."), .done(.endTurn)]])
            let thread = UUID(), coordinator = try coordinator(provider, Presses())
            await coordinator.askAhead("would the layout look tidier", observation: observation, skill: nil, threadID: thread)
            let said = await run(coordinator, goal, in: isSameThread ? thread : UUID())
            XCTAssertEqual(said, "Asked again.")
        }
    }

    func testAnEarlyAnswerIsUsedOnce() async throws {
        let provider = GroundingTestProvider(script: [[.textDelta("Early."), .done(.endTurn)], [.textDelta("Later."), .done(.endTurn)]])
        let thread = UUID(), coordinator = try coordinator(provider, Presses())
        await coordinator.askAhead("would the layout look tidier", observation: observation, skill: nil, threadID: thread)
        let first = await run(coordinator, "would the layout look tidier", in: thread), second = await run(coordinator, "would the layout look tidier", in: thread)
        XCTAssertEqual([first, second], ["Early.", "Later."])
    }

    func testAnEarlyRequestThatFailedIsAskedAgain() async throws {
        let base = GroundingTestProvider(script: [[.textDelta("Fine."), .done(.endTurn)]])
        let turn = EarlyTurn(opening: .init(system: "", context: [], images: []), events: AsyncThrowingStream { $0.finish(throwing: Failing()) })
        var text = ""
        for try await event in EarlyTurnProvider(base: base, turn: turn).stream(ModelRequest(messages: [.user([.text("hello")])], tier: .fast)) {
            if case .textDelta(let delta) = event { text += delta }
        }
        XCTAssertEqual(text, "Fine.")
    }

    func testAPressPerryFindsItselfAsksNobody() {
        XCTAssertTrue(AgentCoordinator.canAskAhead("what time is it in tokyo"))
        XCTAssertFalse(AgentCoordinator.canAskAhead("click save"))
        XCTAssertTrue(AgentCoordinator.canAskAhead("how much free space have I got left"))
    }

    func testAPauseIsNoticedOnceAndOverTheNoiseOfARoom() {
        for noise in [0.0, 0.002, 0.004] {
            var pause = SpeechPause(), time = 0.0, begun: [Double] = []
            func hear(_ rms: Double, for seconds: Double) {
                for _ in 0..<Int(seconds / 0.008) {
                    time += 0.008
                    if pause.record(time: time, rms: rms) { begun.append(time) }
                }
            }
            hear(noise, for: 0.5)
            XCTAssertEqual(begun, [], "Silence before the first word is no pause")
            hear(0.08, for: 0.6)
            hear(noise, for: 0.06)
            hear(0.05, for: 0.3)
            XCTAssertEqual(begun, [], "Nor is the gap inside a word")
            hear(noise, for: 0.5)
            XCTAssertEqual(begun.count, 1)
            XCTAssertTrue(pause.isOn)
            XCTAssertEqual(begun[0], 1.46 + SpeechPause.length, accuracy: 0.03)
            hear(0.08, for: 0.3)
            XCTAssertFalse(pause.isOn)
            hear(noise, for: 0.2)
            XCTAssertEqual(begun.count, 2)
        }
    }
}
