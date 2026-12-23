import XCTest
import PerryCore
@testable import PerryBrain

private final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false
    var isSet: Bool { lock.withLock { value } }
    func set(_ newValue: Bool = true) { lock.withLock { value = newValue } }
}

private final class Journal: @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String] = []
    func add(_ entry: String) { lock.withLock { entries.append(entry) } }
    var all: [String] { lock.withLock { entries } }
    func index(_ entry: String) -> Int? { all.firstIndex(of: entry) }
}

private func eventually(_ seconds: Double = 2, _ condition: @Sendable () -> Bool) async -> Bool {
    let deadline = Date().addingTimeInterval(seconds)
    while Date() < deadline {
        if condition() { return true }
        try? await Task.sleep(nanoseconds: 5_000_000)
    }
    return condition()
}

private final class Holder: @unchecked Sendable { var loop: AgentLoop? }

private final class StagedProvider: ModelProvider, @unchecked Sendable {
    enum Step {
        case emit(ModelEvent)
        case hold(@Sendable () async -> Void)
        case fail(ModelProviderError)
    }

    let id: ProviderID = "staged"
    let displayName = "Staged"
    let capabilities: ModelCapabilities = [.tools, .streaming]
    private let lock = NSLock()
    private var turns: [[Step]]
    private(set) var requests: [ModelRequest] = []

    init(_ turns: [[Step]]) { self.turns = turns }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let steps = lock.withLock { () -> [Step] in
            requests.append(request)
            return turns.isEmpty ? [] : turns.removeFirst()
        }
        return AsyncThrowingStream { continuation in
            let task = Task {
                for step in steps {
                    switch step {
                    case .emit(let event): continuation.yield(event)
                    case .hold(let body): await body()
                    case .fail(let error):
                        continuation.finish(throwing: error)
                        return
                    }
                }
                continuation.finish()
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    func warm() async {}
}

final class EarlyToolDispatchTests: XCTestCase {
    private func read(_ name: String, tier: TrustTier = .green, schema: JSONValue = toolSchema([:]), journal: Journal? = nil) -> RecordingExecutor {
        let executor = RecordingExecutor(spec: ToolSpec(name: name, description: name, inputSchema: schema, tier: tier, readOnly: true))
        if let journal {
            executor.body = { call in
                journal.add("start:\(call.id)")
                defer { journal.add("end:\(call.id)") }
                return .text(call.id, "ok")
            }
        }
        return executor
    }

    private func write(_ name: String, journal: Journal? = nil) -> RecordingExecutor {
        let executor = RecordingExecutor(spec: ToolSpec(name: name, description: name, inputSchema: toolSchema([:]), tier: .yellow))
        if let journal {
            executor.body = { call in
                journal.add("start:\(call.id)")
                try? await Task.sleep(nanoseconds: 20_000_000)
                journal.add("end:\(call.id)")
                return .text(call.id, "ok")
            }
        }
        return executor
    }

    private func call(_ id: String, _ name: String, _ arguments: JSONValue = .object([:])) -> ToolCall {
        ToolCall(id: id, name: name, arguments: arguments)
    }

    private func run(_ loop: AgentLoop, context: ToolContext = ToolContext(surface: .agent)) async -> [AgentLoopEvent] {
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: [.user([.text("go")])], context: context) { events.append(event) }
        return events
    }

    private func finish(_ events: [AgentLoopEvent]) -> AgentFinish? {
        events.compactMap { event -> AgentFinish? in
            if case .finished(let reason) = event { return reason }
            return nil
        }.last
    }

    private func finishedIDs(_ events: [AgentLoopEvent]) -> [String] {
        events.compactMap { event -> String? in
            if case .toolCallFinished(let result) = event { return result.callID }
            return nil
        }
    }

    private let answer: [StagedProvider.Step] = [.emit(.textDelta("Done")), .emit(.done(.endTurn))]

    func testBrowserReadsStaySerialBecauseTheyCanChangeTabAttachment() {
        let host = PerryToolHost(executors: [read("browser.page")])
        XCTAssertFalse(host.canRunWithoutConsentOrSideEffects(call("1", "browser.page"), context: ToolContext(surface: .agent)))
    }

    /// A tool that shows its result, waits for the model to have been asked, and then ends with `last`.
    private struct Previewer: ToolExecutor {
        let spec = ToolSpec(name: "ui.act", description: "", inputSchema: toolSchema([:]), tier: .yellow)
        let last: String
        let settled: @Sendable () async -> Void

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            context.preview?(.text(call.id, "as it looks"))
            await settled()
            return .text(call.id, last)
        }
    }

    func testTheModelIsAskedWhileAToolMakesSureAndItsAnswerIsUsed() async {
        let provider = StagedProvider([[.emit(.toolCall(call("a", "ui.act"))), .emit(.done(.toolUse))], answer])
        let wasAsked = Flag()
        let tool = Previewer(last: "as it looks") { wasAsked.set(await eventually { provider.requests.count == 2 }) }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [tool])))
        XCTAssertTrue(wasAsked.isSet)
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(provider.requests.count, 2, "the answer that was already on its way is the one used")
        XCTAssertTrue(events.contains(.textDelta("Done")))
    }

    /// A tool that goes on watching for as long as the model only thinks.
    private struct Watcher: ToolExecutor {
        let spec = ToolSpec(name: "ui.act", description: "", inputSchema: toolSchema([:]), tier: .yellow)
        let journal: Journal

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let result = ToolResult.text(call.id, "as it looks")
            if await context.isPondering?(result) != false { journal.add("too soon") }
            context.preview?(result)
            func becomes(_ wanted: Bool) async -> Bool {
                for _ in 0..<400 where await context.isPondering?(result) != wanted { try? await Task.sleep(for: .milliseconds(5)) }
                return await context.isPondering?(result) == wanted
            }
            if await becomes(true) { journal.add("thinking") }
            if await context.isPondering?(.text(call.id, "another")) == true { journal.add("wrong result") }
            if await becomes(false) { journal.add("answering") }
            return result
        }
    }

    func testAToolCanWatchUntilTheModelBeginsToAnswer() async {
        let journal = Journal()
        let provider = StagedProvider([[.emit(.toolCall(call("a", "ui.act"))), .emit(.done(.toolUse))],
                                       [.hold { _ = await eventually { journal.all == ["thinking"] } }] + answer])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [Watcher(journal: journal)])))
        XCTAssertEqual(journal.all, ["thinking", "answering"])
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(provider.requests.count, 2)
    }

    func testAnAnswerToAResultThatChangedIsNeverUsed() async {
        let wrong: [StagedProvider.Step] = [.emit(.textDelta("Too early")), .emit(.toolCall(call("b", "ui.act"))), .emit(.done(.toolUse))]
        let provider = StagedProvider([[.emit(.toolCall(call("a", "ui.act"))), .emit(.done(.toolUse))], wrong, answer])
        let tool = Previewer(last: "as it is") { _ = await eventually { provider.requests.count == 2 } }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [tool])))
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(finishedIDs(events), ["a"], "nothing the early answer asked for was done")
        XCTAssertFalse(events.contains(.textDelta("Too early")))
        XCTAssertEqual(provider.requests.last?.messages.last, .toolResult(callID: "a", content: [.text("as it is")], isError: false))
    }

    func testPausingThrowsAwayAnAnswerAskedForEarly() async {
        let provider = StagedProvider([[.emit(.toolCall(call("a", "ui.act"))), .emit(.done(.toolUse))], [.emit(.textDelta("Stale")), .emit(.done(.endTurn))], answer])
        let paused = Journal(), loop = Holder()
        let tool = Previewer(last: "as it looks") {
            _ = await eventually { provider.requests.count == 2 }
            await loop.loop?.pause()
            paused.add("paused")
        }
        let made = AgentLoop(provider: provider, host: PerryToolHost(executors: [tool]))
        loop.loop = made
        async let events = run(made)
        _ = await eventually { !paused.all.isEmpty }
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(provider.requests.count, 2)
        await made.resume()
        let seen = await events
        XCTAssertEqual(finish(seen), .completed)
        XCTAssertEqual(provider.requests.count, 3)
        XCTAssertFalse(seen.contains(.textDelta("Stale")))
    }

    func testReadOnlyCallRunsWhileTheModelIsStillStreaming() async {
        let reader = read("files.read")
        let sawToolBeforeStreamEnded = Flag()
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))),
             .hold { sawToolBeforeStreamEnded.set(await eventually { reader.callCount == 1 }) },
             .emit(.done(.toolUse))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [reader])))
        XCTAssertTrue(sawToolBeforeStreamEnded.isSet, "a finalized read-only call must not wait for the end of the stream")
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(reader.callCount, 1)
        XCTAssertTrue(provider.requests[1].messages.contains(.toolResult(callID: "a", content: [.text("ok")], isError: false)))
    }

    func testWritesAndSideEffectingCallsWaitForTheWholeResponse() async {
        let writer = write("files.write")
        let ranDuringStream = Flag()
        let provider = StagedProvider([
            [.emit(.toolCall(call("w", "files.write"))),
             .hold { ranDuringStream.set(await eventually(0.15) { writer.callCount > 0 }) },
             .emit(.done(.toolUse))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [writer])))
        XCTAssertFalse(ranDuringStream.isSet, "no speculative writes")
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(writer.callCount, 1)
    }

    func testReadsNeverOvertakeAnEarlierWriteAndResultsKeepCallOrder() async {
        let journal = Journal()
        let first = read("files.read", journal: journal)
        let writer = write("files.write", journal: journal)
        let second = read("files.list", journal: journal)
        let writeStartedEarly = Flag()
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))),
             .emit(.toolCall(call("w", "files.write"))),
             .emit(.toolCall(call("b", "files.list"))),
             .hold {
                 _ = await eventually { first.callCount == 1 }
                 try? await Task.sleep(nanoseconds: 100_000_000)
                 writeStartedEarly.set(writer.callCount > 0 || second.callCount > 0)
             },
             .emit(.done(.toolUse))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [first, writer, second])))
        XCTAssertFalse(writeStartedEarly.isSet, "a write and everything after it wait for the stream")
        XCTAssertEqual(finish(events), .completed)
        let order = ["start:a", "end:a", "start:w", "end:w", "start:b", "end:b"]
        XCTAssertEqual(journal.all, order)
        let results = provider.requests[1].messages.compactMap { message -> String? in
            if case .toolResult(let id, _, _) = message { return id }
            return nil
        }
        XCTAssertEqual(results, ["a", "w", "b"])
        let finished = finishedIDs(events)
        XCTAssertEqual(finished, ["a", "w", "b"])
    }

    func testIndependentReadsOverlapButReportInCallOrder() async {
        let journal = Journal()
        let reader = read("files.read")
        reader.body = { call in
            journal.add("start:\(call.id)")
            _ = await eventually { journal.all.count >= 2 }
            if call.id == "a" { try? await Task.sleep(nanoseconds: 60_000_000) }
            journal.add("end:\(call.id)")
            return .text(call.id, "ok")
        }
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))), .emit(.toolCall(call("b", "files.read"))), .emit(.done(.toolUse))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [reader])))
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(journal.all.prefix(2).sorted(), ["start:a", "start:b"], "both reads must be in flight before either ends")
        XCTAssertEqual(journal.index("end:b").map { $0 < (journal.index("end:a") ?? 0) }, true)
        let finished = finishedIDs(events)
        XCTAssertEqual(finished, ["a", "b"], "a slow first read must not let the second result jump ahead")
    }

    func testReadsAfterTheStreamOverlapToo() async {
        let journal = Journal()
        let writer = write("files.write", journal: journal)
        let reader = read("files.read")
        reader.body = { call in
            journal.add("start:\(call.id)")
            _ = await eventually { journal.all.filter { $0.hasPrefix("start:r") }.count == 2 }
            journal.add("end:\(call.id)")
            return .text(call.id, "ok")
        }
        let provider = StagedProvider([
            [.emit(.toolCall(call("w", "files.write"))), .emit(.toolCall(call("r1", "files.read"))),
             .emit(.toolCall(call("r2", "files.read"))), .emit(.done(.toolUse))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [writer, reader])))
        XCTAssertEqual(finish(events), .completed)
        XCTAssertLessThan(journal.index("end:w") ?? Int.max, journal.index("start:r1") ?? -1)
        XCTAssertLessThan(journal.index("start:r2") ?? Int.max, journal.index("end:r1") ?? -1)
    }

    func testToolsNeedingConsentNeverStartBeforeTheStreamEnds() async {
        let guarded = read("files.search", tier: .orange)
        let approvals = Flag()
        let startedBeforeEnd = Flag()
        let context = ToolContext(surface: .agent, approve: { _, _ in
            approvals.set()
            return .approvedOnce
        })
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.search"))),
             .hold { startedBeforeEnd.set(await eventually(0.15) { guarded.callCount > 0 || approvals.isSet }) },
             .emit(.done(.toolUse))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [guarded])), context: context)
        XCTAssertFalse(startedBeforeEnd.isSet, "consent prompts must not appear for a response that is still streaming")
        XCTAssertEqual(finish(events), .completed)
        XCTAssertTrue(approvals.isSet)
        XCTAssertEqual(guarded.callCount, 1)
    }

    func testInvalidArgumentsAreNotStartedAndStillReachTheModelAsAnError() async {
        let reader = read("files.read", schema: toolSchema(["path": .object(["type": .string("string")])], required: ["path"]))
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))), .emit(.done(.toolUse))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [reader])))
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(reader.callCount, 0)
        let errors = provider.requests[1].messages.compactMap { message -> Bool? in
            if case .toolResult("a", _, let isError) = message { return isError }
            return nil
        }
        XCTAssertEqual(errors, [true])
    }

    func testStopCancelsAReadStartedEarlyAndNeverReportsCompletion() async {
        let cancelled = Flag()
        let reader = read("files.read")
        reader.body = { _ in
            do { try await Task.sleep(nanoseconds: 20_000_000_000) } catch { cancelled.set(); throw error }
            return .text("a", "late")
        }
        let loopBox = LoopBox()
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))),
             .hold {
                 _ = await eventually { reader.callCount == 1 }
                 await loopBox.loop?.interrupt()
             },
             .emit(.done(.toolUse))],
            answer,
        ])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [reader]))
        loopBox.loop = loop
        let events = await run(loop)
        XCTAssertEqual(finish(events), .interrupted)
        let readEnded = await eventually { cancelled.isSet }
        XCTAssertTrue(readEnded)
        XCTAssertEqual(provider.requests.count, 1, "a stopped run must not ask the model for another turn")
    }

    func testStreamFailureCancelsReadsAndDiscardsTheirResults() async {
        let cancelled = Flag()
        let reader = read("files.read")
        reader.body = { _ in
            do { try await Task.sleep(nanoseconds: 20_000_000_000) } catch { cancelled.set(); throw error }
            return .text("a", "late")
        }
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))),
             .hold { _ = await eventually { reader.callCount == 1 } },
             .fail(ModelProviderError(kind: .network, provider: "staged", message: "offline"))],
            answer,
        ])
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [reader])))
        guard case .providerError = finish(events) else { return XCTFail("expected providerError, got \(String(describing: finish(events)))") }
        let reaped = await eventually { cancelled.isSet }
        XCTAssertTrue(reaped, "a read whose turn failed must be cancelled, not left running")
        XCTAssertEqual(provider.requests.count, 1)
    }

    func testToolCallBudgetStillBindsEarlyReads() async {
        let reader = read("files.read")
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))), .emit(.toolCall(call("b", "files.read"))), .emit(.done(.toolUse))],
            answer,
        ])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [reader]), budgets: .init(maxToolCalls: 1))
        let events = await run(loop)
        XCTAssertEqual(finish(events), .budgetToolCalls)
        XCTAssertEqual(reader.callCount, 1)
    }

    func testPausedLoopHoldsEarlyReadsUntilResumed() async {
        let reader = read("files.read")
        let provider = StagedProvider([
            [.emit(.toolCall(call("a", "files.read"))), .emit(.done(.toolUse))],
            answer,
        ])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [reader]), paused: true)
        let task = Task { await run(loop) }
        try? await Task.sleep(nanoseconds: 100_000_000)
        XCTAssertEqual(reader.callCount, 0)
        await loop.resume()
        let events = await task.value
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(reader.callCount, 1)
    }

    func testConversationPreparationAndTheRunShareOneContextWindowRead() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let store = ThreadStore(directory: root)
        let saved = try await store.upsert(PerryThread(turns: []))
        let thread = try await store.beginTurn(to: saved.id, question: "Hello")
        let provider = ScriptedProvider(responses: [[.textDelta("Hi"), .done(.endTurn)]], capacity: 100_000)
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: []))
        let context = ToolContext(surface: .agent)
        let prepared = try await loop.prepareConversation(
            thread: thread, question: "Hello", runID: UUID(), store: store,
            system: "s", context: context, tier: .deep, currentParts: [.text("Hello")]
        )
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: prepared.messages, context: context) { events.append(event) }
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(provider.capacityReads, 1, "the context window is a network probe on local servers; read it once per run")
    }
}

private final class LoopBox: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: AgentLoop?
    var loop: AgentLoop? {
        get { lock.withLock { stored } }
        set { lock.withLock { stored = newValue } }
    }
}

final class PromptCacheWireTests: XCTestCase {
    private func sentBody(_ transport: FixtureLineStreaming) throws -> JSONValue {
        try XCTUnwrap(JSONValue(parsing: transport.requests.first?.httpBody ?? Data()))
    }

    func testAnthropicMarksToolsAndTheConversationTailForCaching() async throws {
        let transport = try FixtureLineStreaming(fixture: "anthropic-text")
        let other = ToolSpec(name: "get_time", description: "time", inputSchema: sampleTool.inputSchema)
        _ = try await drain(HTTPModelProvider.preset("anthropic", key: "k", transport: transport).stream(ModelRequest(
            system: "be terse",
            messages: [
                .user([.text("hi")]),
                .assistant(text: "", toolCalls: [ToolCall(id: "t1", name: "get_weather", arguments: .object([:]))]),
                .toolResult(callID: "t1", content: [.text("sunny"), .text("warm")], isError: false),
            ],
            tools: [sampleTool, other], tier: .deep
        )))
        let body = try sentBody(transport)
        let tools = try XCTUnwrap(body["tools"]?.arrayValue)
        XCTAssertNil(tools[0]["cache_control"])
        XCTAssertEqual(tools[1]["cache_control"]?["type"], .string("ephemeral"))
        XCTAssertEqual(body["system"], .array([.object(["type": .string("text"), "text": .string("be terse"), "cache_control": .object(["type": .string("ephemeral")])])]))
        let messages = try XCTUnwrap(body["messages"]?.arrayValue)
        XCTAssertNil(messages[0]["content"]?.arrayValue?.last?["cache_control"])
        let result = try XCTUnwrap(messages[2]["content"]?.arrayValue?.last)
        XCTAssertEqual(result["cache_control"]?["type"], .string("ephemeral"))
        XCTAssertEqual(result["content"]?.arrayValue?.count, 2)
    }

    func testAnthropicNeverMarksAnEmptyTextBlock() {
        let empty = JSONValue.object(["role": .string("user"), "content": .array([.object(["type": .string("text"), "text": .string("")])])])
        XCTAssertEqual(AnthropicWire.cachingTail(of: [empty]), [empty])
        XCTAssertEqual(AnthropicWire.cachingTail(of: []), [])
    }

    func testAnthropicInputUsageCountsCachedTokens() async throws {
        let body = """
            data: {"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":200,"cache_creation_input_tokens":30}}}

            data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}

            data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}

            data: {"type":"message_stop"}


            """
        let events = try await drain(HTTPModelProvider.preset("anthropic", key: "k", transport: FixtureLineStreaming(body: body)).stream(sampleRequest()))
        XCTAssertTrue(events.contains(.usage(inputTokens: 240, outputTokens: 5)))
    }

    func testOpenAIResponsesRoutesTurnsOfOneConversationToTheSameCache() async throws {
        let keyed = try FixtureLineStreaming(fixture: "openai-text")
        _ = try await drain(HTTPModelProvider.preset("openai", key: "k", transport: keyed).stream(
            ModelRequest(system: "s", messages: [.user([.text("hi")])], tier: .deep, conversationKey: "thread-1")
        ))
        XCTAssertEqual(try sentBody(keyed)["prompt_cache_key"], .string("thread-1"))
        let unkeyed = try FixtureLineStreaming(fixture: "openai-text")
        _ = try await drain(HTTPModelProvider.preset("openai", key: "k", transport: unkeyed).stream(sampleRequest()))
        XCTAssertNil(try sentBody(unkeyed)["prompt_cache_key"])
    }
}
