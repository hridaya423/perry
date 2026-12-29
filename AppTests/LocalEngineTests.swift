import XCTest
import PerryBrain
@testable import Perry

private final class FakeProcess: LocalEngineProcess {
    var isRunning = true
    let processIdentifier: Int32 = 0
    var terminations = 0
    func terminate() {
        terminations += 1
        isRunning = false
    }
}

@MainActor
final class LocalEngineTests: XCTestCase {
    private let model = LocalEngine.Model(
        weights: URL(fileURLWithPath: "/models/main.gguf"),
        projector: URL(fileURLWithPath: "/models/mmproj.gguf"),
        draft: URL(fileURLWithPath: "/models/mtp.gguf")
    )
    private var directory: URL!
    private var launches: [[String]] = []
    private var processes: [FakeProcess] = []

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: directory)
    }

    private func engine(healthy: Bool = true, owned: Bool = true, busyWindow: Duration = .seconds(30), binary: String = "/bin/llama-server") -> LocalEngine {
        LocalEngine(
            binary: URL(fileURLWithPath: binary),
            directory: directory,
            launch: { [unowned self] _, arguments in
                launches.append(arguments)
                let process = FakeProcess()
                processes.append(process)
                return process
            },
            health: { _ in healthy },
            authenticate: { _, _ in owned },
            healthBudget: .milliseconds(300),
            busyWindow: busyWindow,
            freePort: { 51234 }
        )
    }

    func testASavedPromptThatIsNotWhatWasWrittenIsDeletedUnread() throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let prompt = LocalPromptFile(directory: directory, parts: [Data("instructions".utf8)])
        let written = Data(repeating: 7, count: 1000)
        for damaged in [written.prefix(300), written.prefix(999), Data([8]) + written.dropFirst(), Data()] {
            try written.write(to: directory.appendingPathComponent("writing"))
            prompt.keep()
            let name = try XCTUnwrap(prompt.verifiedName())
            try damaged.write(to: directory.appendingPathComponent(name))
            XCTAssertNil(prompt.verifiedName())
            XCTAssertFalse(prompt.exists)
        }
        try written.write(to: directory.appendingPathComponent("writing"))
        prompt.keep()
        XCTAssertNil(LocalPromptFile(directory: directory, parts: [Data("other instructions".utf8)]).verifiedName())
    }

    func testARestoreThatFailsStartsAnotherServerOnceUnlessTheServerWasStoppedOnPurpose() async throws {
        let engine = engine()
        let provider = LocalEngineProvider(rung: .guiOwl15_2B_Q4KM, engine: engine) {
            try await engine.start(lane: .interactive, model: self.model, sleepIdleSeconds: nil, exitAfterIdle: nil)
        }
        let server = try await engine.start(lane: .interactive, model: model, sleepIdleSeconds: nil, exitAfterIdle: nil)
        let file = try XCTUnwrap(engine.promptFile(system: "instructions", tools: []))
        XCTAssertEqual(try XCTUnwrap(engine.promptFile(system: "instructions", tools: [])).key, file.key)
        XCTAssertNotEqual(try XCTUnwrap(engine.promptFile(system: "different", tools: [])).key, file.key)
        let tool = ToolSpec(name: "click", description: "Clicks", inputSchema: .object(["type": .string("object")]))
        XCTAssertNotEqual(try XCTUnwrap(engine.promptFile(system: "instructions", tools: [tool])).key, file.key)
        try Data("saved".utf8).write(to: directory.appendingPathComponent("prompts/writing"))
        file.keep()
        _ = try? await provider.stream(ModelRequest(system: "instructions", messages: [.user([.text("hi")])])).reduce(into: (), { _, _ in })
        XCTAssertEqual(launches.count, 2)
        XCTAssertFalse(file.exists)

        engine.memoryPressure(.critical)
        XCTAssertFalse(engine.drop(server))
    }

    func testARequestArrivingBesideAnotherDoesNotStopTheSlotBeingFilled() async throws {
        let engine = engine()
        let server = try await engine.start(lane: .interactive, model: model, sleepIdleSeconds: nil, exitAfterIdle: nil)
        let prefill = Task {
            await engine.takeTurn(at: server) { _ in
                try? await Task.sleep(for: .milliseconds(20))
                return true
            }
        }
        await Task.yield()
        let question = await engine.takeTurn(at: server)
        let first = await prefill.value
        XCTAssertTrue(first.refilled)
        XCTAssertEqual(question.earlier, 1)
        engine.stop()
    }

    func testASlotThatALaterRequestWasSentToIsNotSaved() async throws {
        let engine = engine()
        let server = try await engine.start(lane: .interactive, model: model, sleepIdleSeconds: nil, exitAfterIdle: nil)
        let prefill = await engine.takeTurn(at: server)
        _ = await engine.takeTurn(at: server)
        let saved = await engine.holdSlot(prefill) { true }
        XCTAssertFalse(saved)
        engine.stop()
    }

    func testEachLaneGetsItsOwnSamplingAndThinkingFlagsOnLoopbackOnly() {
        let key = URL(fileURLWithPath: "/tmp/key")
        let interactive = LocalEngine.arguments(lane: .interactive, model: model, port: 9, keyFile: key, sleepIdleSeconds: 300)
        XCTAssertTrue(interactive.joined(separator: " ").contains("--host 127.0.0.1 --port 9 --api-key-file /tmp/key"))
        XCTAssertTrue(interactive.joined(separator: " ").contains(#"--chat-template-kwargs {"enable_thinking":false} --temp 0.7 --top-p 0.8 --top-k 20 --min-p 0"#))
        XCTAssertTrue(interactive.joined(separator: " ").contains("--sleep-idle-seconds 300"))
        XCTAssertFalse(interactive.contains("--reasoning-effort"))

        let deep = LocalEngine.arguments(lane: .deep(useMTP: false), model: model, port: 9, keyFile: key, sleepIdleSeconds: nil)
        XCTAssertTrue(deep.joined(separator: " ").contains("--reasoning-effort medium --reasoning-budget 4096"))
        XCTAssertTrue(deep.joined(separator: " ").contains("--temp 1.0 --top-p 0.95"))
        XCTAssertFalse(deep.contains("--sleep-idle-seconds"))
        XCTAssertFalse(deep.contains("--spec-type"))
        let mtp = LocalEngine.arguments(lane: .deep(useMTP: true), model: model, port: 9, keyFile: key, sleepIdleSeconds: nil)
        XCTAssertTrue(mtp.joined(separator: " ").contains("--model-draft /models/mtp.gguf --spec-type draft-mtp --spec-draft-n-max 2"))
    }

    func testTheKeyFileIsPrivateAndMatchesTheEndpointKey() async throws {
        let engine = engine()
        let endpoint = try await engine.start(lane: .interactive, model: model, sleepIdleSeconds: 300, exitAfterIdle: nil)
        let keyFile = directory.appendingPathComponent("api-key")
        let attributes = try FileManager.default.attributesOfItem(atPath: keyFile.path)
        XCTAssertEqual((attributes[.posixPermissions] as? NSNumber)?.intValue, 0o600)
        XCTAssertEqual(try String(contentsOf: keyFile, encoding: .utf8), endpoint.apiKey)
        XCTAssertEqual(endpoint.apiKey.count, 64)
        XCTAssertEqual(endpoint.baseURL.absoluteString, "http://127.0.0.1:51234/v1")
        engine.stop()
        XCTAssertFalse(FileManager.default.fileExists(atPath: keyFile.path))
        XCTAssertEqual(processes.first?.terminations, 1)
    }

    func testAServerThatRejectsThePerBootKeyIsNeverTrusted() async {
        let engine = engine(owned: false)
        do {
            _ = try await engine.start(lane: .interactive, model: model, sleepIdleSeconds: nil, exitAfterIdle: nil)
            XCTFail("A server that refused our key was accepted")
        } catch {
            XCTAssertEqual(error as? LocalEngine.EngineError, .unhealthy)
        }
        XCTAssertEqual(processes.first?.terminations, 1)
        XCTAssertNil(engine.endpoint)
    }

    func testACallerForAnotherLaneDoesNotReceiveTheEndpointOfTheOneStarting() async throws {
        let engine = engine()
        async let first = engine.start(lane: .interactive, model: model, sleepIdleSeconds: nil, exitAfterIdle: nil)
        async let second = engine.start(lane: .deep(useMTP: false), model: model, sleepIdleSeconds: nil, exitAfterIdle: nil)
        _ = try await (first, second)
        XCTAssertEqual(launches.count, 2)
        XCTAssertEqual(processes.filter(\.isRunning).count, 1)
        engine.stop()
    }

    func testAServerLeftByAKilledPerryIsEndedAndNothingElse() async throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        for (path, booting, ends) in [("/bin/sleep", true, true), ("/bin/sleep", false, true), ("/bin/cat", true, false)] {
            let left = Process()
            left.executableURL = URL(fileURLWithPath: path)
            left.arguments = path == "/bin/sleep" ? ["10"] : []
            left.standardInput = Pipe()
            try left.run()
            defer { left.terminate() }
            try String(left.processIdentifier).write(to: directory.appendingPathComponent("server.pid"), atomically: true, encoding: .utf8)
            let engine = engine(binary: "/bin/sleep")
            if booting {
                _ = try await engine.start(lane: .interactive, model: model, sleepIdleSeconds: nil, exitAfterIdle: nil)
            } else {
                engine.memoryPressure(.critical)
            }
            for _ in 0..<20 where left.isRunning { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertEqual(left.isRunning, !ends, "\(path), booting: \(booting)")
            engine.stop()
        }
    }

}
