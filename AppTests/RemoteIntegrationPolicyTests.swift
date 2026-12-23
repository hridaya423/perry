import Foundation
import XCTest
import PerryBrain
import PerryCore
@testable import Perry

final class RemoteIntegrationPolicyTests: XCTestCase {
    func testReadsStayInsideTheProvidersReadPaths() {
        let notion = definition(id: "notion")

        XCTAssertTrue(notion.allowsRead(path: "/v1/search"))
        XCTAssertTrue(notion.allowsRead(path: "/v1/pages/123"))
        XCTAssertFalse(notion.allowsRead(path: "/v1/oauth/token"))
        XCTAssertFalse(notion.allowsRead(path: "/v1/pages/../oauth/token"))
        XCTAssertFalse(notion.allowsRead(path: "/v1/search?client_secret=leaked"))
    }

    func testUnknownProviderOperationsFailClosed() {
        let unknown = RemoteIntegrationDefinition(
            descriptor: IntegrationDescriptor(id: "future", displayName: "Future"),
            baseURL: URL(string: "https://future.example.com")!,
            authorizationURL: URL(string: "https://future.example.com/authorize")!,
            tokenURL: URL(string: "https://future.example.com/token")!,
            scopes: [],
            writesEnabledByDefault: false,
            oauthStyle: .pkce,
            authorizationParameters: [:]
        )

        XCTAssertFalse(unknown.allowsRead(path: "/anything"))
    }

    func testWritesStayProviderScoped() throws {
        let slack = definition(id: "slack")
        let linear = definition(id: "linear")
        let message = try XCTUnwrap(RemoteIntegrationWriteRequest(parameters: .slackSendMessage(channel: "C1", text: "hello")))
        let issue = try XCTUnwrap(RemoteIntegrationWriteRequest(parameters: .linearUpdateIssue(issueID: "ENG-1", title: "Fix")))

        XCTAssertTrue(slack.allowsRemoteWrite(message))
        XCTAssertFalse(slack.allowsRemoteWrite(issue))
        XCTAssertTrue(linear.allowsRemoteWrite(issue))
        XCTAssertFalse(linear.allowsRemoteWrite(message))
    }

    func testRemoteWritesStayDisabledUntilEnabledPerIntegration() {
        let suiteName = "dev.perry.tests.remote-writes.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        let store = RemoteIntegrationPermissionStore(suiteName: suiteName)
        let slack = definition(id: "slack")
        defer { defaults.removePersistentDomain(forName: suiteName) }

        XCTAssertFalse(store.writesEnabled(for: slack))
        store.setWritesEnabled(true, for: slack)
        XCTAssertTrue(store.writesEnabled(for: slack))
    }

    private func definition(id: String) -> RemoteIntegrationDefinition {
        RemoteIntegrationDefinition.catalog.first { $0.id == id }!
    }
}
