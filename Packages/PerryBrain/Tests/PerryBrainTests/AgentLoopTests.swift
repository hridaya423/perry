import XCTest
import PerryCore
@testable import PerryBrain

final class AgentLoopTests: XCTestCase {
    private let context = ToolContext(surface: .agent)

    private func makeLoop(_ responses: [[ModelEvent]], budgets: AgentLoop.Budgets = .init())
        -> (AgentLoop, ScriptedProvider, PerryToolHost, RecordingExecutor) {
        let provider = ScriptedProvider(responses: responses)
        let executor = RecordingExecutor(spec: ToolSpec(
            name: "ui.click", description: "click", inputSchema: toolSchema([:])
        ))
        let host = PerryToolHost(executors: [executor])
        return (AgentLoop(provider: provider, host: host, budgets: budgets), provider, host, executor)
    }

    private func collect(_ stream: AsyncStream<AgentLoopEvent>) async -> [AgentLoopEvent] {
        var events: [AgentLoopEvent] = []
        for await event in stream { events.append(event) }
        return events
    }

    private func finishReason(_ events: [AgentLoopEvent]) -> AgentFinish? {
        events.compactMap { if case .finished(let f) = $0 { return f }; return nil }.last
    }

    private func answer(_ responses: [[ModelEvent]], tool: String = "ui.do", context: ToolContext? = nil) async -> (shown: String, asked: Int, finish: AgentFinish?) {
        let provider = ScriptedProvider(responses: responses)
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [RecordingExecutor(spec: ToolSpec(name: tool, description: "act", inputSchema: toolSchema([:])))]))
        let events = await collect(loop.run(system: "", messages: [.user([.text("What rate is it running at?")])], context: context ?? self.context))
        return (events.compactMap { if case .textDelta(let text) = $0 { text } else { nil } }.joined(), provider.requests.count, finishReason(events))
    }

    func testIncompleteStreamsNeverCompleteOrDispatchTools() async {
        let call = ToolCall(id: "unfinished", name: "ui.click", arguments: .object([:]))
        let cases: [[ModelEvent]] = [
            [], [.textDelta("Partial answer")], [.toolCall(call)],
            [.toolCall(call), .done(.other("incomplete"))],
            [.done(.toolUse)], [.toolCall(call), .done(.endTurn)]
        ]
        for response in cases {
            let (loop, _, _, executor) = makeLoop([response])
            let events = await collect(loop.run(system: "Perry", messages: [], context: context))
            guard case .failed = finishReason(events) else {
                XCTFail("Incomplete response reported success: \(response)")
                continue
            }
            XCTAssertEqual(executor.callCount, 0)
        }
    }

    func testToolCallRoundTrip() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let (loop, provider, _, executor) = makeLoop([
            [.textDelta("Clicking."), .toolCall(call), .done(.toolUse)],
            [.textDelta("Done."), .done(.endTurn)],
        ])
        let events = await collect(loop.run(system: "s", messages: [.user([.text("go")])], context: context))
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual(executor.callCount, 1)
        XCTAssertEqual(provider.requests.count, 2)
        let second = provider.requests[1].messages
        XCTAssertTrue(second.contains(.assistant(text: "Clicking.", toolCalls: [call])))
        XCTAssertTrue(second.contains(.toolResult(callID: "t1", content: [.text("ok")], isError: false)))
    }

    func testInterruptDuringToolCalls() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        var queue: [[ModelEvent]] = []
        for _ in 0..<100 { queue.append([.toolCall(call), .done(.toolUse)]) }
        let provider = ScriptedProvider(responses: queue)
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        executor.body = { call in
            try? await Task.sleep(nanoseconds: 5_000_000)
            return .text(call.id, "ok")
        }
        let host = PerryToolHost(executors: [executor])
        let loop = AgentLoop(provider: provider, host: host, budgets: .init(maxToolCalls: 90))
        let task = Task { await collect(loop.run(system: "s", messages: [], context: context)) }
        try? await Task.sleep(nanoseconds: 50_000_000)
        await loop.interrupt()
        let events = await task.value
        XCTAssertEqual(finishReason(events), .interrupted)
    }

    func testToolCallBudget() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        var queue: [[ModelEvent]] = []
        for _ in 0..<10 { queue.append([.toolCall(call), .done(.toolUse)]) }
        let (loop, _, _, _) = makeLoop(queue, budgets: .init(maxToolCalls: 2))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .budgetToolCalls)
    }

    func testPauseHoldsAtBoundaryUntilResumed() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let second = ToolCall(id: "t2", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [
            [.toolCall(call), .toolCall(second), .done(.toolUse)],
            [.textDelta("Done"), .done(.endTurn)]
        ])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let firstCallMayFinish = AsyncStream<Void>.makeStream()
        executor.body = { call in
            if call.id == "t1" {
                var gate = firstCallMayFinish.stream.makeAsyncIterator()
                _ = await gate.next()
            }
            return .text(call.id, "ok")
        }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        var events: [AgentLoopEvent] = []
        var pausedCallCount: Int?
        var requestedPause = false
        for await event in loop.run(system: "s", messages: [], context: context) {
            events.append(event)
            switch event {
            case .toolCallStarted where !requestedPause:
                requestedPause = true
                await loop.pause()
                firstCallMayFinish.continuation.finish()
            case .note(let note) where note.hasPrefix("paused after") && pausedCallCount == nil:
                pausedCallCount = executor.callCount
                await loop.resume()
            default:
                break
            }
        }
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual(pausedCallCount, 1, "pause must hold before the second tool call starts")
        let notes = events.compactMap { event -> String? in if case .note(let note) = event { return note }; return nil }
        XCTAssertEqual(notes, ["paused after 1 tool calls", "resumed"])
        XCTAssertEqual(executor.callCount, 2)
    }

    func testInterruptBeforeRunStartsRunsNothing() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let (loop, provider, _, executor) = makeLoop([[.toolCall(call), .done(.toolUse)]])
        await loop.interrupt()
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .interrupted)
        XCTAssertEqual(executor.callCount, 0)
        XCTAssertTrue(provider.requests.isEmpty)
    }

    func testFabricatedToolTranscriptFailsInsteadOfCompleting() async {
        let fabricated = """
            files.list("/tmp")
            [Observation: The folder contains 5 files.]
            Result: 5 files found.
            """
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.list", description: "list", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta(fabricated), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("A fake tool transcript must not record as completed")
        }
    }

    func testFabricatedActionClaimFailsInsteadOfCompleting() async {
        let fabricated = """
            **Action completed:** File drill-proof.txt created in /tmp/workspace with content hello.
            """
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.write", description: "write", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta(fabricated), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("A fabricated action claim must not record as completed")
        }
    }

    func testMidSentenceToolMentionStillCompletes() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.create", description: "create", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("I cannot do that here — normally the files.create tool would do it."), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .completed)
    }

    func testUnattendedAwaitingApprovalFailsInsteadOfParking() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.write", description: "write", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("The change is ready and awaiting your approval."), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: ToolContext(surface: .agent, unattended: true)))
        guard case .failed = finishReason(events) else {
            return XCTFail("An approval wait on an unattended turn must fail")
        }
    }
}

final class AgentLoopSteerTests: XCTestCase {
    private let context = ToolContext(surface: .agent)

    func testSteerDropsQueuedToolCallsButLetsTheDispatchedOneFinish() async {
        let calls = ["a", "b", "c"].map { ToolCall(id: $0, name: "ui.click", arguments: .object([:])) }
        let provider = ScriptedProvider(responses: [
            calls.map { .toolCall($0) } + [.done(.toolUse)],
            [.textDelta("Done"), .done(.endTurn)],
        ])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let gate = AsyncStream<Void>.makeStream()
        let started = AsyncStream<Void>.makeStream()
        executor.body = { call in
            started.continuation.yield()
            var iterator = gate.stream.makeAsyncIterator()
            _ = await iterator.next()
            return .text(call.id, Task.isCancelled ? "cancelled" : "ok")
        }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let stream = loop.run(system: "s", messages: [], context: context)
        let task = Task { () -> [AgentLoopEvent] in
            var events: [AgentLoopEvent] = []
            for await event in stream { events.append(event) }
            return events
        }
        var iterator = started.stream.makeAsyncIterator()
        _ = await iterator.next()
        await loop.steer("use column C")
        gate.continuation.yield()
        let events = await task.value

        XCTAssertEqual(executor.calls.map(\.id), ["a"])
        XCTAssertEqual(events.last, .finished(.completed))
        let results = provider.requests[1].messages.compactMap { message -> (String, Bool)? in
            if case .toolResult(let id, _, let isError) = message { return (id, isError) }
            return nil
        }
        XCTAssertEqual(results.map(\.0), ["a", "b", "c"])
        XCTAssertEqual(results.map(\.1), [false, true, true])
        XCTAssertEqual(provider.requests[1].messages.last, .user([.text("use column C")]))
    }

    private func twoClicks() -> (ScriptedProvider, RecordingExecutor) {
        func click(_ id: String) -> [ModelEvent] { [.toolCall(ToolCall(id: id, name: "ui.click", arguments: .object([:]))), .done(.toolUse)] }
        return (ScriptedProvider(responses: [click("1"), click("2"), [.textDelta("Looked again."), .done(.endTurn)]]),
                RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:]))))
    }

    func testStopWhileALaterActionIsBeingProvenIsNeverReportedAsDone() async {
        let (provider, executor) = twoClicks()
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: [], context: context, receipt: { call, _, _ in
            guard call.id == "2" else { return nil }
            await loop.interrupt()
            return "Opened Sound."
        }) { events.append(event) }
        XCTAssertEqual(events.last, .finished(.interrupted))
        XCTAssertFalse(events.contains { if case .textDelta(let text) = $0 { text.contains("Opened Sound.") } else { false } })
    }
}
