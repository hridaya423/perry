import Foundation
@testable import PerryBrain
import XCTest

final class CodexAppServerProviderTests: XCTestCase {
    func testJSONLinesAcrossSplitUTF8AndLargePipeReads() {
        let image = Data(repeating: 65, count: 2_000_000)
        let suffix = Data("🦦\nsecond\n\nlast".utf8)
        let wire = image + suffix
        var received: [Data] = []
        var buffer = JSONLineBuffer()
        for start in stride(from: 0, to: image.count, by: 4096) {
            buffer.append(wire[start..<min(start + 4096, image.count)]) { received.append($0) }
        }
        buffer.append(suffix.prefix(1)) { received.append($0) }
        XCTAssertTrue(received.isEmpty)
        buffer.append(suffix.dropFirst()) { received.append($0) }
        buffer.append(Data([10])) { received.append($0) }
        XCTAssertEqual(received, [image + Data("🦦".utf8), Data("second".utf8), Data(), Data("last".utf8)])
    }

    private var tempDirs: [URL] = []

    override func tearDown() {
        for dir in tempDirs { try? FileManager.default.removeItem(at: dir) }
        tempDirs = []
        super.tearDown()
    }

    private func tempDir() -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-brain-tests-\(UUID().uuidString)", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        tempDirs.append(dir)
        return dir
    }

    private func fixtureServer() throws -> URL {
        try XCTUnwrap(Bundle.module.url(
            forResource: "fake-codex-app-server", withExtension: "py", subdirectory: "Fixtures"
        ))
    }

    private func makeProcess(scenario: String, log: URL? = nil, state: URL? = nil, initializeTimeout: Duration? = nil) throws -> CodexAppServerProcess {
        let root = tempDir()
        var extra = [
            "SCENARIO": scenario,
            "PERRY_FAKE_STDERR": "/tmp/fake-\(scenario)-stderr.log",
            "FAKE_LOG": (log ?? URL(fileURLWithPath: "/tmp/fake-\(scenario)-\(UUID().uuidString).jsonl")).path,
        ]
        if let state { extra["FAKE_STATE"] = state.path }
        var configuration = CodexAppServerConfiguration(
            binaryURL: URL(fileURLWithPath: "/usr/bin/python3"),
            codexHome: root.appendingPathComponent("codex-home", isDirectory: true),
            workingDirectory: root.appendingPathComponent("work", isDirectory: true),
            processArguments: ["-u", try fixtureServer().path],
            extraEnvironment: extra
        )
        if let initializeTimeout { configuration.initializeTimeout = initializeTimeout }
        return CodexAppServerProcess(configuration: configuration, sleeps: { _ in })
    }

    func testLaunchSweepRemovesOnlyDeadOwnersImageDirectories() throws {
        let temp = FileManager.default.temporaryDirectory
        func imageDir(_ name: String) throws -> URL {
            let dir = temp.appendingPathComponent(name, isDirectory: true)
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try Data("screenshot".utf8).write(to: dir.appendingPathComponent("leftover.png"))
            tempDirs.append(dir)
            return dir
        }

        let crashed = Process()
        crashed.executableURL = URL(fileURLWithPath: "/usr/bin/true")
        try crashed.run()
        crashed.waitUntilExit()
        let deadPID = crashed.processIdentifier
        let probe = kill(deadPID, 0)
        let probeErrno = errno
        XCTAssertEqual(probe, -1)
        XCTAssertEqual(probeErrno, ESRCH)

        let crashedDir = try imageDir("perry-brain-images-\(deadPID)-crash")
        let ownDir = try imageDir("perry-brain-images-\(ProcessInfo.processInfo.processIdentifier)-live")
        let runningDir = try imageDir("perry-brain-images-1-launchd")

        CodexAppServerProvider.pruneImageDirectories()

        var isDirectory: ObjCBool = false
        XCTAssertFalse(FileManager.default.fileExists(atPath: crashedDir.path, isDirectory: &isDirectory),
                       "dead owner's leftover images must be swept")
        XCTAssertTrue(FileManager.default.fileExists(atPath: ownDir.path, isDirectory: &isDirectory),
                      "this process's image directory is still in use")
        XCTAssertTrue(FileManager.default.fileExists(atPath: runningDir.path, isDirectory: &isDirectory),
                      "another live process's images are not ours to delete")
    }

    func testSignedOutLoginFlow() async throws {
        let process = try makeProcess(scenario: "a")
        let account = CodexAccount(process: process)
        let status = await account.status()
        XCTAssertEqual(status, .signedOut)
        var sawCompletion = false
        let loginEvents = try await account.loginEvents()
        let loginTask = Task<CodexLoginEvent?, Never> {
            for await event in loginEvents {
                if case .completed = event { return event }
            }
            return nil
        }
        let session = try await account.signIn()
        XCTAssertEqual(session.id, "login-1")
        XCTAssertEqual(session.url.absoluteString, "https://example.invalid/auth?loginId=login-1")
        if let event = try await withTimeout { await loginTask.value },
           case .completed(let success, let loginID, _) = event {
            XCTAssertTrue(success)
            XCTAssertEqual(loginID, "login-1")
            sawCompletion = true
        }
        XCTAssertTrue(sawCompletion)
        await process.terminate()
    }

    func testTurnStreamsDeltasUsageAndDone() async throws {
        let process = try makeProcess(scenario: "b")
        let provider = CodexAppServerProvider(process: process)
        let events = try await withTimeout { try await drain(provider.stream(sampleRequest())) }
        XCTAssertEqual(text(events), "Hello from fake-codex")
        XCTAssertTrue(events.contains(.usage(inputTokens: 30, outputTokens: 9)))
        XCTAssertEqual(stopReason(events), .endTurn)
        await process.terminate()
    }

    func testStaleConversationThreadRetriesOnAFreshThreadWithTranscript() async throws {
        let log = tempDir().appendingPathComponent("stale.jsonl")
        let process = try makeProcess(scenario: "stale-turn", log: log)
        let provider = CodexAppServerProvider(process: process)
        let first = { () -> ModelRequest in
            var request = sampleRequest()
            request.conversationKey = "conv-1"
            return request
        }()
        _ = try await withTimeout { try await drain(provider.stream(first)) }
        let followUp = { () -> ModelRequest in
            var request = first
            request.messages = [
                .user([.text("hi")]),
                .assistant(text: "Hello from fake-codex", toolCalls: []),
                .context([.text("on screen now")]),
                .user([.text("still there?")]),
            ]
            return request
        }()
        let events = try await withTimeout { try await drain(provider.stream(followUp)) }
        XCTAssertEqual(stopReason(events), .endTurn)
        let lines = try String(contentsOf: log, encoding: .utf8).split(separator: "\n")
        XCTAssertEqual(lines.filter { $0.contains(#""thread/start""#) }.count, 2)
        let turns = lines.filter { $0.contains(#""turn/start""#) }
        XCTAssertFalse(lines.contains { $0.contains(#""turn/interrupt""#) })
        guard turns.count == 3 else { return XCTFail("Expected a first turn, stale reuse and fresh retry, got \(turns.count) starts") }
        let retry = try JSONValue(parsing: Data(turns[2].utf8))
        XCTAssertEqual(retry["params"]?["threadId"]?.stringValue, "thr_2")
        let input = try XCTUnwrap(retry["params"]?["input"]?.arrayValue)
        let transcript = try XCTUnwrap(input.first?["text"]?.stringValue)
        XCTAssertTrue(transcript.contains("hi"))
        XCTAssertTrue(transcript.contains("Hello from fake-codex"))
        XCTAssertFalse(transcript.contains("on screen now"))
        XCTAssertEqual(input.suffix(2).compactMap { $0["text"]?.stringValue }, ["on screen now", "still there?"])
        await process.terminate()
    }

    func testDynamicToolCall() async throws {
        let process = try makeProcess(scenario: "c")
        let provider = CodexAppServerProvider(process: process)
        let events = try await withTimeout {
            try await drain(provider.stream(sampleRequest(tools: [sampleTool])) { call in
                XCTAssertEqual(call.name, "get_weather")
                XCTAssertEqual(call.arguments["city"], .string("Paris"))
                return .text(call.id, "sunny")
            })
        }
        XCTAssertEqual(toolCalls(events).map(\.name), ["get_weather"])
        XCTAssertEqual(text(events), "It is sunny.")
        XCTAssertEqual(stopReason(events), .endTurn)
        await process.terminate()
    }

    func testDottedToolNameIsTranslatedOnlyAtTheProviderBoundary() async throws {
        let log = tempDir().appendingPathComponent("names.jsonl")
        let process = try makeProcess(scenario: "c", log: log)
        let tool = ToolSpec(name: "get.weather", description: "Weather", inputSchema: sampleTool.inputSchema)
        let provider = CodexAppServerProvider(process: process)
        let events = try await withTimeout {
            try await drain(provider.stream(sampleRequest(tools: [tool])) { call in
                XCTAssertEqual(call.name, "get.weather")
                return .text(call.id, "sunny")
            })
        }
        XCTAssertEqual(toolCalls(events).map(\.name), ["get.weather"])
        let lines = try String(contentsOf: log, encoding: .utf8).split(separator: "\n")
        let line = try XCTUnwrap(lines.first { $0.contains(#""thread/start""#) })
        let request = try JSONValue(parsing: Data(line.utf8))
        XCTAssertEqual(request["params"]?["dynamicTools"]?.arrayValue?.first?["type"]?.stringValue, "function")
        let name = try XCTUnwrap(request["params"]?["dynamicTools"]?.arrayValue?.first?["name"]?.stringValue)
        XCTAssertNotNil(name.range(of: "^[a-zA-Z0-9_-]+$", options: .regularExpression))
        await process.terminate()
    }

    func testStopDuringNativeVerificationWinsOverReceipt() async throws {
        let process = try makeProcess(scenario: "c")
        let executor = RecordingExecutor(spec: sampleTool)
        executor.body = { .text($0.id, "sunny") }
        let loop = AgentLoop(provider: CodexAppServerProvider(process: process), host: PerryToolHost(executors: [executor]))
        let events = try await withTimeout {
            var events: [AgentLoopEvent] = []
            for await event in loop.run(system: "Weather", messages: [.user([.text("Paris?")])],
                                        context: ToolContext(surface: .agent), receipt: { _, _, _ in
                await loop.interrupt()
                return "Verified locally."
            }) { events.append(event) }
            return events
        }
        XCTAssertEqual(events.last, .finished(.interrupted))
        XCTAssertFalse(events.contains(.textDelta("Verified locally.")))
        await process.terminate()
    }

    func testCancellingNativeApprovalNeverDispatchesTheEffect() async throws {
        let process = try makeProcess(scenario: "c")
        let started = expectation(description: "Approval opened")
        let cancelled = expectation(description: "Approval cancelled")
        let spec = ToolSpec(name: sampleTool.name, description: sampleTool.description, inputSchema: sampleTool.inputSchema, tier: .orange)
        let executor = RecordingExecutor(spec: spec)
        let loop = AgentLoop(provider: CodexAppServerProvider(process: process), host: PerryToolHost(executors: [executor]))
        let context = ToolContext(surface: .agent, approve: { _, _ in
            started.fulfill()
            await withTaskCancellationHandler {
                try? await Task.sleep(for: .seconds(60))
            } onCancel: {
                cancelled.fulfill()
            }
            return .approvedOnce
        })
        let consumer = Task {
            for await _ in loop.run(system: "Weather", messages: [], context: context) {}
        }
        await fulfillment(of: [started], timeout: 3)
        consumer.cancel()
        await fulfillment(of: [cancelled], timeout: 3)
        await consumer.value
        XCTAssertEqual(executor.callCount, 0)
        await process.terminate()
    }

    /// Only the limit under test is short, so a slow Mac does not trip another.
    private func outcomes(_ cases: [(scenario: String, limits: CodexWaitLimits)]) async throws -> [String: ModelProviderError] {
        try await withThrowingTaskGroup(of: (String, ModelProviderError?).self) { group in
            for (scenario, limits) in cases {
                let process = try makeProcess(scenario: scenario)
                group.addTask {
                    let provider = CodexAppServerProvider(process: process)
                    provider.limits = limits
                    var failure: ModelProviderError?
                    do {
                        _ = try await withTimeout(5) {
                            // The tool takes longer than any limit on silence, as an unanswered approval would.
                            try await drain(provider.stream(sampleRequest(tools: [sampleTool])) { call in
                                try await Task.sleep(for: .milliseconds(240))
                                return .text(call.id, "sunny")
                            })
                        }
                    } catch let error as ModelProviderError {
                        failure = error
                    }
                    await process.terminate()
                    return (scenario, failure)
                }
            }
            return try await group.reduce(into: [:]) { $0[$1.0] = $1.1 }
        }
    }

    func testAWaitThatWouldNeverEndGivesAMessage() async throws {
        var mute = CodexWaitLimits(), silent = CodexWaitLimits(), gone = CodexWaitLimits()
        mute.reply = .milliseconds(400)
        silent.quietBeforeOutput = .milliseconds(300)
        (gone.reconnecting, gone.quietBeforeOutput) = (.milliseconds(300), .milliseconds(200))
        let cases: [(scenario: String, limits: CodexWaitLimits, message: String)] = [
            ("mute-thread", mute, "didn’t answer"), ("mute-turn", mute, "didn’t answer"), ("e", silent, "stopped responding"),
            ("reconnecting", gone, "I can’t reach"), ("usage", .init(), "usage limit"), ("idle", .init(), "stopped responding"),
        ]
        let failures = try await outcomes(cases.map { ($0.scenario, $0.limits) })
        for (scenario, _, message) in cases {
            XCTAssertTrue(failures[scenario]?.message.contains(message) == true, "\(scenario): \(failures[scenario]?.message ?? "no error")")
        }
        XCTAssertEqual(failures["usage"]?.kind, .rateLimited(resetAt: Date(timeIntervalSince1970: 1_893_456_000)))
    }

    func testAHealthyQuietTurnIsNotCutOff() async throws {
        var back = CodexWaitLimits(), tool = CodexWaitLimits()
        (back.reconnecting, back.quietBeforeOutput) = (.milliseconds(180), .milliseconds(150))
        (tool.quietBeforeOutput, tool.quietAtWork) = (.milliseconds(160), .milliseconds(160))
        let failures = try await outcomes([("recovers", back), ("c", tool)])
        XCTAssertEqual(failures.mapValues(\.message), [:])
    }

    func testCancellationSendsTurnInterrupt() async throws {
        let log = tempDir().appendingPathComponent("fake.jsonl")
        let process = try makeProcess(scenario: "e", log: log)
        let provider = CodexAppServerProvider(process: process)
        let stream = provider.stream(sampleRequest())
        let consumer = Task {
            var events: [ModelEvent] = []
            do {
                for try await event in stream { events.append(event) }
            } catch { FileHandle.standardError.write(Data("stream error: \(error)\n".utf8)) }
            return events
        }
        func received(_ method: String) async throws -> Bool {
            let deadline = Date().addingTimeInterval(5)
            while Date() < deadline {
                if let data = try? Data(contentsOf: log), String(decoding: data, as: UTF8.self).contains("\"\(method)\"") { return true }
                try await Task.sleep(for: .milliseconds(20))
            }
            return false
        }
        let started = try await received("turn/start")
        XCTAssertTrue(started)
        consumer.cancel()
        _ = try await withTimeout(5) { await consumer.value }
        let interrupted = try await received("turn/interrupt")
        XCTAssertTrue(interrupted, "fake server never received turn/interrupt")
        await process.terminate()
    }

    func testSentMethodsExistInCommittedSchema() throws {
        let clientRequestURL = try XCTUnwrap(Bundle.module.url(
            forResource: "ClientRequest", withExtension: "json", subdirectory: "Fixtures/codex-app-server-schema"
        ))
        let schema = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: clientRequestURL)) as? [String: Any])
        let variants = try XCTUnwrap(schema["oneOf"] as? [[String: Any]])
        var allowed = Set<String>()
        for variant in variants {
            let props = variant["properties"] as? [String: Any]
            let method = props?["method"] as? [String: Any]
            if let values = method?["enum"] as? [String], let first = values.first {
                allowed.insert(first)
            }
        }
        let sent: Set<String> = [
            "initialize", "thread/start", "turn/start", "turn/interrupt",
            "account/read", "account/login/start", "account/logout",
            "account/rateLimits/read", "model/list",
        ]
        XCTAssertTrue(sent.isSubset(of: allowed), "missing: \(sent.subtracting(allowed))")

        let clientNotificationURL = try XCTUnwrap(Bundle.module.url(
            forResource: "ClientNotification", withExtension: "json", subdirectory: "Fixtures/codex-app-server-schema"
        ))
        let notificationSchema = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: clientNotificationURL)) as? [String: Any])
        let notificationVariants = try XCTUnwrap(notificationSchema["oneOf"] as? [[String: Any]])
        var allowedNotifications = Set<String>()
        for variant in notificationVariants {
            let props = variant["properties"] as? [String: Any]
            let method = props?["method"] as? [String: Any]
            if let values = method?["enum"] as? [String], let first = values.first {
                allowedNotifications.insert(first)
            }
        }
        XCTAssertTrue(allowedNotifications.contains("initialized"))
    }

    func testThreadsAreIsolatedFromCodexsOwnToolsAndInstructions() async throws {
        let log = tempDir().appendingPathComponent("requests.jsonl")
        let provider = CodexAppServerProvider(process: try makeProcess(scenario: "b", log: log))
        for try await _ in provider.stream(ModelRequest(system: "Rules", messages: [.user([.text("hi")])], tier: .fast)) {}
        let start = try XCTUnwrap(try String(contentsOf: log, encoding: .utf8).split(separator: "\n").first { $0.contains(#""thread/start""#) })
        let params = try XCTUnwrap(try JSONDecoder().decode(JSONValue.self, from: Data(start.utf8))["params"])
        XCTAssertEqual(params["isolatedDynamicTools"]?.boolValue, true)
        XCTAssertEqual(params["ephemeral"]?.boolValue, true)
        XCTAssertEqual(params["environments"], .array([]))
        XCTAssertNotNil(params["baseInstructions"]?.stringValue)
        XCTAssertNotNil(params["developerInstructions"]?.stringValue)
    }

    func testSettingsFileIsPerrysOwnAndNeverReplacesSomeoneElses() async throws {
        let home = tempDir(), file = home.appendingPathComponent("config.toml")
        let configuration = CodexAppServerConfiguration(
            binaryURL: URL(fileURLWithPath: "/usr/bin/true"), codexHome: home, workingDirectory: home
        )
        try configuration.writeSettings()
        XCTAssertTrue(try String(contentsOf: file, encoding: .utf8).contains("plugins = false"))

        try Data("model = \"mine\"\n".utf8).write(to: file)
        try configuration.writeSettings()
        XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), "model = \"mine\"\n")
    }
}
