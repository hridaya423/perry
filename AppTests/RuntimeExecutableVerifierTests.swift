import XCTest
import PerryRuntimes
@testable import Perry

final class RuntimeExecutableVerifierTests: XCTestCase {
    func testCanceledIdentityChecksDoNotBecomeInstallationFailures() async {
        let executable = URL(fileURLWithPath: "/must-not-probe/runtime")
        let checks: [@Sendable () async throws -> Void] = [
            { _ = try await RuntimeExecutableVerifier.codex(at: executable) },
            { _ = try await RuntimeExecutableVerifier.claude(at: executable) },
        ]
        for check in checks {
            let task = Task {
                withUnsafeCurrentTask { $0?.cancel() }
                try await check()
            }
            do {
                try await task.value
                XCTFail("Canceled identity checks must propagate cancellation")
            } catch is CancellationError {
            } catch {
                XCTFail("Expected cancellation, received \(error)")
            }
        }
    }

    func testOnlyOpenAISoftwareCanRegisterAsCodex() async throws {
        let status = try await RuntimeExecutableVerifier.codex(at: URL(fileURLWithPath: "/bin/echo"))

        guard case .unverified(let reason) = status else {
            return XCTFail("expected another company's executable to fail verification")
        }
        XCTAssertTrue(reason.contains("signed by OpenAI"))
    }

    func testInstalledCodexHasOfficialIdentityAndVersion() async throws {
        guard let executable = try? CodexRuntime.locateExecutable() else {
            throw XCTSkip("Codex is not installed on this test account")
        }

        let status = try await RuntimeExecutableVerifier.codex(at: executable)

        guard case .verified(let identity) = status else {
            return XCTFail("expected installed Codex identity to verify, got \(status)")
        }
        XCTAssertEqual(identity.source, .officialCLI)
        XCTAssertNotEqual(
            identity.version?.compare(CodexRuntime.minimumVersion, options: .numeric), .orderedAscending
        )
    }

    func testNonAnthropicExecutableCannotRegisterAsClaude() async throws {
        let status = try await RuntimeExecutableVerifier.claude(at: URL(fileURLWithPath: "/bin/echo"))

        guard case .unverified(let reason) = status else {
            return XCTFail("expected non-Anthropic executable to fail verification")
        }
        XCTAssertTrue(reason.contains("signed by Anthropic"))
    }

    func testInstalledClaudeHasOfficialIdentityAndVersion() async throws {
        let executable: URL
        do {
            executable = try CLIRuntime.locateExecutable()
        } catch {
            throw XCTSkip("Claude Code is not installed on this test account")
        }

        let status = try await RuntimeExecutableVerifier.claude(at: executable)

        guard case .verified(let identity) = status else {
            return XCTFail("expected installed Claude Code identity to verify, got \(status)")
        }
        XCTAssertEqual(identity.source, .officialCLI)
        XCTAssertFalse(identity.version?.isEmpty ?? true)
    }

}
