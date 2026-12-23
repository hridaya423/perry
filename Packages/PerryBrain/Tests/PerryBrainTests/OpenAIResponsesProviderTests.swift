import Foundation
@testable import PerryBrain
import XCTest

final class OpenAIResponsesProviderTests: XCTestCase {
    private func provider(_ transport: any HTTPLineStreaming) -> HTTPModelProvider {
        .preset("openai", key: "sk-test", transport: transport)
    }

    func testTruncatedStreamDoesNotInventCompletion() async throws {
        let body = #"data: {"type":"response.output_text.delta","delta":"Partial"}"# + "\n\n"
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

    func testRequestBodyShape() async throws {
        let transport = try FixtureLineStreaming(fixture: "openai-text")
        let events = try await drain(provider(transport).stream(ModelRequest(
            system: "be terse",
            messages: [
                .user([.text("hi"), .image(data: Data([1, 2]), mimeType: "image/png")]),
                .assistant(text: "hello", toolCalls: [ToolCall(id: "c1", name: "get_weather", arguments: .object(["city": .string("Paris")]))]),
                .toolResult(callID: "c1", content: [.text("sunny")], isError: false),
            ],
            tools: [sampleTool],
            tier: .deep,
            maxOutputTokens: 123
        )))
        XCTAssertEqual(stopReason(events), .endTurn)

        let request = try XCTUnwrap(transport.requests.first)
        XCTAssertEqual(request.url?.path, "/v1/responses")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer sk-test")
        let body = try XCTUnwrap(JSONValue(parsing: request.httpBody ?? Data()))
        XCTAssertEqual(body["model"], .string("gpt-5"))
        XCTAssertEqual(body["instructions"], .string("be terse"))
        XCTAssertEqual(body["stream"], .bool(true))
        XCTAssertEqual(body["max_output_tokens"], .number(123))

        let input = try XCTUnwrap(body["input"]?.arrayValue)
        XCTAssertEqual(input.count, 4)
        let userParts = input[0]["content"]?.arrayValue
        XCTAssertEqual(userParts?[0]["type"], .string("input_text"))
        XCTAssertEqual(userParts?[1]["type"], .string("input_image"))
        XCTAssertTrue(userParts?[1]["image_url"]?.stringValue?.hasPrefix("data:image/png;base64,") == true)
        XCTAssertEqual(input[1]["role"], .string("assistant"))
        XCTAssertEqual(input[2]["type"], .string("function_call"))
        XCTAssertEqual(input[2]["call_id"], .string("c1"))
        XCTAssertEqual(input[3]["type"], .string("function_call_output"))
        XCTAssertEqual(input[3]["output"], .string("sunny"))

        let tools = try XCTUnwrap(body["tools"]?.arrayValue)
        XCTAssertEqual(tools[0]["type"], .string("function"))
        XCTAssertEqual(tools[0]["name"], .string("get_weather"))
        XCTAssertNotNil(tools[0]["parameters"])
    }

    func testFragmentedToolCall() async throws {
        let transport = try FixtureLineStreaming(fixture: "openai-toolcall")
        let events = try await drain(provider(transport).stream(sampleRequest(tools: [sampleTool])))
        let calls = toolCalls(events)
        XCTAssertEqual(calls.count, 1)
        XCTAssertEqual(calls[0].id, "call_1")
        XCTAssertEqual(calls[0].name, "get_weather")
        XCTAssertEqual(calls[0].arguments["city"], .string("Paris"))
        XCTAssertEqual(stopReason(events), .toolUse)
    }

    func testMalformedToolArguments() async throws {
        let transport = try FixtureLineStreaming(fixture: "openai-malformed")
        do {
            _ = try await drain(provider(transport).stream(sampleRequest()))
            XCTFail("expected malformed error")
        } catch let error as ModelProviderError {
            XCTAssertEqual(error.kind, .malformed)
        }
    }

    func testPlaintextNonLoopbackRejectedBeforeRequest() async throws {
        let transport = try FixtureLineStreaming(fixture: "openai-text")
        let insecure = HTTPModelProvider.preset("openai", baseURL: URL(string: "http://example.com")!, key: "sk-test", transport: transport)
        do {
            _ = try await drain(insecure.stream(sampleRequest()))
            XCTFail("expected endpoint rejection")
        } catch {}
        XCTAssertTrue(transport.requests.isEmpty)
    }
}
