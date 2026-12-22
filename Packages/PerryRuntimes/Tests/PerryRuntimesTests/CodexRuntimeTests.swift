import XCTest
@testable import PerryRuntimes
import PerryCore

final class CodexRuntimeTests: XCTestCase {
    func testLoginStatusRecognizesPinnedStderrMessages() {
        for status in ["Logged in using ChatGPT", "Logged in using access token", "Logged in using an API key - ***"] {
            XCTAssertEqual(CodexRuntime.authenticationStatus(stderr: status + "\n", exitCode: 0), .authenticated)
        }
        XCTAssertEqual(CodexRuntime.authenticationStatus(stderr: "Not logged in\n", exitCode: 1), .missing)
    }

    func testLoginStatusRejectsMalformedAndContradictoryResults() {
        for status in ["", "Not logged in", "not really logged in", "Logged in using an API key - ", "Logged in using ChatGPT\nNot logged in", "Logged in using ChatGPT\nLogged in using ChatGPT"] {
            guard case .unknown = CodexRuntime.authenticationStatus(stderr: status, exitCode: 0) else {
                XCTFail("Unexpected login result must not claim authentication")
                continue
            }
        }
        XCTAssertFalse(CodexRuntime.authenticationStatus(stderr: "Logged in using ChatGPT", exitCode: 1).isUsable)
    }

    func testCancelledLoginInspectionDoesNotLaunchOrPublishStatus() async {
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await CodexRuntime.authenticationStatus(
                executable: URL(fileURLWithPath: "/must-not-run/codex"), runtimeHome: nil
            )
        }
        do {
            _ = try await task.value
            XCTFail("Canceled inspection must throw")
        } catch is CancellationError {
        } catch {
            XCTFail("Expected cancellation, received \(error)")
        }
    }

    func testAuthenticationStatusIgnoresValidLoginTextOnStdout() async throws {
        let fixture = try AuthenticationProcessFixture(stdout: "Logged in using ChatGPT")
        addTeardownBlock { try fixture.cleanup() }

        let status = try await CodexRuntime.authenticationStatus(
            executable: fixture.executable,
            runtimeHome: fixture.codexHome
        )

        XCTAssertTrue(fixture.wasLaunched)
        XCTAssertEqual(status, .unknown(reason: "Codex returned an unrecognized login status"))
    }

    func testAuthenticationStatusDoesNotExposeProcessFailureOutput() async throws {
        let fixture = try AuthenticationProcessFixture(
            stdout: AuthenticationProcessFixture.seededSecret,
            stderr: AuthenticationProcessFixture.seededSecret,
            exitCode: 37
        )
        addTeardownBlock { try fixture.cleanup() }

        let status = try await CodexRuntime.authenticationStatus(
            executable: fixture.executable,
            runtimeHome: fixture.codexHome
        )

        XCTAssertTrue(fixture.wasLaunched)
        guard case .unknown(let reason) = status else {
            return XCTFail("A failed authentication process must remain unknown")
        }
        XCTAssertEqual(reason, "Codex returned an unrecognized login status")
        XCTAssertFalse(reason.contains(AuthenticationProcessFixture.seededSecret))
    }

    func testLaunchFailureDoesNotExposeExecutablePath() async throws {
        let fixture = try AuthenticationProcessFixture()
        addTeardownBlock { try fixture.cleanup() }
        let missing = fixture.executable.appendingPathComponent(AuthenticationProcessFixture.seededSecret)

        let status = try await CodexRuntime.authenticationStatus(executable: missing, runtimeHome: fixture.codexHome)

        XCTAssertFalse(fixture.wasLaunched)
        XCTAssertEqual(status, .unknown(reason: "Codex could not verify its official login state"))
    }

    func testCancelledAuthenticationStatusAfterLaunchPropagatesCancellation() async throws {
        let fixture = try AuthenticationProcessFixture(waitsForCancellation: true)
        addTeardownBlock { try fixture.cleanup() }
        let executable = fixture.executable
        let codexHome = fixture.codexHome
        let task = Task {
            try await CodexRuntime.authenticationStatus(
                executable: executable,
                runtimeHome: codexHome
            )
        }

        let launched = await fixture.waitUntilLaunched()
        task.cancel()
        XCTAssertTrue(launched, "Authentication fixture did not launch")

        do {
            _ = try await task.value
            XCTFail("Cancellation after launch must propagate")
        } catch is CancellationError {
        } catch {
            XCTFail("Expected cancellation, received \(error)")
        }
    }

    func testRunCodingTaskRequiresWorkspaceBoundary() async {
        let runtime = CodexRuntime(
            executableLocator: { URL(fileURLWithPath: "/bin/echo") },
            commandRunner: { @Sendable _, _ in
                XCTFail("coding task must not invoke Codex without a workspace")
                return ""
            }
        )

        do {
            _ = try await runtime.runCodingTask(prompt: "do everything")
            XCTFail("expected workspace requirement")
        } catch let error as ExecutionError {
            XCTAssertEqual(error.message, "delegated execution requires an explicit workspace boundary")
        } catch {
            XCTFail("unexpected error: \(error)")
        }
    }

    func testFinalMessageExtractsAgentMessageFromJSONL() {
        let output = """
        {"msg":{"type":"thread.started","thread_id":"t1"}}
        {"msg":{"type":"turn.started"}}
        {"msg":{"type":"item.completed","payload":{"type":"reasoning","text":"thinking"}}}
        {"msg":{"type":"item.completed","payload":{"type":"agent_message","text":"{\\"actions\\":[]}"}}}
        """
        XCTAssertEqual(CodexRuntime.finalMessage(from: output), #"{"actions":[]}"#)
    }

    func testFinalMessageReturnsLastWhenMultiple() {
        let output = """
        {"msg":{"type":"item.completed","payload":{"type":"agent_message","text":"first"}}}
        {"msg":{"type":"item.completed","payload":{"type":"agent_message","text":"second"}}}
        """
        XCTAssertEqual(CodexRuntime.finalMessage(from: output), "second")
    }

    func testFinalMessageIgnoresGarbageLines() {
        let output = """
        not json at all
        {"unrelated":true}
        {"msg":{"type":"item.completed","payload":{"type":"agent_message","text":"answer"}}}
        """
        XCTAssertEqual(CodexRuntime.finalMessage(from: output), "answer")
    }

    func testFinalMessageNilWhenNoAgentMessage() {
        XCTAssertNil(CodexRuntime.finalMessage(from: "{\"msg\":{\"type\":\"turn.started\"}}"))
        XCTAssertNil(CodexRuntime.finalMessage(from: ""))
    }

    func testFinalMessageJoinsContentBlocks() {
        let output = """
        {"msg":{"type":"item.completed","payload":{"type":"agent_message","content":[{"text":"1. One"},{"text":"\\n2. Two"}]}}}
        """
        XCTAssertEqual(CodexRuntime.finalMessage(from: output), "1. One\n2. Two")
    }

    func testRunCodingTaskRunsWorkspaceWriteSandbox() async throws {
        let observedArguments = LockedValue<[String]>([])
        let runtime = CodexRuntime(
            executableLocator: { URL(fileURLWithPath: "/bin/echo") },
            commandRunner: { @Sendable _, arguments in
                observedArguments.value = arguments
                return "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"done\"}}}"
            },
            timeout: 5,
            workingDirectory: FileManager.default.temporaryDirectory
        )
        let result = try await runtime.runCodingTask(prompt: "tidy up")
        XCTAssertEqual(result, "done")
        guard let sandboxIndex = observedArguments.value.firstIndex(of: "-s") else {
            return XCTFail("expected -s flag")
        }
        XCTAssertEqual(observedArguments.value[sandboxIndex + 1], "workspace-write")
        XCTAssertTrue(observedArguments.value.contains("--ignore-user-config"))
    }

    private func tool(_ path: String, in root: URL, package: String? = nil) throws -> URL {
        let file = root.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        XCTAssertTrue(FileManager.default.createFile(atPath: file.path, contents: Data(), attributes: [.posixPermissions: 0o755]))
        if let package {
            let folder = file.deletingLastPathComponent().deletingLastPathComponent()
            try Data(#"{"version":"\#(package)"}"#.utf8).write(to: folder.appendingPathComponent("package.json"))
        }
        return file
    }

    private func link(_ path: String, to target: URL, in root: URL) throws -> String {
        let link = root.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: link.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
        return link.path
    }

    private func temporaryRoot() throws -> URL {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("perry-codex-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        return root.resolvingSymlinksInPath()
    }

    func testLocatorPicksTheNewestTrustedCodexAndKeepsItsLink() throws {
        let root = try temporaryRoot()
        let brew = try link("brew/codex", to: tool("Caskroom/codex/0.180.0/bin/codex", in: root), in: root)
        let official = try link("local/codex", to: tool("releases/0.200.1-aarch64-apple-darwin/bin/codex", in: root), in: root)
        let dead = try link("dead/codex", to: root.appendingPathComponent("gone"), in: root)
        let paths = [dead, brew, official]

        XCTAssertEqual(try CodexRuntime.locateExecutable(searching: paths, isTrusted: { _ in true }).path, official)
        XCTAssertEqual(try CodexRuntime.locateExecutable(searching: paths, isTrusted: { $0.path == brew }).path, brew)
        XCTAssertThrowsError(try CodexRuntime.locateExecutable(searching: paths, isTrusted: { _ in false }))
    }

    func testLocatorSkipsCodexThatIsTooOldOrHasNoVersion() throws {
        let root = try temporaryRoot()
        let old = try link("brew/codex", to: tool("Caskroom/codex/0.99.0/bin/codex", in: root), in: root)
        let unknown = try tool("somewhere/deep/enough/bin/codex", in: root).path

        XCTAssertThrowsError(try CodexRuntime.locateExecutable(searching: [old, unknown], isTrusted: { _ in true })) { error in
            XCTAssertEqual((error as? CLIUnavailableError)?.searchedPaths, [old, unknown])
        }
    }

    func testLocatorRunsTheProgramBehindTheNodeScript() throws {
        let root = try temporaryRoot()
        let script = try tool("lib/node_modules/@openai/codex/bin/codex.js", in: root, package: "0.181.0")
        let native = try tool(
            "lib/node_modules/@openai/codex/node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex", in: root
        )
        try Data(#"{"version":"0.181.0-darwin-arm64"}"#.utf8).write(to: root.appendingPathComponent(
            "lib/node_modules/@openai/codex/node_modules/@openai/codex-darwin-arm64/package.json"
        ))
        let command = try link("bin/codex", to: script, in: root)

        XCTAssertEqual(try CodexRuntime.locateExecutable(searching: [command], isTrusted: { _ in true }).path, native.path)
        XCTAssertEqual(CodexRuntime.version(of: native), "0.181.0")
    }

    func testAppleSoftwareIsNeitherOpenAINorAnthropic() {
        let echo = URL(fileURLWithPath: "/bin/echo")
        XCTAssertFalse(CodeSignature.isOpenAI(echo))
        XCTAssertFalse(CodeSignature.isAnthropic(echo))
        XCTAssertFalse(CodeSignature.isOpenAI(URL(fileURLWithPath: "/nonexistent/codex")))
    }
}
