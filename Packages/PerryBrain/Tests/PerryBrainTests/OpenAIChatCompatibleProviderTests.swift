import Foundation
@testable import PerryBrain
import XCTest

/// Answers at once, except for the requests it is told to sit on or to leave half answered.
private final class StallingTransport: HTTPLineStreaming, @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    private let stalled: Set<Int>, cut: Set<Int>
    var sent: Int { lock.withLock { count } }

    init(stalled: Set<Int>, cut: Set<Int> = []) { (self.stalled, self.cut) = (stalled, cut) }

    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        let number = lock.withLock { count += 1; return count }
        if stalled.contains(number) { try await Task.sleep(for: .seconds(30)) }
        let lines = [#"data: {"choices":[{"delta":{"content":"\#(number)"}}]}"#, "", #"data: {"choices":[{"finish_reason":"stop"}]}"#, "", "data: [DONE]", ""]
        return (HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: nil)!, AsyncThrowingStream { stream in
            guard !cut.contains(number) else { lines.prefix(2).forEach { stream.yield($0) }; return }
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

    func testAnAnswerThatGoesSilentHalfwayFailsInsteadOfHanging() async throws {
        let transport = StallingTransport(stalled: [], cut: [6])
        let provider = HTTPModelProvider(
            wire: .openAIChat, id: .openRouter, displayName: "", baseURL: URL(string: "https://silent.example/api")!, apiKeyProvider: { "test" },
            models: ProviderPreset.preset(id: "openrouter")!.suggested!, transport: transport, leastSilence: .milliseconds(200)
        )
        let request = ModelRequest(system: "", messages: [.user([.text("Hi")])], tier: .fast)
        for _ in 1...5 { for try await _ in provider.stream(request) {} }
        let answer = Task { for try await _ in provider.stream(request) {} }
        let limit = Task { try await Task.sleep(for: .seconds(1)); answer.cancel() }
        defer { limit.cancel() }
        do { try await answer.value; XCTFail("it was never finished") } catch { XCTAssertEqual((error as? ModelProviderError)?.kind, .network) }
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
}

private extension ModelEvent {
    var kind: String {
        switch self {
        case .textDelta: "text"
        case .toolCallPart: "part"
        case .toolCallDropped: "dropped"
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
