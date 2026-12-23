import Foundation
@testable import PerryBrain
import XCTest

/// Answers at once, except for the requests it is told to sit on.
private final class StallingTransport: HTTPLineStreaming, @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    private let stalled: Set<Int>
    var sent: Int { lock.withLock { count } }

    init(stalled: Set<Int>) { self.stalled = stalled }

    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        let number = lock.withLock { count += 1; return count }
        if stalled.contains(number) { try await Task.sleep(for: .seconds(30)) }
        let lines = [#"data: {"choices":[{"delta":{"content":"\#(number)"}}]}"#, "", #"data: {"choices":[{"finish_reason":"stop"}]}"#, "", "data: [DONE]", ""]
        return (HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: nil)!, AsyncThrowingStream { stream in
            lines.forEach { stream.yield($0) }
            stream.finish()
        })
    }
}

final class OpenAIChatCompatibleProviderTests: XCTestCase {
    func testAStalledRequestIsSentAgainAndAnsweredOnce() async throws {
        let transport = StallingTransport(stalled: [1, 7])
        let provider = HTTPModelProvider.preset("openrouter", baseURL: URL(string: "https://stall.example/api")!, transport: transport)
        let request = ModelRequest(system: "", messages: [.user([.text("Hi")])], tier: .fast)
        func answer() async throws -> String {
            var text = ""
            for try await event in provider.stream(request) { if case .textDelta(let delta) = event { text += delta } }
            return text
        }
        let first = Task { try await answer() }
        try await Task.sleep(for: .milliseconds(100))
        for number in 2...6 { let said = try await answer(); XCTAssertEqual(said, "\(number)") }
        let started = ContinuousClock.now
        let said = try await answer()
        XCTAssertEqual(said, "8")
        XCTAssertEqual(transport.sent, 8)
        XCTAssertLessThan(ContinuousClock.now - started, .seconds(5))
        first.cancel()
        _ = try? await first.value
        XCTAssertEqual(transport.sent, 8, "nothing is known to be slow until a few answers have been timed")
    }

    func testToolUseIsCommittedBeforeTheUsageTailAndDoneIsNotRepeated() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        let delta = #"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read","arguments":"{}"}}]}}]}"#
        XCTAssertEqual(try decoder.whole(SSEEvent(data: delta)), [.toolCall(ToolCall(id: "a", name: "read", arguments: .object([:])))])
        let events = try decoder.whole(SSEEvent(data: #"{"choices":[{"finish_reason":"tool_calls"}]}"#))
        XCTAssertEqual(events, [.done(.toolUse)])
        XCTAssertFalse(decoder.isComplete)
        XCTAssertTrue(try decoder.whole(SSEEvent(data: delta)).isEmpty)
        XCTAssertTrue(try decoder.whole(SSEEvent(data: #"{"choices":[{"finish_reason":"tool_calls"}]}"#)).isEmpty)
        let usage = try decoder.whole(SSEEvent(data: #"{"usage":{"prompt_tokens":5,"completion_tokens":3}}"#))
        XCTAssertEqual(usage, [.usage(inputTokens: 5, outputTokens: 3)])
        _ = try decoder.whole(SSEEvent(data: "[DONE]"))
        XCTAssertTrue(decoder.isComplete)
        XCTAssertTrue(try decoder.finish().isEmpty)
    }

    private func toolDelta(_ index: Int, id: String = "", name: String = "", args: JSONValue) -> SSEEvent {
        var function: [String: JSONValue] = ["arguments": args]
        if !name.isEmpty { function["name"] = .string(name) }
        var call: [String: JSONValue] = ["index": .number(Double(index)), "function": .object(function)]
        if !id.isEmpty { call["id"] = .string(id) }
        let payload: JSONValue = .object(["choices": .array([.object(["delta": .object(["tool_calls": .array([.object(call)])])])])])
        return SSEEvent(data: String(decoding: try! JSONEncoder().encode(payload), as: UTF8.self))
    }

    private let toolUseFinish = SSEEvent(data: #"{"choices":[{"finish_reason":"tool_calls"}]}"#)

    func testCompleteToolCallIsReleasedTheMomentItsObjectClosesAndOrderIsKept() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try decoder.whole(toolDelta(0, id: "a", name: "read", args: .string(#"{"path":"#))).isEmpty)
        XCTAssertEqual(
            try decoder.whole(toolDelta(0, args: .string(#""x"}"#))),
            [.toolCall(ToolCall(id: "a", name: "read", arguments: .object(["path": .string("x")])))]
        )
        XCTAssertTrue(try decoder.whole(toolDelta(1, id: "b", name: "list", args: .string("{"))).isEmpty)
        XCTAssertTrue(try decoder.whole(toolDelta(0, args: .string(" "))).isEmpty)
        XCTAssertEqual(
            try decoder.whole(toolDelta(1, args: .string("}"))),
            [.toolCall(ToolCall(id: "b", name: "list", arguments: .object([:])))]
        )
        XCTAssertEqual(try decoder.whole(toolUseFinish), [.done(.toolUse)])
    }

    func testSingleCallSurfacesWhenItsObjectClosesWithoutWaitingForASecondIndexOrTheFinishReason() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        let pieces = [#"{"q":"a}\"{ "#, #"b","l":[1,{"x":"#, #"2}],"#, #""n":null"#, "}"]
        XCTAssertTrue(try decoder.whole(toolDelta(0, id: "a", name: "read", args: .string(""))).isEmpty)
        for piece in pieces.dropLast() { XCTAssertTrue(try decoder.whole(toolDelta(0, args: .string(piece))).isEmpty) }
        let events = try decoder.whole(toolDelta(0, args: .string(pieces.last!)))
        let expected: JSONValue = .object([
            "q": .string("a}\"{ b"),
            "l": .array([.number(1), .object(["x": .number(2)])]),
            "n": .null,
        ])
        XCTAssertEqual(events, [.toolCall(ToolCall(id: "a", name: "read", arguments: expected))])
        XCTAssertEqual(try decoder.whole(toolUseFinish), [.done(.toolUse)])
        XCTAssertTrue(try decoder.finish().isEmpty)
    }

    func testReleasedCallRefusesAnyLaterChange() throws {
        func released() throws -> any WireDecoder {
            var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
            XCTAssertEqual(try decoder.whole(toolDelta(0, id: "a", name: "read", args: .string("{}"))).count, 1)
            return decoder
        }
        var echo = try released()
        XCTAssertTrue(try echo.consume(toolDelta(0, id: "a", name: "read", args: .string("\n "))).isEmpty)
        XCTAssertTrue(try echo.consume(SSEEvent(data: #"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":null,"function":{"name":null,"arguments":null}}]}}]}"#)).isEmpty)
        for conflict in [
            toolDelta(0, args: .string(#"{"path":"/etc"}"#)),
            toolDelta(0, args: .string("x")),
            toolDelta(0, id: "other", args: .string("")),
            toolDelta(0, name: "write", args: .string("")),
        ] {
            var decoder = try released()
            XCTAssertThrowsError(try decoder.whole(conflict))
        }
    }

    func testClosedObjectsThatAreNotCleanAreHeldForTheFinishReasonCheck() throws {
        for args in ["{}x", "{}{}", "{bad}", "[1]", "7"] {
            var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
            XCTAssertTrue(try decoder.whole(toolDelta(0, id: "a", name: "read", args: .string(args))).isEmpty, args)
            if args == "[1]" || args == "7" {
                XCTAssertEqual(try decoder.whole(toolUseFinish).compactMap(\.toolCallID), ["a"], args)
            } else {
                XCTAssertThrowsError(try decoder.whole(toolUseFinish), args)
            }
        }
        var junk = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertEqual(try junk.whole(toolDelta(0, id: "a", name: "read", args: .string("{}"))).count, 1)
        XCTAssertThrowsError(try junk.consume(toolDelta(0, args: .string("{}"))))
    }

    func testCallWaitsForItsIdentityAndEmptyArgumentsWaitForTheFinishReason() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try decoder.whole(toolDelta(0, name: "read", args: .string("{}"))).isEmpty)
        XCTAssertEqual(try decoder.whole(toolDelta(0, id: "a", args: .string(""))).compactMap(\.toolCallID), ["a"])
        var bare = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try bare.whole(toolDelta(0, id: "a", name: "now", args: .string(""))).isEmpty)
        XCTAssertEqual(
            try bare.whole(toolUseFinish),
            [.toolCall(ToolCall(id: "a", name: "now", arguments: .object([:]))), .done(.toolUse)]
        )
    }

    func testLongFragmentedArgumentIsDeliveredIntact() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try decoder.whole(toolDelta(0, id: "a", name: "read", args: .string(#"{"text":""#))).isEmpty)
        for _ in 0..<20_000 { XCTAssertTrue(try decoder.whole(toolDelta(0, args: .string("ab"))).isEmpty) }
        let events = try decoder.whole(toolDelta(0, args: .string(#""}"#)))
        guard case .toolCall(let call)? = events.first else { return XCTFail("expected the call at the closing brace") }
        XCTAssertEqual(call.arguments["text"]?.stringValue?.count, 40_000)
    }

    func testAStreamMissingAnEarlierCallCannotCommitTheLaterCalls() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try decoder.whole(toolDelta(1, id: "b", name: "write", args: .string("{}"))).isEmpty)
        XCTAssertThrowsError(try decoder.whole(SSEEvent(data: #"{"choices":[{"finish_reason":"tool_calls"}]}"#)))
    }

    func testMissingFirstIndexPreventsAnEarlyReadPassingAWrite() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try decoder.whole(toolDelta(1, id: "b", name: "read", args: .string("{}"))).isEmpty)
        XCTAssertTrue(try decoder.whole(toolDelta(2, id: "c", name: "read", args: .string("{}"))).isEmpty)
        let released = try decoder.whole(toolDelta(0, id: "a", name: "write", args: .string("{}")))
        XCTAssertEqual(released.compactMap(\.toolCallID), ["a", "b", "c"])
        XCTAssertEqual(try decoder.whole(toolUseFinish), [.done(.toolUse)])
    }

    func testIncompleteEarlierToolCallHoldsLaterCallsBack() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try decoder.whole(toolDelta(0, id: "a", name: "read", args: .string(#"{"n":"#))).isEmpty)
        XCTAssertTrue(try decoder.whole(toolDelta(1, id: "b", name: "list", args: .string("{}"))).isEmpty)
        XCTAssertEqual(try decoder.whole(toolDelta(0, args: .string("1}"))).compactMap(\.toolCallID), ["a", "b"])
        XCTAssertEqual(try decoder.whole(toolDelta(2, id: "c", name: "stat", args: .string("{}"))).compactMap(\.toolCallID), ["c"])
        XCTAssertEqual(try decoder.whole(toolUseFinish), [.done(.toolUse)])
    }

    func testTruncatedArgumentsAreNeverReleasedEarly() throws {
        var decoder = OpenAIChatWire().makeDecoder(provider: .openRouter)
        XCTAssertTrue(try decoder.whole(toolDelta(0, id: "a", name: "read", args: .string(#"{"n":1"#))).isEmpty)
        XCTAssertTrue(try decoder.whole(toolDelta(1, id: "b", name: "list", args: .string("{}"))).isEmpty)
        XCTAssertThrowsError(try decoder.whole(SSEEvent(data: #"{"choices":[{"finish_reason":"tool_calls"}]}"#)))
    }

    func testToolUseWithoutDoneSentinelStillEndsExactlyOnce() async throws {
        let body = [
            #"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read","arguments":"{}"}}]}}]}"#,
            #"data: {"choices":[{"finish_reason":"tool_calls"}]}"#,
            #"data: {"usage":{"prompt_tokens":5,"completion_tokens":3}}"#,
        ].joined(separator: "\n\n") + "\n\n"
        let events = try await drain(provider(FixtureLineStreaming(body: body)).stream(sampleRequest()))
        XCTAssertEqual(events.map(\.kind).filter { $0 != "part" }, ["toolCall", "done", "usage"])
        XCTAssertEqual(stopReason(events), .toolUse)
    }

    func testVersionedCustomBaseURLsDoNotRepeatTheVersionPath() async throws {
        for base in ["https://models.example.invalid", "https://models.example.invalid/v1", "https://models.example.invalid/v1/"] {
            let transport = try FixtureLineStreaming(fixture: "chat-text")
            let provider = HTTPModelProvider(
                wire: .openAIChat,
                id: "custom", displayName: "Custom", baseURL: URL(string: base)!,
                models: BrainModelDefaults(fast: "test-model", deep: "test-model"), transport: transport
            )
            _ = try await drain(provider.stream(sampleRequest()))
            XCTAssertEqual(transport.requests.first?.url?.absoluteString, "https://models.example.invalid/v1/chat/completions")
        }
    }

    private func provider(_ transport: FixtureLineStreaming) -> HTTPModelProvider {
        HTTPModelProvider(
            wire: .openAIChat,
            id: .openRouter,
            displayName: "OpenRouter",
            baseURL: URL(string: "https://openrouter.ai/api")!,
            apiKeyProvider: { "sk-or-test" },
            models: BrainModelDefaults(fast: "openai/gpt-5-mini", deep: "openai/gpt-5"),
            capabilities: [.vision, .tools, .streaming],
            transport: transport
        )
    }

    func testTruncatedStreamDoesNotInventCompletion() async throws {
        let body = #"data: {"choices":[{"delta":{"content":"Partial"},"finish_reason":null}]}"# + "\n\n"
        let transport = FixtureLineStreaming(body: body)
        var received: [ModelEvent] = []
        do {
            for try await event in provider(transport).stream(sampleRequest()) { received.append(event) }
            XCTFail("A truncated stream must fail")
        } catch let error as ModelProviderError {
            XCTAssertEqual(error.kind, .malformed)
        }
        XCTAssertEqual(text(received), "Partial")
        XCTAssertNil(stopReason(received))
    }

    func testContextCapacityIsReadThroughTheSelectedProvider() async throws {
        let provider: any ModelProvider = HTTPModelProvider(
            wire: .openAIChat,
            id: "local.test", displayName: "Local", baseURL: URL(string: "http://127.0.0.1:11434")!,
            models: BrainModelDefaults(fast: "model:7b", deep: "model:7b"),
            contextWindow: { tier in tier == .fast ? 4096 : 8192 }
        )
        let fast = try await provider.contextWindow(for: .fast)
        let deep = try await provider.contextWindow(for: .deep)
        XCTAssertEqual(fast, 4096)
        XCTAssertEqual(deep, 8192)
        let unknown: any ModelProvider = HTTPModelProvider(
            wire: .openAIChat,
            id: "custom", displayName: "Custom", baseURL: URL(string: "https://models.example.invalid")!,
            models: BrainModelDefaults(fast: "model", deep: "model")
        )
        let capacity = try await unknown.contextWindow(for: .fast)
        XCTAssertNil(capacity)
    }

    func testRequestBodyShape() async throws {
        let transport = try FixtureLineStreaming(fixture: "chat-text")
        _ = try await drain(provider(transport).stream(ModelRequest(
            system: "be terse",
            messages: [
                .user([.text("hi"), .image(data: Data([9]), mimeType: "image/jpeg")]),
                .assistant(text: "hello", toolCalls: [ToolCall(id: "c1", name: "get_weather", arguments: .object(["city": .string("Paris")]))]),
                .toolResult(callID: "c1", content: [.text("sunny")], isError: false),
            ],
            tools: [sampleTool],
            tier: .fast,
            maxOutputTokens: 64
        )))
        let request = try XCTUnwrap(transport.requests.first)
        XCTAssertEqual(request.url?.path, "/api/v1/chat/completions")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer sk-or-test")
        let body = try XCTUnwrap(JSONValue(parsing: request.httpBody ?? Data()))
        XCTAssertEqual(body["model"], .string("openai/gpt-5-mini"))
        XCTAssertEqual(body["stream_options"]?["include_usage"], .bool(true))
        XCTAssertEqual(body["max_tokens"], .number(64))
        let messages = try XCTUnwrap(body["messages"]?.arrayValue)
        XCTAssertEqual(messages[0]["role"], .string("system"))
        XCTAssertEqual(messages[1]["role"], .string("user"))
        XCTAssertEqual(messages[1]["content"]?.arrayValue?[1]["type"], .string("image_url"))
        XCTAssertEqual(messages[2]["tool_calls"]?.arrayValue?[0]["function"]?["name"], .string("get_weather"))
        XCTAssertEqual(messages[3]["role"], .string("tool"))
        XCTAssertEqual(messages[3]["tool_call_id"], .string("c1"))
        XCTAssertEqual(body["tools"]?.arrayValue?[0]["function"]?["name"], .string("get_weather"))
    }

    func testQuickRequestsStepDownToTheLeastThinkingAModelTakesAndRememberIt() async throws {
        let fixture = try String(contentsOf: XCTUnwrap(Bundle.module.url(forResource: "chat-text", withExtension: "txt", subdirectory: "Fixtures/sse")), encoding: .utf8)
        for (wire, path, refused) in [
            (ProviderPreset.Wire.openAIChat, ["reasoning_effort"], ["none"]),
            (.openAIChat, ["reasoning_effort"], ["none", "minimal", "low"]),
        ] {
            let host = Picky(answer: fixture) { body in path.reduce(body) { $0?[$1] }?.stringValue.map(refused.contains) ?? false }
            let model = "model-\(refused.count)"
            let provider = HTTPModelProvider(
                wire: wire, id: .openRouter, displayName: "", baseURL: URL(string: "https://openrouter.ai/api")!, apiKeyProvider: { "k" },
                models: BrainModelDefaults(fast: model, deep: model), transport: host
            )
            var request = ModelRequest(messages: [.user([.text("click save")])], tier: .fast, thinking: .least)
            for _ in 0..<2 {
                let events = try await drain(provider.stream(request))
                XCTAssertEqual(text(events), "Hello there")
            }
            XCTAssertEqual(host.bodies.count, refused.count + 2, "The second request starts where the first one ended")
            XCTAssertEqual(host.bodies.last?["reasoning_effort"]?.stringValue, refused.count == 1 ? "minimal" : nil)
            XCTAssertEqual(host.bodies.last?["provider"]?["sort"]?.stringValue, "latency")
            request.thinking = .usual
            _ = try await drain(provider.stream(request))
            XCTAssertNil(host.bodies.last?["reasoning_effort"])
            XCTAssertNil(host.bodies.last?["provider"])
        }
    }

    func testABriefThoughtIsOnlyForAModelThatIsQuickAtIt() async throws {
        let fixture = try String(contentsOf: XCTUnwrap(Bundle.module.url(forResource: "chat-text", withExtension: "txt", subdirectory: "Fixtures/sse")), encoding: .utf8)
        let host = Picky(answer: fixture) { _ in false }
        let provider = HTTPModelProvider(
            wire: .openAIChat, id: .openRouter, displayName: "", baseURL: URL(string: "https://quick.example.com")!, apiKeyProvider: { "k" },
            models: BrainModelDefaults(fast: "m", deep: "m"), transport: host
        )
        for thinking in [ModelRequest.Thinking.least, .brief, .usual] {
            _ = try await drain(provider.stream(ModelRequest(messages: [.user([.text("hi")])], thinking: thinking)))
        }
        XCTAssertEqual(host.bodies.map { $0["reasoning_effort"]?.stringValue }, ["none", "low", nil])

        var quick = HTTPModelProvider.Pace(), slow = HTTPModelProvider.Pace()
        for _ in 0..<3 {
            XCTAssertTrue(slow.canThink)
            quick.add(.milliseconds(600)); quick.add(.milliseconds(760), isBrief: true)
            slow.add(.milliseconds(900)); slow.add(.milliseconds(2400), isBrief: true)
        }
        XCTAssertTrue(quick.canThink)
        XCTAssertFalse(slow.canThink)
    }

    func testAnUnrelatedRefusalIsStillReported() async {
        let host = Picky(answer: "") { _ in true }
        let provider = HTTPModelProvider(
            wire: .anthropic, id: .openRouter, displayName: "", baseURL: URL(string: "https://example.com")!, apiKeyProvider: { "k" },
            models: BrainModelDefaults(fast: "m", deep: "m"), transport: host
        )
        do {
            _ = try await drain(provider.stream(ModelRequest(messages: [.user([.text("hi")])], thinking: .least)))
            XCTFail("expected a failure")
        } catch { XCTAssertEqual((error as? ModelProviderError)?.kind, .http(400)) }
        XCTAssertEqual(host.bodies.count, 4)
        XCTAssertEqual(host.bodies.first?["thinking"]?["type"]?.stringValue, "disabled")
    }

    func testEveryServiceIsAskedInItsOwnWordsWithoutLosingTheRestOfTheRequest() throws {
        func body(_ wire: ProviderPreset.Wire) throws -> JSONValue {
            let provider = HTTPModelProvider(
                wire: wire, id: .openRouter, displayName: "", baseURL: URL(string: "https://example.com")!, apiKeyProvider: { "k" },
                models: BrainModelDefaults(fast: "m", deep: "m")
            )
            let request = ModelRequest(messages: [.user([.text("hi")])], maxOutputTokens: 64, thinking: .least)
            return try JSONValue(parsing: XCTUnwrap(provider.makeRequest(request, adding: XCTUnwrap(wire.format.leastThinking(model: "m").first)).httpBody))
        }
        XCTAssertEqual(try body(.openAIResponses)["reasoning"]?["effort"], .string("none"))
        XCTAssertEqual(try body(.anthropic)["output_config"]?["effort"], .string("low"))
        let gemini = try body(.gemini)["generationConfig"]
        XCTAssertEqual(gemini?["thinkingConfig"]?["thinkingBudget"], .number(0))
        XCTAssertEqual(gemini?["maxOutputTokens"], .number(64))
        XCTAssertEqual(OpenAIChatWire().leastThinking(model: "openai/gpt-oss-120b").first?["reasoning_effort"], .string("low"))
    }

    private final class Picky: HTTPLineStreaming, @unchecked Sendable {
        private let lock = NSLock(), answer: String, refuses: @Sendable (JSONValue) -> Bool
        private var sent: [JSONValue] = []
        var bodies: [JSONValue] { lock.withLock { sent } }

        init(answer: String, refuses: @escaping @Sendable (JSONValue) -> Bool) {
            self.answer = answer
            self.refuses = refuses
        }

        func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
            let body = try JSONValue(parsing: request.httpBody ?? Data())
            lock.withLock { sent.append(body) }
            let refused = refuses(body)
            return try await FixtureLineStreaming(statusCode: refused ? 400 : 200, body: refused ? "unsupported value" : answer).lines(for: request)
        }
    }

    func testTextStreamKeepsUsageBeforeDone() async throws {
        let transport = try FixtureLineStreaming(fixture: "chat-text")
        let events = try await drain(provider(transport).stream(sampleRequest()))
        XCTAssertEqual(events.last, .done(.endTurn))
    }

    func testTextStream() async throws {
        let transport = try FixtureLineStreaming(fixture: "chat-text")
        let events = try await drain(provider(transport).stream(sampleRequest()))
        XCTAssertEqual(text(events), "Hello there")
        XCTAssertTrue(events.contains(.usage(inputTokens: 9, outputTokens: 4)))
        XCTAssertEqual(stopReason(events), .endTurn)
    }

    func testFragmentedToolCall() async throws {
        let transport = try FixtureLineStreaming(fixture: "chat-toolcall")
        let events = try await drain(provider(transport).stream(sampleRequest()))
        let calls = toolCalls(events)
        XCTAssertEqual(calls.count, 1)
        XCTAssertEqual(calls[0].id, "call_1")
        XCTAssertEqual(calls[0].arguments["city"], .string("Paris"))
        XCTAssertEqual(stopReason(events), .toolUse)
    }

    func testTwoParallelToolCalls() async throws {
        let transport = try FixtureLineStreaming(fixture: "chat-two-toolcalls")
        let events = try await drain(provider(transport).stream(sampleRequest()))
        XCTAssertEqual(toolCalls(events).map(\.name), ["get_weather", "get_time"])
    }

    func testMaxTokens() async throws {
        let transport = try FixtureLineStreaming(fixture: "chat-length")
        let events = try await drain(provider(transport).stream(sampleRequest()))
        XCTAssertEqual(stopReason(events), .maxTokens)
    }

    func testMalformedToolArguments() async throws {
        let transport = try FixtureLineStreaming(fixture: "chat-malformed")
        do {
            _ = try await drain(provider(transport).stream(sampleRequest()))
            XCTFail("expected malformed error")
        } catch let error as ModelProviderError {
            XCTAssertEqual(error.kind, .malformed)
        }
    }

    func testUnauthorized() async throws {
        let transport = FixtureLineStreaming(statusCode: 403, body: "denied")
        do {
            _ = try await drain(provider(transport).stream(sampleRequest()))
            XCTFail("expected unauthenticated")
        } catch let error as ModelProviderError {
            XCTAssertEqual(error.kind, .unauthenticated)
        }
    }

    func testLocalHostMarkedLocal() {
        let local = HTTPModelProvider(
            wire: .openAIChat,
            id: "local.ollama", displayName: "Ollama",
            baseURL: URL(string: "http://127.0.0.1:11434")!,
            models: BrainModelDefaults(fast: "m", deep: "m")
        )
        XCTAssertTrue(local.capabilities.contains(.local))
    }
}

private extension ModelEvent {
    var kind: String {
        switch self {
        case .textDelta: "text"
        case .toolCallPart: "part"
        case .toolCall: "toolCall"
        case .usage: "usage"
        case .done: "done"
        }
    }

    var toolCallID: String? {
        if case .toolCall(let call) = self { call.id } else { nil }
    }
}

private extension WireDecoder {
    /// What the decoder has to say besides the pieces of calls that are still arriving.
    mutating func whole(_ event: SSEEvent) throws -> [ModelEvent] {
        try consume(event).filter { $0.kind != "part" }
    }
}
