import Foundation

struct AnthropicWire: WireFormat {
    func path(model: String) -> String { "v1/messages" }

    func authorize(_ request: inout URLRequest, key: String) {
        request.setValue(key, forHTTPHeaderField: "x-api-key")
        request.setValue("2023-06-01", forHTTPHeaderField: "anthropic-version")
    }

    func makeDecoder(provider: ProviderID) -> any WireDecoder {
        EventDecoder(provider: provider)
    }

    func body(for request: ModelRequest, model: String) -> [String: JSONValue] {
        var body: [String: JSONValue] = [
            "model": .string(model),
            "max_tokens": .number(Double(request.maxOutputTokens)),
            "stream": .bool(true),
            "messages": .array(Self.cachingTail(of: request.messages.map(Self.message))),
        ]
        if !request.system.isEmpty {
            // Tools alone are too short for some models to cache.
            body["system"] = .array([Self.withCacheBreakpoint(.object(["type": .string("text"), "text": .string(request.system)]))])
        }
        if !request.tools.isEmpty {
            var tools = request.tools.map { tool in
                JSONValue.object([
                    "name": .string(tool.name),
                    "description": .string(tool.description),
                    "input_schema": tool.inputSchema,
                ])
            }
            tools[tools.count - 1] = Self.withCacheBreakpoint(tools[tools.count - 1])
            body["tools"] = .array(tools)
        }
        return body
    }

    func leastThinking(model: String) -> [[String: JSONValue]] {
        let off: [String: JSONValue] = ["thinking": .object(["type": .string("disabled")])]
        let little: [String: JSONValue] = ["output_config": .object(["effort": .string("low")])]
        return [off.merging(little) { $1 }, little, off]
    }

    private static let ephemeral = JSONValue.object(["type": .string("ephemeral")])

    private static func withCacheBreakpoint(_ block: JSONValue) -> JSONValue {
        guard case .object(var object) = block else { return block }
        object["cache_control"] = ephemeral
        return .object(object)
    }

    /// Marks the end of the conversation so the next step of a tool loop reads it from the prompt cache. The next step
    /// may drop the latest picture, so what the model had already answered is marked too. With the tools' and the
    /// system's breakpoints that makes four, the most a request may have.
    static func cachingTail(of messages: [JSONValue]) -> [JSONValue] {
        var messages = messages
        let answered = messages.lastIndex { $0["role"]?.stringValue == "assistant" }.map { $0 - 1 }
        for index in [answered, messages.indices.last] {
            guard let index, messages.indices.contains(index),
                  case .object(var message) = messages[index],
                  case .array(var content)? = message["content"],
                  let tail = content.last else { continue }
            if case .object(let block) = tail, block["type"]?.stringValue == "text", block["text"]?.stringValue?.isEmpty != false {
                continue
            }
            content[content.count - 1] = withCacheBreakpoint(tail)
            message["content"] = .array(content)
            messages[index] = .object(message)
        }
        return messages
    }

    private static func blocks(_ parts: [ModelContentPart]) -> JSONValue {
        .array(parts.map { part in
            switch part {
            case .text(let text):
                return .object(["type": .string("text"), "text": .string(text)])
            case .image(let data, let mimeType):
                return .object([
                    "type": .string("image"),
                    "source": .object([
                        "type": .string("base64"),
                        "media_type": .string(mimeType),
                        "data": .string(data.base64EncodedString()),
                    ]),
                ])
            }
        })
    }

    static func message(for message: ModelMessage) -> JSONValue {
        switch message {
        case .user(let parts), .context(let parts):
            return .object(["role": .string("user"), "content": blocks(parts)])
        case .assistant(let text, let toolCalls):
            var content: [JSONValue] = []
            if !text.isEmpty {
                content.append(.object(["type": .string("text"), "text": .string(text)]))
            }
            for call in toolCalls {
                content.append(.object([
                    "type": .string("tool_use"),
                    "id": .string(call.id),
                    "name": .string(call.name),
                    "input": call.arguments,
                ]))
            }
            return .object(["role": .string("assistant"), "content": .array(content)])
        case .toolResult(let callID, let content, let isError):
            return .object([
                "role": .string("user"),
                "content": .array([.object([
                    "type": .string("tool_result"),
                    "tool_use_id": .string(callID),
                    "is_error": .bool(isError),
                    "content": blocks(content),
                ])]),
            ])
        }
    }

    private struct EventDecoder: WireDecoder {
        let provider: ProviderID
        var blocks: [Int: (id: String, name: String, json: String)] = [:]
        var inputTokens = 0
        var outputTokens = 0
        var stopReason: ModelStopReason?
        var isComplete = false

        init(provider: ProviderID) { self.provider = provider }

        mutating func consume(_ event: SSEEvent) throws -> [ModelEvent] {
            guard let payload = try? JSONValue(parsing: Data(event.data.utf8)),
                  let type = payload["type"]?.stringValue else { return [] }
            switch type {
            case "message_start":
                if let usage = payload["message"]?["usage"] {
                    inputTokens = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
                        .reduce(0) { $0 + Int(usage[$1]?.doubleValue ?? 0) }
                }
            case "content_block_start":
                if let index = payload["index"]?.doubleValue,
                   let block = payload["content_block"]?.objectValue,
                   block["type"]?.stringValue == "tool_use" {
                    blocks[Int(index)] = (
                        id: block["id"]?.stringValue ?? UUID().uuidString,
                        name: block["name"]?.stringValue ?? "",
                        json: ""
                    )
                }
            case "content_block_delta":
                guard let index = payload["index"]?.doubleValue,
                      let delta = payload["delta"]?.objectValue else { return [] }
                switch delta["type"]?.stringValue {
                case "text_delta":
                    guard let text = delta["text"]?.stringValue else { return [] }
                    return [.textDelta(text)]
                case "input_json_delta":
                    if let partial = delta["partial_json"]?.stringValue {
                        blocks[Int(index)]?.json += partial
                        if let block = blocks[Int(index)], !partial.isEmpty { return [.toolCallPart(id: block.id, name: block.name, json: partial)] }
                    }
                default:
                    break
                }
            case "content_block_stop":
                guard let index = payload["index"]?.doubleValue,
                      let block = blocks.removeValue(forKey: Int(index)) else { return [] }
                guard let arguments = try? JSONValue(parsing: Data((block.json.isEmpty ? "{}" : block.json).utf8)) else {
                    throw ModelProviderError(kind: .malformed, provider: provider, message: "tool_use input was not valid JSON")
                }
                return [.toolCall(ToolCall(id: block.id, name: block.name, arguments: arguments))]
            case "message_delta":
                if let output = payload["usage"]?["output_tokens"]?.doubleValue {
                    outputTokens = Int(output)
                }
                if let reason = payload["delta"]?["stop_reason"]?.stringValue {
                    switch reason {
                    case "end_turn": stopReason = .endTurn
                    case "tool_use": stopReason = .toolUse
                    case "max_tokens": stopReason = .maxTokens
                    default: stopReason = .other(reason)
                    }
                }
            case "message_stop":
                guard let stopReason, blocks.isEmpty else {
                    throw ModelProviderError(kind: .malformed, provider: provider, message: "The response ended without a complete result.")
                }
                isComplete = true
                var events: [ModelEvent] = []
                if inputTokens > 0 || outputTokens > 0 {
                    events.append(.usage(inputTokens: inputTokens, outputTokens: outputTokens))
                }
                events.append(.done(stopReason))
                return events
            case "error":
                let message = payload["error"]?["message"]?.stringValue ?? "stream failed"
                throw ModelProviderError(kind: .malformed, provider: provider, message: message)
            default:
                break
            }
            return []
        }

        mutating func finish() throws -> [ModelEvent] {
            guard isComplete else {
                throw ModelProviderError(kind: .malformed, provider: provider, message: incompleteStreamMessage)
            }
            return []
        }
    }
}
