import XCTest
@testable import PerryRuntimes
import PerryCore

final class CodexRuntimeTests: XCTestCase {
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
}
