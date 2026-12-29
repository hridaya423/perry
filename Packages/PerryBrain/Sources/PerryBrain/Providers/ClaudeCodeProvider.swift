import Foundation
import os

public final class ClaudeCodeProvider: ModelProvider, @unchecked Sendable {
    public var executesTools: Bool { true }
    public var streamsToolCalls: Bool { true }

    public let id: ProviderID = .claudeCode
    public let displayName = "Claude Code"
    public let capabilities: ModelCapabilities = [.vision, .tools, .streaming]

    private let executable: URL
    private let helper: URL?
    private let scopes: (any MCPScopeHost)?
    private let models: @Sendable () -> BrainModelDefaults
    private let silenceLimit: Duration

    /// A healthy turn, thinking or writing a long tool call, sends a line every couple of seconds.
    public init(executable: URL, helper: URL?, scopes: (any MCPScopeHost)?, models: @escaping @Sendable () -> BrainModelDefaults = { BrainModelCatalog.claudeCode }, silenceLimit: Duration = .seconds(30)) {
        self.silenceLimit = silenceLimit
        self.executable = executable
        self.helper = helper
        self.scopes = scopes
        self.models = models
    }

    public func warm() async {}

    /// Starting the command line tool takes a third of a second, so it is started while the user is still talking.
    /// Two are kept for plans, because a guess made just before the user stops talking uses one.
    public func prepare(for request: ModelRequest) async {
        keepSpares(start(for: request))
    }

    /// Everything a start is told before it knows the request. Only a request that would have told it the same may use it.
    private struct Start: Equatable { let arguments: [String], tools: [ToolSpec] }

    private func start(for request: ModelRequest) -> Start {
        Start(arguments: Self.baseArguments(system: request.system, model: models().model(for: request.tier), effort: Self.effort(for: request.tier)), tools: request.tools)
    }

    private struct Spare {
        let start: Start, running: Running, expiry: Task<Void, Never>
    }

    private let lock = NSLock()
    private var spares: [Spare] = []
    private static let spareLife: Duration = .seconds(45)

    private func takeSpare(_ start: Start) -> Running? {
        lock.withLock {
            guard let index = spares.firstIndex(where: { $0.start == start && $0.running.process.isRunning }) else { return nil }
            let spare = spares.remove(at: index)
            spare.expiry.cancel()
            return spare.running
        }
    }

    private func keepSpares(_ start: Start) {
        let old = lock.withLock { () -> [Spare] in
            func isSameKind(_ spare: Spare) -> Bool { spare.start.tools.isEmpty == start.tools.isEmpty }
            func isUsable(_ spare: Spare) -> Bool { spare.start == start && spare.running.process.isRunning }
            let old = spares.filter { isSameKind($0) && !isUsable($0) }
            var kept = spares.filter(isUsable).map(\.running)
            while kept.count < (start.tools.isEmpty ? 2 : 1), let running = try? Running(start, executable: executable, helper: helper, scopes: scopes, id: id) { kept.append(running) }
            spares.filter(isSameKind).forEach { $0.expiry.cancel() }
            spares = spares.filter { !isSameKind($0) } + kept.map { running in
                Spare(start: start, running: running, expiry: Task { [weak self] in
                    guard (try? await Task.sleep(for: Self.spareLife)) != nil else { return }
                    self?.dropSpare(running)
                })
            }
            return old
        }
        old.forEach { $0.running.stop() }
    }

    private func dropSpare(_ running: Running) {
        let isMine = lock.withLock { () -> Bool in
            let before = spares.count
            spares.removeAll { $0.running === running }
            return spares.count < before
        }
        if isMine { running.stop() }
    }

    public func dropSpares() {
        let dropped = lock.withLock { () -> [Spare] in
            defer { spares = [] }
            return spares
        }
        for spare in dropped {
            spare.expiry.cancel()
            spare.running.stop()
        }
    }

    deinit { dropSpares() }

    /// One start of the command line tool, waiting for its input.
    private final class Running: @unchecked Sendable {
        let process = Process(), stderr = StderrTail(), exits: AsyncStream<Void>
        let input: FileHandle, output: FileHandle
        private let errors: FileHandle, workspace: URL
        let turnStop = AgentTurnStop()
        private var scope: MCPScope?
        private(set) var wireNames: [String: String] = [:]
        private let handler = OSAllocatedUnfairLock<ToolExecutionHandler?>(initialState: nil)

        /// Who runs the tools is only known once there is a request.
        func runTools(with execute: ToolExecutionHandler?) { handler.withLock { $0 = execute } }

        init(_ start: Start, executable: URL, helper: URL?, scopes: (any MCPScopeHost)?, id: ProviderID) throws {
            let input = Pipe(), output = Pipe(), errors = Pipe()
            (self.input, self.output, self.errors) = (input.fileHandleForWriting, output.fileHandleForReading, errors.fileHandleForReading)
            workspace = FileManager.default.temporaryDirectory.appendingPathComponent("perry-claude-\(UUID().uuidString)", isDirectory: true)
            let (exits, exited) = AsyncStream<Void>.makeStream()
            self.exits = exits
            var arguments = start.arguments
            if !start.tools.isEmpty {
                guard let helper, let scopes else {
                    throw ModelProviderError(kind: .notConfigured, provider: id, message: "Perry’s tool helper is missing from this build, so Claude Code can’t use Perry’s tools.")
                }
                let bridge = AgentTurnBridge(tools: start.tools, execute: { [handler] call in
                    guard let execute = handler.withLock({ $0 }) else { throw CancellationError() }
                    return try await execute(call)
                }, stop: turnStop)
                let opened = try scopes.openScope(bridge)
                scope = opened
                wireNames = bridge.wireNames
                arguments += ClaudeCodeProvider.toolArguments(helper: helper, scope: opened, wireNames: bridge.wireNames)
            }
            try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            process.executableURL = executable
            process.arguments = arguments
            process.currentDirectoryURL = workspace
            // Ten retries, the default, leave the user waiting three minutes with no word when there is no network.
            // Five outlast a short drop in the middle of a task. Before any tool has run, two are waited for.
            // The other two spare a start the connections it makes for updates and telemetry.
            process.environment = [
                "CLAUDE_CODE_MAX_RETRIES": "5",
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
                "DISABLE_TELEMETRY": "1",
                // A result with a picture ignores the tool's own size limit and is cut at 25,000 tokens.
                "MAX_MCP_OUTPUT_TOKENS": "50000",
            ].merging(ProcessInfo.processInfo.environment) { _, set in set }
            process.standardInput = input
            process.standardOutput = output
            process.standardError = errors
            process.terminationHandler = { _ in exited.finish() }
            self.errors.readabilityHandler = { [stderr] handle in
                let chunk = handle.availableData
                if chunk.isEmpty { handle.readabilityHandler = nil } else { stderr.append(chunk) }
            }
            _ = fcntl(self.input.fileDescriptor, F_SETNOSIGPIPE, 1)
            do { try process.run() } catch { close(); throw error }
        }

        /// `FileHandle.bytes` makes blocking reads one at a time across the whole process, so one quiet
        /// `claude` would hold up every other answer.
        func outputChunks() -> AsyncStream<Data> {
            let (chunks, continuation) = AsyncStream<Data>.makeStream()
            output.readabilityHandler = { handle in
                let chunk = handle.availableData
                if chunk.isEmpty {
                    handle.readabilityHandler = nil
                    continuation.finish()
                } else {
                    continuation.yield(chunk)
                }
            }
            return chunks
        }

        func stop() {
            process.terminate()
            close()
        }

        func close() {
            output.readabilityHandler = nil
            errors.readabilityHandler = nil
            scope?.close()
            try? FileManager.default.removeItem(at: workspace)
        }
    }

    public func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        var request = request
        request.tools = []
        return run(request, executeTool: nil)
    }

    public func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
        run(request, executeTool: executeTool)
    }

    private func run(_ request: ModelRequest, executeTool: ToolExecutionHandler?) -> AsyncThrowingStream<ModelEvent, Error> {
        BrainHTTP.eventStream { try await self.execute(request, executeTool: executeTool, continuation: $0) }
    }

    private func execute(
        _ request: ModelRequest, executeTool: ToolExecutionHandler?,
        continuation: AsyncThrowingStream<ModelEvent, Error>.Continuation
    ) async throws {
        let start = start(for: request)
        let message = try Self.inputLine(for: request.messages)
        let spare = takeSpare(start)
        let running = try spare ?? Running(start, executable: executable, helper: helper, scopes: scopes, id: id)
        let silence = Silence(limit: silenceLimit)
        running.runTools(with: executeTool.map { run -> ToolExecutionHandler in
            { @Sendable call in
                silence.toolStarted()
                defer { silence.toolEnded() }
                return try await run(call)
            }
        })
        // The next guess at what is being said should not wait for a start either.
        if spare != nil, request.minimalReasoning || !request.tools.isEmpty { Task { keepSpares(start) } }
        let stop = running.turnStop, process = running.process, exits = running.exits, stderr = running.stderr
        defer { running.close() }
        stop.onStop = { [weak process] in process?.terminate() }

        var finished = false, retried: Int?, calls = WrittenCalls(names: running.wireNames)
        func failure(after status: Int, _ message: String) -> ModelProviderError? {
            let kind: ModelProviderError.Kind? = switch status {
            case 0: .network
            case 429: .rateLimited(resetAt: nil)
            case 500...: .http(status)
            default: nil
            }
            return kind.map { ModelProviderError(kind: $0, provider: id, message: message) }
        }
        silence.heard()
        let watch = Task {
            while !Task.isCancelled {
                guard let left = silence.nextCheck() else { return process.terminate() }
                try? await Task.sleep(for: left)
            }
        }
        defer { watch.cancel() }
        do {
            func handle(_ line: String) throws {
                silence.heard()
                if let retry = Self.retry(line) {
                    retried = retry.status
                    // Nothing has been done yet, so the agent loop can ask again from the start.
                    if retry.attempt > 2, !silence.ranTool,
                       let error = failure(after: retry.status, "Claude Code is still failing after two retries.") { throw error }
                } else if line.contains(#""type":"stream_event""#) { retried = nil }
                guard let event = Self.event(from: line, provider: id, calls: &calls) else { return }
                switch event {
                case .done(let reason):
                    finished = true
                    continuation.yield(.done(reason))
                case .failure(let error):
                    throw retried.flatMap { failure(after: $0, error.localizedDescription) } ?? error
                case .model(let modelEvent):
                    continuation.yield(modelEvent)
                }
            }
            try await withTaskCancellationHandler {
                try Task.checkCancellation()
                do {
                    try running.input.write(contentsOf: message)
                } catch {
                    process.terminate()
                    return
                }
                try? running.input.close()
                silence.heard()
                try Task.checkCancellation()
                var splitter = LineSplitter()
                reading: for await chunk in running.outputChunks() {
                    for line in splitter.feed(chunk) {
                        try handle(line)
                        if finished { break reading }
                    }
                }
                if !finished, let tail = splitter.finish() { try handle(tail) }
            } onCancel: {
                process.terminate()
            }
        } catch {
            process.terminate()
            throw stop.reason ?? error
        }
        if finished {
            // The CLI can still be cleaning up after its terminal result. Keep its exit grace off the turn.
            running.runTools(with: nil)
            if process.isRunning {
                DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 1) {
                    if process.isRunning { process.terminate() }
                }
            }
        } else {
            for await _ in exits {}
        }
        if let reason = stop.reason { throw reason }
        try Task.checkCancellation()
        if silence.expired, !finished {
            let message = "Claude Code sent nothing for \(silenceLimit.components.seconds) seconds."
            throw retried.flatMap { failure(after: $0, message) } ?? ModelProviderError(kind: .network, provider: id, message: message)
        }
        guard finished else {
            throw ModelProviderError(kind: .unavailable, provider: id, message: Self.failureMessage(stderr: stderr.text, status: process.terminationStatus))
        }
    }

    /// A request the command line tool is about to send again. The status is 0 when nothing came back.
    static func retry(_ line: String) -> (status: Int, attempt: Int)? {
        guard line.contains(#""api_retry""#), let payload = try? JSONValue(parsing: Data(line.utf8)),
              payload["type"]?.stringValue == "system", payload["subtype"]?.stringValue == "api_retry" else { return nil }
        return (payload["error_status"]?.doubleValue.map { Int($0) } ?? 0, payload["attempt"]?.doubleValue.map { Int($0) } ?? 0)
    }

    /// How long since the command line tool last said anything, not counting while one of Perry's tools runs.
    private final class Silence: @unchecked Sendable {
        private let lock = NSLock(), limit: Duration
        private var since = ContinuousClock.now, tools = 0, started = 0, gaveUp = false

        init(limit: Duration) { self.limit = limit }

        func heard() { lock.withLock { since = .now } }
        func toolStarted() { lock.withLock { (tools, started) = (tools + 1, started + 1) } }
        func toolEnded() { lock.withLock { (tools, since) = (tools - 1, .now) } }
        var ranTool: Bool { lock.withLock { started > 0 } }
        var expired: Bool { lock.withLock { gaveUp } }

        func nextCheck() -> Duration? {
            lock.withLock {
                if tools > 0 { return limit }
                let left = limit - (.now - since)
                if left > .zero { return left }
                gaveUp = true
                return nil
            }
        }
    }

    static func effort(for tier: ModelTier) -> String {
        tier == .fast ? "low" : "medium"
    }

    static func baseArguments(system: String, model: String?, effort: String? = nil) -> [String] {
        var arguments = [
            "-p", "--output-format", "stream-json", "--input-format", "stream-json",
            "--verbose", "--include-partial-messages",
            "--tools", "", "--strict-mcp-config", "--setting-sources", "",
            "--no-session-persistence", "--permission-mode", "dontAsk",
        ]
        if !system.isEmpty { arguments += ["--system-prompt", system] }
        if let model, !model.isEmpty { arguments += ["--model", model] }
        if let effort { arguments += ["--effort", effort] }
        return arguments
    }

    static func toolArguments(helper: URL, scope: MCPScope, wireNames: [String: String]) -> [String] {
        let config: JSONValue = .object(["mcpServers": .object(["perry": .object([
            "command": .string(helper.path),
            "args": .array([]),
            "env": .object([
                "PERRY_MCP_SOCKET": .string(scope.socketPath),
                "PERRY_MCP_TOKEN": .string(scope.token),
            ]),
        ])])])
        let json = (try? config.data()).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        let allowed = wireNames.keys.sorted().map { "mcp__perry__\($0)" }.joined(separator: ",")
        return ["--mcp-config", json, "--allowedTools", allowed]
    }

    static func inputLine(for messages: [ModelMessage]) throws -> Data {
        let turn = AgentTurnPrompt(messages)
        var blocks = turn.latest.map(block)
        if let earlier = turn.earlier {
            blocks.insert(.object(["type": .string("text"), "text": .string(earlier)]), at: 0)
        }
        let line: JSONValue = .object([
            "type": .string("user"),
            "message": .object(["role": .string("user"), "content": .array(blocks)]),
        ])
        return try line.data() + Data("\n".utf8)
    }

    private static func block(_ part: ModelContentPart) -> JSONValue {
        switch part {
        case .text(let text):
            .object(["type": .string("text"), "text": .string(text)])
        case .image(let data, let mimeType):
            .object(["type": .string("image"), "source": .object([
                "type": .string("base64"), "media_type": .string(mimeType), "data": .string(data.base64EncodedString()),
            ])])
        }
    }

    enum StreamEvent {
        case model(ModelEvent)
        case done(ModelStopReason)
        case failure(Error)
    }

    /// The first call of each reply, as far as Claude Code has written it.
    struct WrittenCalls {
        let names: [String: String]
        private var first: (id: String, name: String?, index: Int)?

        init(names: [String: String]) { self.names = names }

        /// Nothing more comes of this call: the tool was either run already, or never will be.
        fileprivate mutating func drop(_ id: String? = nil) -> ModelEvent? {
            guard let first, id == nil || id == first.id else { return nil }
            self.first = nil
            return .toolCallDropped(id: first.id)
        }

        fileprivate mutating func read(_ event: JSONValue) -> ModelEvent? {
            let index = event["index"]?.doubleValue.map(Int.init)
            switch event["type"]?.stringValue {
            case "message_start":
                return drop()
            case "content_block_start":
                let block = event["content_block"]
                guard first == nil, block?["type"]?.stringValue == "tool_use", let id = block?["id"]?.stringValue,
                      let wire = block?["name"]?.stringValue, let index else { return nil }
                first = (id, names[wire.replacing("mcp__perry__", with: "")], index)
            case "content_block_delta":
                guard let first, first.index == index, let name = first.name, event["delta"]?["type"]?.stringValue == "input_json_delta",
                      let json = event["delta"]?["partial_json"]?.stringValue, !json.isEmpty else { return nil }
                return .toolCallPart(id: first.id, name: name, json: json)
            default: break
            }
            return nil
        }
    }

    static func event(from line: String, provider: ProviderID, calls: inout WrittenCalls) -> StreamEvent? {
        guard let payload = try? JSONValue(parsing: Data(line.utf8)) else { return nil }
        switch payload["type"]?.stringValue {
        case "stream_event":
            guard payload["parent_tool_use_id"]?.stringValue == nil, let event = payload["event"] else { return nil }
            if event["type"]?.stringValue == "content_block_delta", event["delta"]?["type"]?.stringValue == "text_delta",
               let text = event["delta"]?["text"]?.stringValue {
                return .model(.textDelta(text))
            }
            return calls.read(event).map(StreamEvent.model)
        case "user":
            for block in payload["message"]?["content"]?.arrayValue ?? [] where block["type"]?.stringValue == "tool_result" {
                if let dropped = calls.drop(block["tool_use_id"]?.stringValue) { return .model(dropped) }
            }
            return nil
        case "result":
            if payload["is_error"]?.boolValue == true || payload["subtype"]?.stringValue != "success" {
                let detail = payload["result"]?.stringValue ?? payload["subtype"]?.stringValue ?? "unknown error"
                let lowered = detail.lowercased()
                let kind: ModelProviderError.Kind = lowered.contains("login") || lowered.contains("auth") ? .unauthenticated : .unavailable
                return .failure(ModelProviderError(kind: kind, provider: provider, message: detail.hasPrefix("Claude") ? detail : "Claude Code stopped: \(detail)"))
            }
            return .done(payload["stop_reason"]?.stringValue == "max_tokens" ? .maxTokens : .endTurn)
        default:
            return nil
        }
    }

    static func failureMessage(stderr: String, status: Int32) -> String {
        let detail = stderr.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !detail.isEmpty else { return "Claude Code exited (\(status)) without an answer." }
        return "Claude Code exited (\(status)): \(detail.suffix(400))"
    }

    private final class StderrTail: @unchecked Sendable {
        private let lock = NSLock()
        private var data = Data()

        func append(_ chunk: Data) {
            lock.withLock {
                data.append(chunk)
                if data.count > 8192 { data = data.suffix(8192) }
            }
        }

        var text: String { lock.withLock { String(decoding: data, as: UTF8.self) } }
    }

}
