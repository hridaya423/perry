import XCTest
import PerryCore
@testable import PerryBrain

final class AgentLoopTests: XCTestCase {
    private let context = ToolContext(surface: .agent)

    private func makeLoop(_ responses: [[ModelEvent]])
        -> (AgentLoop, ScriptedProvider, PerryToolHost, RecordingExecutor) {
        let provider = ScriptedProvider(responses: responses)
        let executor = RecordingExecutor(spec: ToolSpec(
            name: "ui.click", description: "click", inputSchema: toolSchema([:])
        ))
        let host = PerryToolHost(executors: [executor])
        return (AgentLoop(provider: provider, host: host), provider, host, executor)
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

    func testWindowComparisonsSendEachPictureWithItsCall() async throws {
        for titles in [["North", "South"], ["South", "North"], ["East", "West", "North", "South"]] {
            let calls = titles.enumerated().map { index, title in
                ToolCall(id: "view\(index)", name: "screen.observe", arguments: .object(["windowTitle": .string(title)]))
            }
            let provider = ScriptedProvider(responses: [
                calls.map(ModelEvent.toolCall) + [.done(.toolUse)],
                [.textDelta("Compared."), .done(.endTurn)],
            ], capabilities: [.tools, .streaming, .vision])
            let executor = RecordingExecutor(spec: ToolSpec(
                name: "screen.observe", description: "look",
                inputSchema: toolSchema(["windowTitle": .object(["type": .string("string")])])
            ))
            executor.body = { call in
                let title = call.arguments["windowTitle"]?.stringValue ?? ""
                return ToolResult(callID: call.id, content: [.text(title), .image(data: Data(title.utf8), mimeType: "image/png")])
            }
            let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
            for await _ in loop.run(system: "", messages: [.user([.text("Compare these windows")])], context: context) {}
            let request = try XCTUnwrap(provider.requests.dropFirst().first)
            let body = OpenAIChatWire().body(for: request, model: "fixture")
            let parts = try XCTUnwrap(body["messages"]?.arrayValue?.last?["content"]?.arrayValue)
            XCTAssertEqual(parts.count, 2 * titles.count)
            for (index, title) in titles.enumerated() where 2 * index + 1 < parts.count {
                XCTAssertTrue(parts[2 * index]["text"]?.stringValue?.contains(calls[index].id) == true)
                XCTAssertEqual(parts[2 * index + 1]["image_url"]?["url"]?.stringValue,
                               "data:image/png;base64," + Data(title.utf8).base64EncodedString())
            }
        }
    }

    func testStepsWrittenAsTheAnswerRunAndAreNeverRead() async {
        for written in ["steps: [\"find file rc30 in /tmp\"]", "```json\n{\"steps\": [\"press Done\"]}\n```"] {
            let pieces = written.map { ModelEvent.textDelta(String($0)) }
            let result = await answer([pieces + [.done(.endTurn)], [.textDelta("steps are listed on the page."), .done(.endTurn)]])
            XCTAssertEqual(result.shown, "steps are listed on the page.")
            XCTAssertEqual(result.asked, 2)
            XCTAssertEqual(result.finish, .completed)
        }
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
        let loop = AgentLoop(provider: provider, host: host)
        let task = Task { await collect(loop.run(system: "s", messages: [], context: context)) }
        try? await Task.sleep(nanoseconds: 50_000_000)
        await loop.interrupt()
        let events = await task.value
        XCTAssertEqual(finishReason(events), .interrupted)
    }

    func testNothingButTheModelEndsATask() async {
        let steps = (0..<150).map { ToolCall(id: "\($0)", name: "ui.click", arguments: .object([:])) }
        let unknown = ToolCall(id: "unknown", name: "ui.fly", arguments: .object([:]))
        let (loop, provider, _, executor) = makeLoop((steps + [unknown]).map { [.toolCall($0), .done(.toolUse)] }
            + [[.textDelta("Half an"), .done(.maxTokens)], [.textDelta(" answer."), .done(.endTurn)]])
        let events = await collect(loop.run(system: "s", messages: [.user([.text("go"), .image(data: Data([1]), mimeType: "image/png")])], context: context))
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual(executor.callCount, 150)
        XCTAssertEqual(provider.requests.count, 153)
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

    func testAnAnswerAboutWorkThatNeverRanIsSentBackOnce() async {
        let transcript = "files.list(\"/tmp\")\n[Observation: The folder contains 5 files.]\nResult: 5 files found."
        let claim = "Your files are saved in the Documents folder."
        for (text, isBelieved) in [(transcript, false), (claim, true)] {
            let run = await answer([[.textDelta(text), .done(.endTurn)], [.textDelta(text), .done(.endTurn)]], tool: "files.list")
            XCTAssertEqual(run.asked, 2, text)
            XCTAssertEqual(run.finish == .completed, isBelieved, text)
        }
    }

    func testAnotherBrainTakesOverOnceTheFirstGetsNowhere() async {
        let call = ToolCall(id: "t", name: "ui.click", arguments: .object([:])), again: [ModelEvent] = [.toolCall(call), .done(.toolUse)]
        let first = ScriptedProvider(responses: Array(repeating: again, count: 9)), second = ScriptedProvider(responses: [[.textDelta("It is done now."), .done(.endTurn)]])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        executor.body = { call in
            var result = ToolResult.text(call.id, "nothing happened")
            result.isStuck = executor.callCount > 2
            return result
        }
        let loop = AgentLoop(provider: first, host: PerryToolHost(executors: [executor]), helper: { (second, .deep) })
        let events = await collect(loop.run(system: "s", messages: [.user([.text("go")])], context: context))
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual([first.requests.count, second.requests.count], [3, 1])
        XCTAssertEqual(second.requests[0].messages.count { if case .toolResult = $0 { true } else { false } }, 3, "It has to know what was tried")
    }

    func testLookingAtTheSameThingAgainAndAgainIsGettingNowhereButWatchingATimerIsNot() async {
        let look = ToolCall(id: "t", name: "screen.look", arguments: .object([:])), again: [ModelEvent] = [.toolCall(look), .done(.toolUse)], done: [ModelEvent] = [.textDelta("It is done now."), .done(.endTurn)]
        for (isTimer, looks) in [(false, 4), (true, 8)] {
            let first = ScriptedProvider(responses: Array(repeating: again, count: 8) + [done]), second = ScriptedProvider(responses: [done])
            let executor = RecordingExecutor(spec: ToolSpec(name: "screen.look", description: "l", inputSchema: toolSchema([:]), readOnly: true))
            executor.body = { call in .text(call.id, "taken \(executor.callCount).5 s after your last step\nTimer \(isTimer ? executor.callCount : 0)") }
            let loop = AgentLoop(provider: first, host: PerryToolHost(executors: [executor]), helper: { (second, .deep) })
            _ = await collect(loop.run(system: "s", messages: [.user([.text("go")])], context: context))
            XCTAssertEqual([executor.callCount, second.requests.count], [looks, isTimer ? 0 : 1])
        }
    }

    func testAModelThatNeverStopsGettingNowhereIsStopped() async {
        let call = ToolCall(id: "t", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: Array(repeating: [.toolCall(call), .done(.toolUse)], count: 40))
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        executor.body = { call in
            var result = ToolResult.text(call.id, "nothing happened")
            result.isStuck = true
            return result
        }
        let events = await collect(AgentLoop(provider: provider, host: PerryToolHost(executors: [executor])).run(system: "s", messages: [.user([.text("go")])], context: context))
        guard case .failed = finishReason(events) else { return XCTFail("\(String(describing: finishReason(events)))") }
        XCTAssertLessThan(executor.callCount, 10)
    }

    func testAnAnswerThatLeavesPartOfTheTaskIsSentBackUnseen() async {
        let call = ToolCall(id: "t", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [
            [.toolCall(call), .done(.toolUse)], [.textDelta("Opened the page."), .done(.endTurn)], [.toolCall(call), .done(.toolUse)], [.textDelta("Opened the page and liked the post."), .done(.endTurn)],
        ])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))]))
        let events = await collect(loop.run(system: "s", messages: [.user([.text("go")])], context: context, doubt: { $0.contains("liked") ? nil : "The user also asked: like the post." }))
        XCTAssertEqual(events.compactMap { if case .textDelta(let text) = $0 { text } else { nil } }.joined(), "Opened the page and liked the post.")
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
        let asking: [ModelEvent] = [.textDelta("The change is ready and awaiting your approval."), .done(.endTurn)]
        let provider = ScriptedProvider(responses: [asking, asking])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: ToolContext(surface: .agent, unattended: true)))
        guard case .failed = finishReason(events) else {
            return XCTFail("An approval wait on an unattended turn must fail")
        }
    }
}

final class AgentLoopSteerTests: XCTestCase {
    private let context = ToolContext(surface: .agent)

    func testSteerDropsQueuedToolCallsButLetsTheDispatchedOneFinish() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: root) }
        let files = try LocalWorkspaceFiles(root: root)
        let calls = ["a", "b", "c"].map { ToolCall(id: $0, name: "ui.click", arguments: .object([:])) }
        let provider = ScriptedProvider(responses: [
            calls.map { .toolCall($0) } + [.done(.toolUse)],
            [.textDelta("Done"), .done(.endTurn)],
        ])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let gate = AsyncStream<Void>.makeStream()
        let started = AsyncStream<Void>.makeStream()
        executor.body = { call in
            try await files.write(path: "before", contents: "first")
            started.continuation.yield()
            var iterator = gate.stream.makeAsyncIterator()
            _ = await iterator.next()
            try? await files.write(path: "after", contents: "stale")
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

        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appendingPathComponent("before").path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("after").path))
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

    func testWhatWasReadEarlierIsStillThereToAnswerFrom() {
        func looks(_ count: Int) -> [ModelMessage] {
            (0..<count).flatMap { index in [
                .assistant(text: "", toolCalls: [ToolCall(id: "\(index)", name: "ui.do", arguments: .object([:]))]),
                .toolResult(callID: "\(index)", content: [.text(String(repeating: "x", count: 5000) + "price \(index)"), .image(data: Data([1]), mimeType: "image/jpeg")], isError: false),
            ] }
        }
        func read(_ messages: [ModelMessage]) -> String { "\(messages)" }
        var few = looks(6), many = looks(60)
        AgentLoop.trimStaleObservations(&few)
        AgentLoop.trimStaleObservations(&many)
        XCTAssertTrue((0..<6).allSatisfy { read(few).contains("price \($0)") })
        XCTAssertLessThan(read(many).utf8.count, 150_000)
        XCTAssertTrue(read(many).contains("price 59"))
    }
}
