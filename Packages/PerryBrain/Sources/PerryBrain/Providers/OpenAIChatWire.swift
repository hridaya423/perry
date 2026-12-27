import Foundation

struct OpenAIChatWire: WireFormat {
    var requiresKey: Bool { false }
    var fixedCapabilities: ModelCapabilities? { nil }

    func path(model: String) -> String { "v1/chat/completions" }

    func makeDecoder(provider: ProviderID) -> any WireDecoder {
        EventDecoder(provider: provider)
    }

    func body(for request: ModelRequest, model: String) -> [String: JSONValue] {
        var messages: [JSONValue] = []
        if !request.system.isEmpty {
            messages.append(.object(["role": .string("system"), "content": .string(request.system)]))
        }
        for message in ModelMessage.separatingToolImages(in: ModelMessage.keepingLatestToolImages(in: request.messages)) {
            messages.append(contentsOf: Self.chatMessages(for: message))
        }
        var body: [String: JSONValue] = [
            "model": .string(model),
            "stream": .bool(true),
            "messages": .array(messages),
            "stream_options": .object(["include_usage": .bool(true)]),
            "max_tokens": .number(Double(request.maxOutputTokens)),
        ]
        if !request.tools.isEmpty {
            body["tools"] = .array(request.tools.map { tool in
                .object([
                    "type": .string("function"),
                    "function": .object([
                        "name": .string(tool.name),
                        "description": .string(tool.description),
                        "parameters": tool.inputSchema,
                    ]),
                ])
            })
        }
        return body
    }

    func leastThinking(model: String) -> [[String: JSONValue]] {
        let steady: [String: JSONValue] = ["temperature": .number(0)]
        let efforts = model.lowercased().contains("gpt-oss") ? ["low"] : ["none", "minimal", "low"]
        return efforts.map { steady.merging(["reasoning_effort": .string($0)]) { $1 } } + [steady]
    }

    func shortThinking(model: String) -> [String: JSONValue]? { ["temperature": .number(0), "reasoning_effort": .string("low")] }

    static func chatMessages(for message: ModelMessage) -> [JSONValue] {
        switch message {
        case .user(let parts), .context(let parts):
            return [.object([
                "role": .string("user"),
                "content": .array(parts.map { part in
                    switch part {
                    case .text(let text):
                        return .object(["type": .string("text"), "text": .string(text)])
                    case .image(let data, let mimeType):
                        return .object(["type": .string("image_url"), "image_url": .object(["url": .string(data.dataURL(mimeType: mimeType))])])
                    }
                }),
            ])]
        case .assistant(let text, let toolCalls):
            var object: [String: JSONValue] = ["role": .string("assistant")]
            object["content"] = text.isEmpty ? .null : .string(text)
            if !toolCalls.isEmpty {
                object["tool_calls"] = .array(toolCalls.enumerated().map { index, call in
                    .object([
                        "id": .string(call.id),
                        "index": .number(Double(index)),
                        "type": .string("function"),
                        "function": .object([
                            "name": .string(call.name),
                            "arguments": .string(call.argumentsJSON),
                        ]),
                    ])
                })
            }
            return [.object(object)]
        case .toolResult(let callID, let content, _):
            return [.object([
                "role": .string("tool"),
                "tool_call_id": .string(callID),
                "content": .string(content.joinedText),
            ])]
        }
    }

    /// Incremental scan of one tool call's argument text. Each byte is visited once, so a
    /// long argument object costs O(n) in total no matter how finely the server fragments it.
    private struct ArgumentScan {
        private(set) var started = false
        private(set) var closed = false
        private(set) var rejected = false
        private var depth = 0
        private var inString = false
        private var escaped = false

        /// A single top-level object that closed with nothing but whitespace around it.
        var isCompleteObject: Bool { closed && !rejected }

        mutating func feed(_ chunk: String) {
            for byte in chunk.utf8 {
                let isSpace = byte == 0x20 || byte == 0x09 || byte == 0x0A || byte == 0x0D
                if closed {
                    if !isSpace { rejected = true }
                    continue
                }
                if !started {
                    if isSpace { continue }
                    guard byte == UInt8(ascii: "{") else {
                        rejected = true
                        return
                    }
                    started = true
                    depth = 1
                    continue
                }
                if inString {
                    if escaped { escaped = false } else if byte == UInt8(ascii: "\\") { escaped = true } else if byte == UInt8(ascii: "\"") { inString = false }
                    continue
                }
                switch byte {
                case UInt8(ascii: "\""): inString = true
                case UInt8(ascii: "{"), UInt8(ascii: "["): depth += 1
                case UInt8(ascii: "}"), UInt8(ascii: "]"):
                    depth -= 1
                    if depth == 0 { closed = true }
                default: break
                }
            }
        }
    }

    private struct ToolBuffer {
        var id = ""
        var name = ""
        var arguments = ""
        var scan = ArgumentScan()
        var parseFailed = false

        mutating func apply(id newID: String?, name newName: String?, arguments chunk: String?) {
            if let newID { id = newID }
            if let newName { name = newName }
            if let chunk {
                arguments += chunk
                scan.feed(chunk)
            }
        }
    }

    private struct EventDecoder: WireDecoder {
        let provider: ProviderID
        var toolBuffers: [Int: ToolBuffer] = [:]
        var releasedCalls: [Int: (id: String, name: String)] = [:]
        var nextToolIndex = 0
        var stopReason: ModelStopReason?
        var toolUseDoneEmitted = false
        var isComplete = false

        init(provider: ProviderID) { self.provider = provider }

        mutating func consume(_ event: SSEEvent) throws -> [ModelEvent] {
            if event.data == "[DONE]" {
                isComplete = true
                return []
            }
            guard let payload = try? JSONValue(parsing: Data(event.data.utf8)) else { return [] }
            if let error = payload["error"]?.objectValue {
                throw ModelProviderError(kind: .malformed, provider: provider, message: error["message"]?.stringValue ?? "stream failed")
            }
            var events: [ModelEvent] = []
            if let usage = payload["usage"]?.objectValue,
               let input = usage["prompt_tokens"]?.doubleValue,
               let output = usage["completion_tokens"]?.doubleValue {
                events.append(.usage(inputTokens: Int(input), outputTokens: Int(output)))
            }
            guard !toolUseDoneEmitted, let choice = payload["choices"]?.arrayValue?.first?.objectValue else { return events }
            if let delta = choice["delta"]?.objectValue {
                if let text = delta["content"]?.stringValue {
                    events.append(.textDelta(text))
                }
                for call in delta["tool_calls"]?.arrayValue ?? [] {
                    guard let callObject = call.objectValue, let raw = callObject["index"]?.doubleValue,
                          let index = Int(exactly: raw), index >= 0 else {
                        throw ModelProviderError(kind: .malformed, provider: provider, message: "invalid tool call index")
                    }
                    if index < nextToolIndex {
                        try checkUnchanged(callObject, index: index)
                        continue
                    }
                    let function = callObject["function"]?.objectValue
                    toolBuffers[index, default: ToolBuffer()].apply(
                        id: callObject["id"]?.stringValue,
                        name: function?["name"]?.stringValue,
                        arguments: function?["arguments"]?.stringValue
                    )
                    if let buffer = toolBuffers[index], !buffer.id.isEmpty, !buffer.name.isEmpty, let piece = function?["arguments"]?.stringValue, !piece.isEmpty {
                        events.append(.toolCallPart(id: buffer.id, name: buffer.name, json: piece))
                    }
                    events += releaseCompleted()
                }
            }
            if let finish = choice["finish_reason"]?.stringValue {
                switch finish {
                case "stop": stopReason = .endTurn
                case "tool_calls":
                    stopReason = .toolUse
                    events += try flushTools()
                    events.append(.done(.toolUse))
                    toolUseDoneEmitted = true
                case "length": stopReason = .maxTokens
                default: stopReason = .other(finish)
                }
            }
            return events
        }

        mutating func finish() throws -> [ModelEvent] {
            guard let stopReason else {
                throw ModelProviderError(kind: .malformed, provider: provider, message: incompleteStreamMessage)
            }
            return try flushTools() + (toolUseDoneEmitted ? [] : [.done(stopReason)])
        }

        /// A released call may still be echoed with whitespace or its own id and name, nothing else.
        private func checkUnchanged(_ callObject: [String: JSONValue], index: Int) throws {
            func absent(_ value: JSONValue?) -> Bool { value == nil || value == .null }
            let function = callObject["function"]?.objectValue
            let released = releasedCalls[index]
            let idKept = absent(callObject["id"]) || (released != nil && callObject["id"]?.stringValue == released?.id)
            let nameKept = absent(function?["name"]) || (released != nil && function?["name"]?.stringValue == released?.name)
            let argumentsKept = absent(function?["arguments"]) || function?["arguments"]?.stringValue?.allSatisfy(\.isWhitespace) == true
            guard idKept, nameKept, argumentsKept else {
                throw ModelProviderError(kind: .malformed, provider: provider, message: "tool call changed after completion")
            }
        }

        /// Surfaces the contiguous prefix of calls whose argument object has closed. A closed object
        /// cannot be extended without conflicting, so waiting for the second index or the finish
        /// reason adds latency but no safety. AgentLoop still gates writes on the finish reason.
        private mutating func releaseCompleted() -> [ModelEvent] {
            var events: [ModelEvent] = []
            while let buffered = toolBuffers[nextToolIndex],
                  !buffered.id.isEmpty, !buffered.name.isEmpty,
                  buffered.scan.isCompleteObject, !buffered.parseFailed {
                guard let arguments = try? JSONValue(parsing: Data(buffered.arguments.utf8)), arguments.objectValue != nil else {
                    toolBuffers[nextToolIndex]?.parseFailed = true
                    break
                }
                events.append(.toolCall(ToolCall(id: buffered.id, name: buffered.name, arguments: arguments)))
                releasedCalls[nextToolIndex] = (buffered.id, buffered.name)
                toolBuffers[nextToolIndex] = nil
                nextToolIndex += 1
            }
            return events
        }

        private mutating func flushTools() throws -> [ModelEvent] {
            var events: [ModelEvent] = []
            for index in toolBuffers.keys.sorted() {
                guard index == nextToolIndex, let buffered = toolBuffers[index] else {
                    throw ModelProviderError(kind: .malformed, provider: provider, message: "missing tool call in stream")
                }
                nextToolIndex += 1
                let arguments = buffered.arguments.isEmpty ? .object([:]) : (try? JSONValue(parsing: Data(buffered.arguments.utf8)))
                guard let arguments else {
                    throw ModelProviderError(kind: .malformed, provider: provider, message: "tool call arguments were not valid JSON")
                }
                events.append(.toolCall(ToolCall(id: buffered.id, name: buffered.name, arguments: arguments)))
            }
            toolBuffers = [:]
            return events
        }
    }
}
