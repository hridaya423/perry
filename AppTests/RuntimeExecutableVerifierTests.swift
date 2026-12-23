import XCTest
import PerryRuntimes
@testable import Perry

final class RuntimeExecutableVerifierTests: XCTestCase {
    func testOnlyOpenAISoftwareCanRegisterAsCodex() async throws {
        let status = try await RuntimeExecutableVerifier.codex(at: URL(fileURLWithPath: "/bin/echo"))

        guard case .unverified(let reason) = status else {
            return XCTFail("expected another company's executable to fail verification")
        }
        XCTAssertTrue(reason.contains("signed by OpenAI"))
    }

    func testNonAnthropicExecutableCannotRegisterAsClaude() async throws {
        let status = try await RuntimeExecutableVerifier.claude(at: URL(fileURLWithPath: "/bin/echo"))

        guard case .unverified(let reason) = status else {
            return XCTFail("expected non-Anthropic executable to fail verification")
        }
        XCTAssertTrue(reason.contains("signed by Anthropic"))
    }
}
