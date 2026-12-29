import Foundation
import XCTest
@testable import PerryBrain

final class ClaudeCodeProviderTests: XCTestCase {
    func testToolArgumentsAllowOnlyTheTurnToolsThroughThePerryServer() throws {
        let scope = MCPScope(socketPath: "/tmp/s.sock", token: "t0k", close: {})
        let arguments = ClaudeCodeProvider.toolArguments(
            helper: URL(fileURLWithPath: "/Apps/Perry.app/Contents/MacOS/perry-mcp"),
            scope: scope, wireNames: ["screen_observe": "screen.observe", "files_read": "files.read"]
        )
        XCTAssertEqual(arguments[2], "--allowedTools")
        XCTAssertEqual(arguments[3], "mcp__perry__files_read,mcp__perry__screen_observe")
        let config = try JSONValue(parsing: Data(arguments[1].utf8))
        XCTAssertEqual(config["mcpServers"]?["perry"]?["env"]?["PERRY_MCP_TOKEN"]?.stringValue, "t0k")
        XCTAssertTrue(ClaudeCodeProvider.baseArguments(system: "", model: nil).contains("--strict-mcp-config"))
        let fast = ClaudeCodeProvider.baseArguments(system: "", model: BrainModelCatalog.claudeCode.fast, effort: ClaudeCodeProvider.effort(for: .fast))
        XCTAssertEqual(Array(fast.suffix(4)), ["--model", BrainModelCatalog.claudeCode.fast, "--effort", "low"])
        XCTAssertEqual(ClaudeCodeProvider.effort(for: .deep), "medium")
    }

    func testAPreparedStartAnswersOnlyTheRequestItWasStartedFor() async throws {
        let log = FileManager.default.temporaryDirectory.appendingPathComponent("starts-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: log) }
        let tool = try script("""
        echo start >> '\(log.path)'
        while IFS= read -r line; do :; done
        printf '%s\\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello"}},"parent_tool_use_id":null}'
        while [ -e '\(log.path).waiting' ]; do sleep 0.01; done
        printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
        """)
        func starts() -> Int { ((try? String(contentsOf: log, encoding: .utf8)) ?? "").split(separator: "\n").count }
        func ask(_ provider: ClaudeCodeProvider, _ system: String) async throws -> (String, Duration) {
            var text = ""
            let clock = ContinuousClock(), started = clock.now
            for try await event in provider.stream(ModelRequest(system: system, messages: [.user([.text("hi")])])) {
                if case .textDelta(let delta) = event { text += delta }
            }
            return (text, clock.now - started)
        }
        let provider = ClaudeCodeProvider(executable: tool, helper: nil, scopes: nil)
        let coming = ModelRequest(system: "plan", messages: [.user([.text("")])])
        func waitForStarts(_ count: Int) async throws {
            let deadline = ContinuousClock.now + .seconds(1)
            while starts() < count, ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(5)) }
            XCTAssertEqual(starts(), count)
        }
        await provider.prepare(for: coming)
        await provider.prepare(for: coming)
        try await waitForStarts(2)
        let ready = try await ask(provider, "plan")
        XCTAssertEqual(ready.0, "Hello")
        XCTAssertLessThan(ready.1, .milliseconds(250))
        XCTAssertEqual(starts(), 2)

        await provider.prepare(for: coming)
        try await waitForStarts(3)
        let other = try await ask(provider, "something else")
        XCTAssertEqual(other.0, "Hello")
        XCTAssertEqual(starts(), 4, "A start with other instructions is never reused")

        let scopes = Scopes(), agent = ClaudeCodeProvider(executable: tool, helper: tool, scopes: scopes)
        let press = ToolSpec(name: "ui.press", description: "", inputSchema: .object([:]), tier: .green, surfaces: [.talk])
        let task = ModelRequest(system: "do", messages: [.user([.text("")])], tools: [press])
        let waiting = log.appendingPathExtension("waiting")
        try Data().write(to: waiting)
        defer { try? FileManager.default.removeItem(at: waiting) }
        await agent.prepare(for: task)
        let events = agent.stream(task) { .text($0.id, "This request’s own") }
        var answered: ToolResult?
        for try await event in events {
            if case .textDelta = event {
                answered = try await scopes.first?.call(name: "ui_press", arguments: .object([:]))
                try FileManager.default.removeItem(at: waiting)
            }
        }
        XCTAssertEqual(answered?.content, [.text("This request’s own")], "The start that was waiting has to run the tools of the request it is given")
    }

    func testStreamsTextFromTheCLIAndFailsWhenItExitsWithoutAResult() async throws {
        let ok = try script("""
        cat > /dev/null
        printf '%s\\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello"}},"parent_tool_use_id":null}'
        printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
        """)
        var text = ""
        var done = false
        for try await event in ClaudeCodeProvider(executable: ok, helper: nil, scopes: nil).stream(ModelRequest(messages: [.user([.text("hi")])])) {
            if case .textDelta(let delta) = event { text += delta }
            if case .done(.endTurn) = event { done = true }
        }
        XCTAssertEqual(text, "Hello")
        XCTAssertTrue(done)

        let broken = try script("cat > /dev/null\necho 'boom' >&2\nexit 3")
        do {
            for try await _ in ClaudeCodeProvider(executable: broken, helper: nil, scopes: nil).stream(ModelRequest(messages: [.user([.text("hi")])])) {}
            XCTFail("expected a failure")
        } catch let error as ModelProviderError {
            XCTAssertEqual(error.kind, .unavailable)
            XCTAssertTrue(error.message.contains("boom"))
        }
    }

    func testAResultFinishesTheTurnWhenAChildKeepsTheOutputOpen() async throws {
        let tool = try script("""
        cat > /dev/null
        printf '%s\\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello"}}}'
        printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
        (sleep 2) &
        wait
        """)
        let clock = ContinuousClock(), started = clock.now
        var text = "", done = false
        for try await event in ClaudeCodeProvider(executable: tool, helper: nil, scopes: nil).stream(ModelRequest(messages: [.user([.text("hi")])])) {
            if case .textDelta(let delta) = event { text += delta }
            if case .done(.endTurn) = event { done = true }
        }
        XCTAssertEqual(text, "Hello")
        XCTAssertTrue(done)
        XCTAssertLessThan(clock.now - started, .milliseconds(800))
    }

    func testAQuietStartDoesNotHoldUpAnotherAnswer() async throws {
        let quiet = try script("""
        cat > /dev/null
        printf '%s\\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Wait"}}}'
        exec sleep 1.2
        """)
        let quick = try script("""
        cat > /dev/null
        printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
        """)
        func answer(_ tool: URL) -> AsyncThrowingStream<ModelEvent, Error> {
            ClaudeCodeProvider(executable: tool, helper: nil, scopes: nil).stream(ModelRequest(messages: [.user([.text("hi")])]))
        }
        var first = answer(quiet).makeAsyncIterator()
        _ = try await first.next()
        try await Task.sleep(for: .milliseconds(100))
        let clock = ContinuousClock(), started = clock.now
        for try await _ in answer(quick) {}
        XCTAssertLessThan(clock.now - started, .milliseconds(600))
    }

    func testALostConnectionEndsTheTurnInsteadOfWaitingForTheCLI() async throws {
        let cases: [(String, ModelProviderError.Kind)] = [
            ("sleep 2 & wait", .network),
            ("""
            printf '%s\\n' '{"type":"system","subtype":"api_retry","attempt":2,"error_status":529}'
            printf '%s\\n' '{"type":"result","subtype":"success","is_error":true,"result":"API Error: 529 busy"}'
            """, .http(529)),
        ]
        for (body, kind) in cases {
            let tool = try script("while IFS= read -r line; do :; done\n" + body)
            let provider = ClaudeCodeProvider(executable: tool, helper: nil, scopes: nil, silenceLimit: .milliseconds(300))
            do {
                for try await _ in provider.stream(ModelRequest(messages: [.user([.text("hi")])])) {}
                XCTFail("expected a failure")
            } catch let error as ModelProviderError {
                XCTAssertEqual(error.kind, kind)
            }
        }
    }

    func testATaskUnderWayOutlastsSilentToolsAndRetries() async throws {
        let tool = try script("""
        cat > /dev/null
        printf '%s\\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"On it"}}}'
        sleep 0.8
        printf '%s\\n' '{"type":"system","subtype":"api_retry","attempt":3,"error_status":529}'
        printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
        """)
        let scopes = Scopes()
        let provider = ClaudeCodeProvider(executable: tool, helper: tool, scopes: scopes, silenceLimit: .milliseconds(400))
        let press = ToolSpec(name: "ui.press", description: "", inputSchema: .object([:]), tier: .green, surfaces: [.talk])
        let events = provider.stream(ModelRequest(messages: [.user([.text("hi")])], tools: [press])) {
            try await Task.sleep(for: .milliseconds(600))
            return .text($0.id, "done")
        }
        var done = false
        for try await event in events {
            if case .textDelta = event { _ = try await scopes.first?.call(name: "ui_press", arguments: .object([:])) }
            if case .done = event { done = true }
        }
        XCTAssertTrue(done)
    }

    func testACallStartedWhileBeingWrittenRunsOnceAndIsNotAskedForAgain() async throws {
        let lost = AgentFinish.providerError("The model dropped a call after Perry had started on it. Check what is done before you ask again.")
        // What Claude Code does once the first step is under way: nothing, or one of the ways a reply is lost.
        let endings: [(then: String, silence: Duration)] = [
            ("", .seconds(30)),
            (#"printf '%s\n' '{"type":"stream_event","event":{"type":"message_start"},"parent_tool_use_id":null}'; exec sleep 1"#, .seconds(30)),
            (#"printf '%s\n' '{"type":"system","subtype":"api_retry","attempt":3,"error_status":null}'; exec sleep 1"#, .seconds(30)),
            ("exec sleep 1", .milliseconds(400)),
        ]
        for (then, silence) in endings {
            let isDropped = !then.isEmpty
            let answered = FileManager.default.temporaryDirectory.appendingPathComponent("answered-\(UUID().uuidString)")
            let log = FileManager.default.temporaryDirectory.appendingPathComponent("starts-\(UUID().uuidString)")
            defer { try? FileManager.default.removeItem(at: answered); try? FileManager.default.removeItem(at: log) }
            let tool = try script("""
            echo start >> '\(log.path)'
            cat > /dev/null
            printf '%s\\n' '{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"mcp__perry__ui_do"}},"parent_tool_use_id":null}'
            printf '%s\\n' '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\\"steps\\":[\\"one\\","}},"parent_tool_use_id":null}'
            while [ ! -f '\(answered.path)' ]; do sleep 0.01; done
            \(then)
            printf '%s\\n' '{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"}'
            """)
            let scopes = Scopes(), steps = Steps()
            steps.didStart = {
                if isDropped { FileManager.default.createFile(atPath: answered.path, contents: nil); return }
                Task {
                    let call = #"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_do","arguments":{"steps":["one","two"]},"_meta":{"claudecode/toolUseId":"toolu_1"}}}"#
                    _ = await MCPServer(bridge: scopes.first!, version: "t").handle(call)
                    FileManager.default.createFile(atPath: answered.path, contents: nil)
                }
            }
            let loop = AgentLoop(provider: ClaudeCodeProvider(executable: tool, helper: tool, scopes: scopes, silenceLimit: silence), host: PerryToolHost(executors: [steps]))
            var finished: [String] = [], end: AgentFinish?
            for await event in loop.run(system: "s", messages: [.user([.text("go")])], context: ToolContext(surface: .agent)) {
                if case .toolCallFinished(let result) = event, case .text(let text)? = result.content.first { finished.append(text) }
                if case .finished(let reason) = event { end = reason }
            }
            XCTAssertEqual(steps.did, isDropped ? ["one"] : ["one", "two"])
            XCTAssertEqual(finished.count, 1, "\(finished)")
            XCTAssertEqual(end, isDropped ? lost : .completed)
            XCTAssertEqual(try String(contentsOf: log, encoding: .utf8), "start\n")
        }
    }

    private final class Steps: DraftedToolExecutor, @unchecked Sendable {
        static let draftedList = "steps"
        let spec = ToolSpec(name: "ui.do", description: "", inputSchema: .object([:]), tier: .yellow, surfaces: [.agent])
        private let lock = NSLock()
        private var log: [String] = []
        var did: [String] { lock.withLock { log } }
        var didStart: @Sendable () -> Void = {}

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            var taken = 0
            func take(_ items: [String]) {
                for step in items.dropFirst(taken) {
                    taken += 1
                    lock.withLock { log.append(step) }
                    if did.count == 1 { didStart() }
                }
            }
            if let draft = context.draft {
                for await state in draft.states { take(state.items) }
            } else {
                take(call.arguments["steps"]?.arrayValue?.compactMap(\.stringValue) ?? [])
            }
            return .text(call.id, did.joined(separator: ","))
        }
    }

    private final class Scopes: MCPScopeHost, @unchecked Sendable {
        private let lock = NSLock()
        private var bridges: [any MCPBridge] = []
        var first: (any MCPBridge)? { lock.withLock { bridges.first } }
        func openScope(_ bridge: any MCPBridge) throws -> MCPScope {
            lock.withLock { bridges.append(bridge) }
            return MCPScope(socketPath: "/tmp/s.sock", token: "t", close: {})
        }
    }

    private func script(_ body: String) throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("fake-claude-\(UUID().uuidString)")
        try ("#!/bin/sh\n" + body + "\n").write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: url.path)
        addTeardownBlock { try? FileManager.default.removeItem(at: url) }
        return url
    }
}
