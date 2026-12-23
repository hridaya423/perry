import XCTest
@testable import PerryRuntimes
import PerryCore

final class CLIRuntimeTests: XCTestCase {
    func testLoginStatusRequiresTypedJSONAndMatchingExitStatus() {
        XCTAssertEqual(CLIRuntime.authenticationStatus(stdout: #"{"loggedIn":true}"#, exitCode: 0), .authenticated)
        XCTAssertEqual(CLIRuntime.authenticationStatus(stdout: #"{"loggedIn":false}"#, exitCode: 1), .missing)
        for output in [#"{"loggedIn":1}"#, #"{"loggedIn":"true"}"#, "{}", "not json", #"{"loggedIn":null}"#] {
            guard case .unknown = CLIRuntime.authenticationStatus(stdout: output, exitCode: 0) else {
                XCTFail("Malformed login status must stay unknown")
                continue
            }
        }
        XCTAssertFalse(CLIRuntime.authenticationStatus(stdout: #"{"loggedIn":true}"#, exitCode: 1).isUsable)
        guard case .unknown = CLIRuntime.authenticationStatus(stdout: #"{"loggedIn":false}"#, exitCode: 0) else {
            return XCTFail("A contradictory exit status must stay unknown")
        }
    }

    func testAuthenticationStatusDoesNotExposeProcessFailureOutput() async throws {
        let fixture = try AuthenticationProcessFixture(
            stdout: AuthenticationProcessFixture.seededSecret,
            stderr: AuthenticationProcessFixture.seededSecret,
            exitCode: 37
        )
        addTeardownBlock { try fixture.cleanup() }

        let status = try await CLIRuntime.authenticationStatus(executable: fixture.executable)

        XCTAssertTrue(fixture.wasLaunched)
        guard case .unknown(let reason) = status else {
            return XCTFail("A failed authentication process must remain unknown")
        }
        XCTAssertEqual(reason, "Claude Code returned an unrecognized login status")
        XCTAssertFalse(reason.contains(AuthenticationProcessFixture.seededSecret))
    }

    func testProcessEnvironmentDropsUnrelatedSecrets() {
        let environment = CLIRuntime.processEnvironment(from: [
            "HOME": "/Users/test",
            "PATH": "/usr/bin",
            "LANG": "en_US.UTF-8",
            "AWS_SECRET_ACCESS_KEY": "secret",
            "OPENAI_API_KEY": "secret",
        ])

        XCTAssertEqual(environment["HOME"], "/Users/test")
        XCTAssertEqual(environment["PATH"], "/usr/bin:/bin:/usr/sbin:/sbin")
        XCTAssertEqual(environment["SHELL"], "/bin/zsh")
        XCTAssertEqual(environment["DISABLE_AUTOUPDATER"], "1")
        XCTAssertEqual(environment["LANG"], "en_US.UTF-8")
        XCTAssertNil(environment["AWS_SECRET_ACCESS_KEY"])
        XCTAssertNil(environment["OPENAI_API_KEY"])
    }
}
