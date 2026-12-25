import XCTest
import PerryCore
@testable import PerryBrain

private final class DraftedExecutor: DraftedToolExecutor, @unchecked Sendable {
    static let draftedList = "steps"
    let spec = ToolSpec(name: "ui.do", description: "ui.do", inputSchema: toolSchema(["steps": .object(["type": .string("array")])], required: ["steps"]), tier: .yellow, surfaces: [.agent])
    private let lock = NSLock()
    private var log: [String] = []
    var did: [String] { lock.withLock { log } }
    var pause: @Sendable (String) async -> Void = { _ in }
    var isStuck = false

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard let draft = context.draft else {
            for step in call.arguments["steps"]?.arrayValue?.compactMap(\.stringValue) ?? [] { lock.withLock { log.append(step) } }
            return .text(call.id, "whole: \(did.joined(separator: ","))")
        }
        var isCut = false
        for await state in draft.states {
            for step in state.items.dropFirst(did.count) {
                try await context.checkContinuation()
                lock.withLock { log.append(step) }
                await pause(step)
                if isStuck { return .text(call.id, "stuck", isError: true) }
            }
            isCut = state.isCut
        }
        return .text(call.id, "\(isCut ? "cut" : "drafted"): \(did.joined(separator: ","))")
    }
}

private final class ScriptedStream: ModelProvider, @unchecked Sendable {
    let id: ProviderID = "scripted"
    let displayName = "Scripted"
    let capabilities: ModelCapabilities = [.tools, .streaming]
    private let lock = NSLock()
    private var log: [ModelRequest] = []
    var requests: [ModelRequest] { lock.withLock { log } }
    let first: @Sendable (AsyncThrowingStream<ModelEvent, Error>.Continuation) async -> Void

    init(first: @escaping @Sendable (AsyncThrowingStream<ModelEvent, Error>.Continuation) async -> Void) { self.first = first }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let turn = lock.withLock { log.append(request); return log.count }
        return AsyncThrowingStream { continuation in
            let task = Task {
                if turn == 1 { await first(continuation) } else {
                    continuation.yield(.textDelta("Done"))
                    continuation.yield(.done(.endTurn))
                }
                continuation.finish()
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    func warm() async {}
}

final class ToolDraftTests: XCTestCase {
    private func items(_ json: String, by size: Int) -> ToolDraft.State {
        let draft = ToolDraft(list: "steps")
        var rest = Substring(json)
        while !rest.isEmpty {
            draft.append(String(rest.prefix(size)))
            rest = rest.dropFirst(size)
        }
        return draft.state
    }

    private func part(_ json: String) -> ModelEvent { .toolCallPart(id: "a", name: "ui.do", json: json) }

    private func whole(_ steps: [String]) -> ModelEvent {
        .toolCall(ToolCall(id: "a", name: "ui.do", arguments: .object(["steps": .array(steps.map(JSONValue.string))])))
    }

    private func eventually(_ condition: @Sendable () -> Bool) async -> Bool {
        for _ in 0..<400 {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(5))
        }
        return condition()
    }

    private func run(_ loop: AgentLoop) async -> [AgentLoopEvent] {
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: [.user([.text("go")])], context: ToolContext(surface: .agent)) { events.append(event) }
        return events
    }

    private func results(_ events: [AgentLoopEvent]) -> [String] {
        events.compactMap { if case .toolCallFinished(let result) = $0, case .text(let text)? = result.content.first { text } else { nil } }
    }

    func testACallThatIsCutOffStaysOnRecordAndIsNotRepeated() async {
        let tool = DraftedExecutor()
        let provider = ScriptedStream { stream in
            stream.yield(self.part(#"{"steps":["one","tw"#))
            _ = await self.eventually { tool.did == ["one"] }
            stream.finish(throwing: ModelProviderError(kind: .network, provider: "scripted", message: "lost"))
        }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [tool])))
        XCTAssertEqual(results(events), ["cut: one"])
        XCTAssertEqual(tool.did, ["one"])
        guard case .finished(.completed)? = events.last else { return XCTFail("\(events)") }
    }

    func testACorrectionStopsTheStepsAndTheModelSeesWhatWasDone() async {
        let tool = DraftedExecutor(), box = LoopBox()
        let provider = ScriptedStream { stream in
            stream.yield(self.part(#"{"steps":["one","#))
            _ = await self.eventually { tool.did == ["one"] }
            await box.loop?.steer("no, two")
            stream.yield(self.part(#""wrong"]}"#))
            stream.yield(self.whole(["one", "wrong"]))
            stream.yield(.done(.toolUse))
        }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [tool]))
        box.loop = loop
        let events = await run(loop)
        XCTAssertEqual(tool.did, ["one"])
        XCTAssertEqual(events.last, .finished(.completed))
        let told = provider.requests.last?.messages ?? []
        XCTAssertTrue(told.contains { if case .assistant(_, let calls) = $0 { calls.first?.arguments["steps"]?.arrayValue?.first == .string("one") } else { false } }, "\(told)")
        XCTAssertEqual(told.last, .user([.text("no, two")]))
    }

    func testStepsThatGetStuckDoNotWaitForTheModelToFinishWritingThem() async {
        let tool = DraftedExecutor()
        tool.isStuck = true
        let provider = ScriptedStream { stream in
            stream.yield(self.part(#"{"steps":["one","two","#))
            for _ in 0..<200 where !Task.isCancelled { try? await Task.sleep(for: .milliseconds(5)) }
        }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [tool])))
        XCTAssertEqual(tool.did, ["one"])
        XCTAssertEqual(results(events), ["stuck"])
        XCTAssertEqual(events.last, .finished(.completed))
    }

    func testNoStepStartsOnceTheRunIsAbandoned() async {
        let tool = DraftedExecutor()
        let provider = ScriptedStream { stream in stream.yield(self.part(#"{"steps":["one","two","three"]"#)); stream.finish(throwing: ModelProviderError(kind: .malformed, provider: "scripted", message: "")) }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [tool]))
        tool.pause = { _ in try? await Task.sleep(for: .milliseconds(50)) }
        let task = Task { await self.run(loop) }
        _ = await eventually { tool.did == ["one"] }
        task.cancel()
        try? await Task.sleep(for: .milliseconds(250))
        XCTAssertEqual(tool.did, ["one"])
    }

    func testStopWaitsForTheStepThatIsRunningAndReportsIt() async {
        let tool = DraftedExecutor(), box = LoopBox()
        tool.pause = { _ in
            await box.loop?.interrupt()
            try? await Task.sleep(for: .milliseconds(30))
        }
        let provider = ScriptedStream { stream in
            stream.yield(self.part(#"{"steps":["one","two","#))
            _ = await self.eventually { tool.did.count > 1 }
        }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [tool]))
        box.loop = loop
        let events = await run(loop)
        XCTAssertEqual(tool.did, ["one"], "no step starts after Stop")
        XCTAssertEqual(events.last, .finished(.interrupted))
        XCTAssertEqual(results(events).count, 1, "what ran is reported before the task ends")
    }

    func testPersonalDetailsComeBackInPiecesOfACall() {
        let redactor = Redactor()
        let hidden = redactor.redact("mail jo\"@example.com or sam@example.com")
        let json = String(decoding: try! JSONValue.object(["steps": .array([.string("write " + hidden)])]).data(), as: UTF8.self)
        for form in [json, json.replacing("⟨", with: "\\u27e8").replacing("⟩", with: "\\u27E9")] {
            for size in 1...7 {
                var restoring = RestoringArguments(redactor: redactor), out = "", rest = Substring(form)
                while !rest.isEmpty { out += restoring.feed(String(rest.prefix(size))); rest = rest.dropFirst(size) }
                XCTAssertEqual(items(out, by: 100).items, ["write " + redactor.restore(hidden)], "pieces of \(size)")
            }
        }
        XCTAssertTrue(hidden.contains("⟨"))

        let names = ["First ⟨PERSON_2⟩ End", "Second ⟨PERSON_1⟩ End"]
        let vault = Redactor(knownNames: names)
        let tokens = names.map { vault.redact($0) }
        let input = tokens.joined(separator: " ") + " ⟨PERSON_01⟩"
        let expected = names.joined(separator: " ") + " ⟨PERSON_01⟩"
        XCTAssertEqual(vault.restore(JSONValue.string(input)), .string(expected))
        var arguments = RestoringArguments(redactor: vault)
        let streamed = input.map { arguments.feed(String($0)) }.joined()
        XCTAssertEqual(streamed, expected)
    }
}

private final class LoopBox: @unchecked Sendable { var loop: AgentLoop? }
