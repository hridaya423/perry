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

    func testOnlyTheFirstCallOfAReplyHasSeenEveryEarlierResult() async {
        func click(_ id: String) -> ModelEvent { .toolCall(ToolCall(id: id, name: "ui.click", arguments: .object([:]))) }
        let (loop, _, _, executor) = makeLoop([
            [click("a"), click("b"), .done(.toolUse)], [click("c"), .done(.toolUse)], [.textDelta("Done."), .done(.endTurn)],
        ])
        _ = await collect(loop.run(system: "", messages: [.user([.text("go")])], context: context))
        XCTAssertEqual(executor.contexts.map(\.sawLatestResult), [true, false, true])
    }

    private func answer(_ responses: [[ModelEvent]], tool: String = "ui.do", context: ToolContext? = nil) async -> (shown: String, asked: Int, finish: AgentFinish?) {
        let provider = ScriptedProvider(responses: responses)
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [RecordingExecutor(spec: ToolSpec(name: tool, description: "act", inputSchema: toolSchema([:])))]))
        let events = await collect(loop.run(system: "", messages: [.user([.text("What rate is it running at?")])], context: context ?? self.context))
        return (events.compactMap { if case .textDelta(let text) = $0 { text } else { nil } }.joined(), provider.requests.count, finishReason(events))
    }

    func testGivingUpWithoutLookingIsSentBackOnce() async {
        let givesUp: [ModelEvent] = [.textDelta("It runs at 32 bits, but the rate "), .textDelta("isn’t shown here."), .done(.endTurn)]
        let looks: [ModelEvent] = [.toolCall(ToolCall(id: "1", name: "ui.do", arguments: .object([:]))), .done(.toolUse)]
        let found = await answer([givesUp, looks, [.textDelta("48 kHz."), .done(.endTurn)]])
        XCTAssertEqual(found.shown, "48 kHz.")
        XCTAssertEqual(found.asked, 3)
        let still = await answer([givesUp, [.textDelta("I can’t find it anywhere."), .done(.endTurn)]])
        XCTAssertEqual(still.shown, "I can’t find it anywhere.")
        XCTAssertEqual(still.finish, .completed)
        let nothingToLookWith = await answer([givesUp], tool: "files.read")
        XCTAssertEqual(nothingToLookWith.asked, 1)
        let alone = await answer([givesUp], context: ToolContext(surface: .agent, unattended: true))
        XCTAssertEqual(alone.asked, 1)
    }

    func testAnAnswerIsShownAsSoonAsItIsClearlyOne() async {
        let answered = await answer([[.textDelta("It runs at 48 kHz. "), .textDelta("I can’t hear the difference."), .done(.endTurn)]])
        XCTAssertEqual(answered.shown, "It runs at 48 kHz. I can’t hear the difference.")
        XCTAssertEqual(answered.asked, 1)
        let short = await answer([[.textDelta("Twelve"), .done(.endTurn)]])
        XCTAssertEqual(short.shown, "Twelve")
    }

    func testWhatCountsAsGivingUp() {
        for text in ["I can't tell the current time from this timer screen.", "I’ll check the settings.", "The window is open, but I couldn’t enter the equation.",
                     "Let me look at that first.", "The sample rate isn’t shown in the window."] { XCTAssertTrue(GivingUp.isIn(text), text) }
        for text in ["It’s ten past four in Tokyo.", "The rook can’t move there because the pawn is in the way.", "You can’t undo that once it’s saved.", "Done, the note says call Sam."] {
            XCTAssertFalse(GivingUp.isIn(text), text)
        }
        XCTAssertFalse(GivingUp.isRuledOut("The rate"))
        XCTAssertTrue(GivingUp.isRuledOut("It is 48 kHz. "))
    }

    func testTextModelReceivesNoToolsAndCannotDispatchAnUnexpectedCall() async {
        let call = ToolCall(id: "unexpected", name: "files.write", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [[.toolCall(call), .done(.toolUse)]], capabilities: [.streaming])
        let executor = RecordingExecutor(spec: ToolSpec(name: call.name, description: "write", inputSchema: toolSchema([:])))
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "Perry", messages: [.user([.text("Hello")])], context: context))
        XCTAssertEqual(provider.requests.first?.tools, [])
        XCTAssertEqual(provider.requests.first?.system, "Perry", "AgentLoop must send the assembled prompt unchanged")
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else { return XCTFail("An unavailable tool must fail without effects") }
    }

    func testToolsWithoutVisionKeepTextToolsAndRejectScreenActions() async {
        let read = RecordingExecutor(spec: ToolSpec(name: "files.read", description: "read", inputSchema: toolSchema([:])))
        let screen = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "click", inputSchema: toolSchema([:]), requiredCapabilities: [.tools, .vision]))
        let provider = ScriptedProvider(responses: [
            [.toolCall(ToolCall(id: "read", name: read.spec.name, arguments: .object([:]))), .done(.toolUse)],
            [.toolCall(ToolCall(id: "screen", name: screen.spec.name, arguments: .object([:]))), .done(.toolUse)]
        ])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [read, screen]))
        let events = await collect(loop.run(system: "Perry", messages: [], context: context))
        XCTAssertEqual(provider.requests.first?.tools.map(\.name), [read.spec.name])
        XCTAssertEqual(provider.requests.first?.system, "Perry", "AgentLoop must send the assembled prompt unchanged")
        XCTAssertEqual(read.callCount, 1)
        XCTAssertEqual(screen.callCount, 0)
        guard case .failed = finishReason(events) else { return XCTFail("Screen access must remain gated") }
    }

    func testImageContextNeverReachesTextOnlyModel() async {
        let provider = ScriptedProvider(responses: [[.textDelta("Answer"), .done(.endTurn)]], capabilities: [.streaming])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: []))
        let events = await collect(loop.run(system: "Perry", messages: [.user([.image(data: Data([1]), mimeType: "image/png")])], context: context))
        XCTAssertTrue(provider.requests.isEmpty)
        guard case .failed = finishReason(events) else { return XCTFail("Images require a capable model") }
    }

    func testNativeProviderCannotBypassCapabilityGate() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.write", description: "write", inputSchema: toolSchema([:])))
        let loop = AgentLoop(provider: UnexpectedNativeCallProvider(), host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "Perry", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else { return XCTFail("Native calls must use the same gate") }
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

    func testContextBudgetIncludesUnicodeToolsAndToolResults() async {
        let call = ToolCall(id: "read", name: "files.read", arguments: .object([:]))
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.read", description: "Read fixture", inputSchema: toolSchema([:])))
        executor.body = { .text($0.id, String(repeating: "🪴", count: 2000)) }
        let provider = ScriptedProvider(responses: [
            [.toolCall(call), .done(.toolUse)], [.textDelta("Must not dispatch"), .done(.endTurn)]
        ], capacity: 4096)
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "Read", messages: [.user([.text("Read the fixture")])], context: context))
        guard case .providerError = finishReason(events) else { return XCTFail("Expected context failure") }
        XCTAssertEqual(provider.requests.count, 1)
        XCTAssertEqual(provider.requests.first?.maxOutputTokens, 1024)
        XCTAssertEqual(executor.callCount, 1)

        let oversized = RecordingExecutor(spec: ToolSpec(name: "files.read", description: String(repeating: "x", count: 8000), inputSchema: toolSchema([:])))
        let unused = ScriptedProvider(responses: [[.done(.endTurn)]], capacity: 4096)
        let second = AgentLoop(provider: unused, host: PerryToolHost(executors: [oversized]))
        let rejected = await collect(second.run(system: "Read", messages: [], context: context))
        guard case .providerError = finishReason(rejected) else { return XCTFail("Tool schemas must count toward capacity") }
        XCTAssertTrue(unused.requests.isEmpty)
        XCTAssertEqual(oversized.callCount, 0)
    }

    func testTextOnlyTurn() async {
        let (loop, provider, _, _) = makeLoop([[.textDelta("Hello"), .textDelta(" there"), .done(.endTurn)]])
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual(provider.requests.count, 1)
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

    func testTextAfterAToolCallStartsANewParagraph() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let (loop, _, _, _) = makeLoop([
            [.textDelta("Clicking."), .toolCall(call), .done(.toolUse)],
            [.textDelta("Done."), .done(.endTurn)],
        ])
        let events = await collect(loop.run(system: "s", messages: [.user([.text("go")])], context: context))
        let shown = events.compactMap { if case .textDelta(let d) = $0 { return d }; return nil }.joined()
        XCTAssertEqual(shown, "Clicking.\n\nDone.")
    }

    func testSteerInjectedAtBoundary() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [
            [.toolCall(call), .done(.toolUse)],
            [.textDelta("ok"), .done(.endTurn)],
        ])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        executor.body = { call in
            try? await Task.sleep(nanoseconds: 80_000_000)
            return .text(call.id, "ok")
        }
        let host = PerryToolHost(executors: [executor])
        let loop = AgentLoop(provider: provider, host: host)
        let stream = loop.run(system: "s", messages: [], context: context)
        let task = Task { await collect(stream) }
        try? await Task.sleep(nanoseconds: 20_000_000)
        await loop.steer("also add pricing")
        let events = await task.value
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertTrue(provider.requests[1].messages.contains(.user([.text("also add pricing")])))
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

    func testLoopCreatedPausedRunsNoToolUntilResumed() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [
            [.toolCall(call), .done(.toolUse)],
            [.textDelta("Done"), .done(.endTurn)]
        ])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let host = PerryToolHost(executors: [executor])
        let loop = AgentLoop(provider: provider, host: host, paused: true)
        let task = Task { await collect(loop.run(system: "s", messages: [], context: context)) }
        try? await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertEqual(executor.callCount, 0)
        await loop.resume()
        let events = await task.value
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual(executor.callCount, 1)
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

    func testInterruptWakesALoopCreatedPaused() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [[.toolCall(call), .done(.toolUse)]])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]), paused: true)
        let task = Task { await collect(loop.run(system: "s", messages: [], context: context)) }
        try? await Task.sleep(nanoseconds: 50_000_000)
        await loop.interrupt()
        let events = await task.value
        XCTAssertEqual(finishReason(events), .interrupted)
        XCTAssertEqual(executor.callCount, 0)
    }

    func testSteerDuringTheFinalAnswerStartsAnotherTurn() async {
        let provider = GatedProvider()
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: []))
        var events: [AgentLoopEvent] = []
        var steered = false
        for await event in loop.run(system: "s", messages: [], context: context) {
            events.append(event)
            if !steered, case .textDelta = event {
                steered = true
                await loop.steer("also add pricing")
                provider.open()
            }
        }
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual(provider.requests.count, 2)
        XCTAssertEqual(provider.requests[1].messages, [
            .assistant(text: "First answer", toolCalls: []),
            .user([.text("also add pricing")])
        ])
    }

    func testContextWindowIsReadOncePerRun() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [
            [.toolCall(call), .done(.toolUse)],
            [.toolCall(call), .done(.toolUse)],
            [.textDelta("Done"), .done(.endTurn)]
        ], capacity: 100_000)
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .completed)
        XCTAssertEqual(provider.requests.count, 3)
        XCTAssertEqual(provider.capacityReads, 1)
    }

    func testInterruptWhilePausedFinishesInterrupted() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let provider = ScriptedProvider(responses: [
            [.toolCall(call), .toolCall(call), .done(.toolUse)],
            [.textDelta("Done"), .done(.endTurn)]
        ])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let toolsRunning = expectation(description: "tool calls in flight")
        let lock = NSLock()
        var gates: [CheckedContinuation<Void, Never>] = []
        var gateOpen = false
        executor.body = { call in
            toolsRunning.fulfill()
            await withCheckedContinuation { gate in
                lock.withLock {
                    if gateOpen { gate.resume() } else { gates.append(gate) }
                }
            }
            return .text(call.id, "ok")
        }
        let host = PerryToolHost(executors: [executor])
        let loop = AgentLoop(provider: provider, host: host)
        let task = Task { await collect(loop.run(system: "s", messages: [], context: context)) }
        await fulfillment(of: [toolsRunning])
        await loop.pause()
        await loop.interrupt()
        lock.withLock {
            gateOpen = true
            gates.forEach { $0.resume() }
            gates.removeAll()
        }
        let events = await task.value
        XCTAssertEqual(finishReason(events), .interrupted)
    }

    func testOnlyTheNewestPictureAndTheLastTwoViewsAreKept() {
        let screen = ModelContentPart.image(data: Data([1]), mimeType: "image/jpeg")
        let elements = String(repeating: "{\"id\":\"e1\"}", count: 100)
        let messages: [ModelMessage] = [
            .user([.text("goal")]),
            .assistant(text: "", toolCalls: ["a", "read", "b", "c"].map {
                ToolCall(id: $0, name: $0 == "read" ? "document.read" : $0 == "b" ? "more" : "screen.observe",
                         arguments: .object($0 == "b" ? ["tool": .string("screen.desktop")] : [:]))
            }),
            .toolResult(callID: "a", content: [.text(elements), screen], isError: false),
            .toolResult(callID: "read", content: [.text(elements), screen], isError: false),
            .toolResult(callID: "b", content: [.text(elements), screen], isError: false),
            .toolResult(callID: "c", content: [.text(elements), screen], isError: false),
        ]
        var trimmed = messages
        AgentLoop.trimStaleObservations(&trimmed)
        guard case .toolResult(_, let oldest, _) = trimmed[2], case .text(let note) = oldest.first else { return XCTFail() }
        XCTAssertEqual(oldest.count, 1)
        XCTAssertLessThan(note.count, 500)
        XCTAssertTrue(note.contains("stale"))
        XCTAssertEqual(trimmed[3], messages[3])
        XCTAssertEqual(trimmed[4], .toolResult(callID: "b", content: [.text(elements)], isError: false))
        XCTAssertEqual(trimmed[5], messages[5])
        let once = trimmed
        AgentLoop.trimStaleObservations(&trimmed)
        XCTAssertEqual(trimmed, once)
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

    func testFabricatedCallSyntaxFailsEvenWithoutToolCapability() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.list", description: "list", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(
            responses: [[.textDelta("files.list(\"/tmp\") — 5 files"), .done(.endTurn)]],
            capabilities: [.streaming]
        )
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        guard case .failed = finishReason(events) else {
            return XCTFail("A fabricated call must fail even when no tools were offered")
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

    func testFabricatedDenialClaimFailsInsteadOfCompleting() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.write", description: "write", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("Action not completed: The file creation action was not approved."), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("A fabricated approval-denial claim must not record as completed")
        }
    }

    func testCapitalizedParenlessToolLineFailsInsteadOfCompleting() async {
        let fabricated = """
            Files.list files.list drill-alpha.txt drill-beta.txt

            Files.create drill-alpha.txt
            Files.create drill-beta.txt

            Each file now contains the word perry.
            """
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.create", description: "create", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta(fabricated), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("Capitalized paren-less tool lines must not record as completed")
        }
    }

    func testBulletedFakeToolLinesFailInsteadOfCompleting() async {
        let fabricated = """
            Plan:
            - files.create("a.txt")
            - files.create("b.txt")
            Done — both files were created.
            """
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.create", description: "create", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta(fabricated), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("Bulleted fake tool lines must not record as completed")
        }
    }

    func testMidSentenceToolMentionStillCompletes() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.create", description: "create", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("I cannot do that here — normally the files.create tool would do it."), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .completed)
    }

    func testFakeListingWithReversedClaimFailsInsteadOfCompleting() async {
        let fabricated = """
            /Users/x/Library/Application Support/Perry/workspace:
              drill-alpha.txt: "perry"
              drill-beta.txt: "perry"
              drill-gamma.txt: "perry"

            Files created as requested.
            """
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.create", description: "create", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta(fabricated), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("A fake listing plus reversed-order claim must not record as completed")
        }
    }

    func testPostconditionStateClaimFailsInsteadOfCompleting() async {
        let fabricated = "Done.\n\nEach file now contains the word perry."
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.create", description: "create", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta(fabricated), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("A postcondition state claim must not record as completed")
        }
    }

    func testBracketedToolLabelsAndMidlineCallsFailInsteadOfCompleting() async {
        let fabricated = """
            [Files.list]
            list = files.list("/tmp/workspace")

            [UI.action]
            action = files.create("a.txt", content = "perry")

            The three files were created.
            """
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.create", description: "create", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta(fabricated), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 0)
        guard case .failed = finishReason(events) else {
            return XCTFail("Bracketed tool labels and mid-line call syntax must not record as completed")
        }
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

    func testAttendedAwaitingApprovalStillCompletes() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.write", description: "write", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("The change is ready and awaiting your approval."), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .completed)
    }

    func testUnattendedQuestionTurnFailsInsteadOfParking() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.write", description: "write", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("Please confirm the following action: Create drill.txt. Do you want to proceed?"), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: ToolContext(surface: .agent, unattended: true)))
        guard case .failed = finishReason(events) else {
            return XCTFail("An unanswerable question on an unattended turn must fail")
        }
    }

    func testAttendedQuestionTurnStillCompletes() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.write", description: "write", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("Which folder should I use?"), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .completed)
    }

    func testPlainAnswerWithoutActionClaimsStillCompletes() async {
        let executor = RecordingExecutor(spec: ToolSpec(name: "files.list", description: "list", inputSchema: toolSchema([:])))
        let provider = ScriptedProvider(responses: [[.textDelta("The workspace listing is empty — nothing was found."), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(finishReason(events), .completed)
    }

    func testToolNameMentionAfterRealCallsStillCompletes() async {
        let call = ToolCall(id: "t1", name: "ui.click", arguments: .object([:]))
        let (loop, _, _, executor) = makeLoop([
            [.toolCall(call), .done(.toolUse)],
            [.textDelta("ui.click ran fine."), .done(.endTurn)],
        ])
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        XCTAssertEqual(executor.callCount, 1)
        XCTAssertEqual(finishReason(events), .completed)
    }

    func testProviderErrorFinishesCleanly() async {
        final class Failing: ModelProvider, @unchecked Sendable {
            let id: ProviderID = "failing"; let displayName = "F"; let capabilities: ModelCapabilities = []
            func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
                AsyncThrowingStream { $0.finish(throwing: ModelProviderError(kind: .network, provider: "failing", message: "offline")) }
            }
            func warm() async {}
        }
        let loop = AgentLoop(provider: Failing(), host: PerryToolHost(executors: []))
        let events = await collect(loop.run(system: "s", messages: [], context: context))
        guard case .providerError = finishReason(events) else {
            return XCTFail("expected providerError, got \(String(describing: finishReason(events)))")
        }
    }
}

private struct UnexpectedNativeCallProvider: ModelProvider {
    let executesTools = true
    let id: ProviderID = "native-test"
    let displayName = "Native test"
    let capabilities: ModelCapabilities = [.streaming]
    func warm() async {}
    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { $0.finish() }
    }
    func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
        BrainHTTP.eventStream { continuation in
            _ = try await executeTool(ToolCall(id: "unexpected", name: "files.write", arguments: .object([:])))
            continuation.yield(.done(.endTurn))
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

    func testSteerCancelsTheModelCallInFlightAndDropsItsToolCall() async {
        let provider = HangingProvider(first: [.textDelta("Clicking"), .toolCall(ToolCall(id: "stale", name: "ui.click", arguments: .object([:])))])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: [], context: context) {
            events.append(event)
            if case .textDelta("Clicking") = event { await loop.steer("use column C") }
        }

        XCTAssertEqual(executor.callCount, 0)
        XCTAssertEqual(events.last, .finished(.completed))
        XCTAssertTrue(provider.firstCallCancelled)
        XCTAssertEqual(provider.requests[1].messages, [
            .assistant(text: "Clicking", toolCalls: []),
            .user([.text("use column C")]),
        ])
    }

    func testSteerDuringAPreparedCallReplansWithItsFailureInView() async {
        let provider = ScriptedProvider(responses: [[.textDelta("Done"), .done(.endTurn)]])
        let executor = RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:])))
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        executor.body = { call in
            await loop.steer("no, that one")
            return .text(call.id, "stopped", isError: true)
        }
        let prepared = (call: ToolCall(id: "p", name: "ui.click", arguments: .object([:])), receipt: "Clicked A.")
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: [], context: context, prepared: prepared) { events.append(event) }

        XCTAssertEqual(executor.callCount, 1)
        XCTAssertEqual(events.last, .finished(.completed))
        XCTAssertEqual(provider.requests.first?.messages, [
            .assistant(text: "", toolCalls: [prepared.call]),
            .toolResult(callID: "p", content: [.text("stopped")], isError: true),
            .user([.text("no, that one")]),
        ])
    }

    private func twoClicks() -> (ScriptedProvider, RecordingExecutor) {
        func click(_ id: String) -> [ModelEvent] { [.toolCall(ToolCall(id: id, name: "ui.click", arguments: .object([:]))), .done(.toolUse)] }
        return (ScriptedProvider(responses: [click("1"), click("2"), [.textDelta("Looked again."), .done(.endTurn)]]),
                RecordingExecutor(spec: ToolSpec(name: "ui.click", description: "c", inputSchema: toolSchema([:]))))
    }

    func testAProvenLaterActionEndsTheTaskWithoutAnotherModelCall() async {
        let (provider, executor) = twoClicks()
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: [], context: context, receipt: { call, _, isFirst in
            XCTAssertEqual(isFirst, call.id == "1")
            return call.id == "2" ? "Opened Sound." : nil
        }) { events.append(event) }
        XCTAssertEqual(provider.requests.count, 2)
        XCTAssertEqual(executor.callCount, 2)
        XCTAssertEqual(events.last, .finished(.completed))
        XCTAssertTrue(events.contains { if case .textDelta(let text) = $0 { text.contains("Opened Sound.") } else { false } })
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

    func testASteerWhileALaterActionIsBeingProvenKeepsTheTaskOpen() async {
        let (provider, executor) = twoClicks()
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [executor]))
        for await _ in loop.run(system: "s", messages: [], context: context, receipt: { call, _, _ in
            guard call.id == "2" else { return nil }
            await loop.steer("and mute it")
            return "Opened Sound."
        }) {}
        XCTAssertEqual(provider.requests.count, 3)
    }

    func testSteerWaitingBeforeTheRunIsInTheFirstRequest() async {
        let provider = ScriptedProvider(responses: [[.textDelta("ok"), .done(.endTurn)]])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: []), steers: ["use column C"])
        for await _ in loop.run(system: "s", messages: [], context: context) {}
        XCTAssertEqual(provider.requests.first?.messages, [.user([.text("use column C")])])
    }
}

private final class HangingProvider: ModelProvider, @unchecked Sendable {
    let id: ProviderID = "hanging"
    let displayName = "Hanging"
    let capabilities: ModelCapabilities = [.tools, .streaming]
    private let lock = NSLock()
    private let first: [ModelEvent]
    private var sent: [ModelRequest] = []
    private var cancelled = false

    init(first: [ModelEvent]) { self.first = first }

    var requests: [ModelRequest] { lock.withLock { sent } }
    var firstCallCancelled: Bool { lock.withLock { cancelled } }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let isFirst = lock.withLock { () -> Bool in
            sent.append(request)
            return sent.count == 1
        }
        return AsyncThrowingStream { continuation in
            guard isFirst else {
                continuation.yield(.done(.endTurn))
                continuation.finish()
                return
            }
            continuation.onTermination = { [weak self] termination in
                if case .cancelled = termination { self?.lock.withLock { self?.cancelled = true } }
            }
            for event in first { continuation.yield(event) }
        }
    }

    func warm() async {}
}
