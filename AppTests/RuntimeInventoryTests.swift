import XCTest
import PerryRuntimes
@testable import Perry

@MainActor
final class RuntimeInventoryTests: XCTestCase {
    func testRejectedInstallationHasNoAuthenticationCommands() async throws {
        let fixture = Fixture()
        fixture.installation = .unverified(reason: "checksum mismatch")
        let setup = try await fixture.inspector.inspect()

        XCTAssertEqual(fixture.events, ["locate", "verify"])
        let record = try XCTUnwrap(setup.records.first)
        XCTAssertNil(record.authentication)
        XCTAssertNil(record.signInCommand)
        XCTAssertNil(record.signOutCommand)
        XCTAssertNotEqual(record.authentication?.isUsable, true)
    }

    func testCredentialFailureIsSanitized() async throws {
        let setup = try await RuntimeInventoryInspector(
            readDirectProvider: { throw FixtureError() }, commandLineProviders: []
        ).inspect()

        XCTAssertEqual(setup.summary, "I couldn’t read your API key from the Keychain.")
        XCTAssertFalse(setup.summary.contains("seeded-secret"))
    }

    private struct FixtureError: Error, CustomStringConvertible {
        var description: String { "seeded-secret" }
    }

    private final class Fixture {
        var executable = URL(fileURLWithPath: "/fixture/runtime")
        var installation: RuntimeInstallationStatus = .verified(RuntimeInstallationIdentity(source: .officialCLI, version: "1.0"))
        var authentication: RuntimeAuthenticationStatus = .configured
        var events: [String] = []
        var observedExecutables: [URL] = []
        var cancelAt: String?
        var failAt: String?
        var authenticatesInApp = false

        var inspector: RuntimeInventoryInspector {
            RuntimeInventoryInspector(readDirectProvider: { nil }, commandLineProviders: [definition])
        }

        var definition: RuntimeCLIDefinition {
            RuntimeCLIDefinition(
                name: "Fixture CLI",
                usesProviderAuthentication: false,
                unverifiedMessage: "Fixture CLI could not be verified.",
                locate: {
                    self.events.append("locate")
                    return self.executable
                },
                verify: {
                    self.events.append("verify")
                    self.observedExecutables.append($0)
                    if self.cancelAt == "verify" { withUnsafeCurrentTask { $0?.cancel() } }
                    if self.failAt == "verify" { throw FixtureError() }
                    return self.installation
                },
                authenticate: {
                    self.events.append("authenticate")
                    self.observedExecutables.append($0)
                    if self.cancelAt == "authenticate" { withUnsafeCurrentTask { $0?.cancel() } }
                    if self.failAt == "authenticate" { throw FixtureError() }
                    return self.authentication
                },
                id: "fixture.cli",
                signInArguments: ["login"], signOutArguments: ["logout"],
                environment: ["CODEX_HOME": "/fixture/private-home"],
                authenticatesInApp: authenticatesInApp
            )
        }
    }
}
