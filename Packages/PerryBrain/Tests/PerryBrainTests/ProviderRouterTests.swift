import Foundation
@testable import PerryBrain
import XCTest

private struct StubProvider: ModelProvider {
    let id: ProviderID
    let displayName: String
    let capabilities: ModelCapabilities

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { $0.finish() }
    }
    func warm() async {}
}

private struct HangingProvider: ModelProvider {
    let id: ProviderID
    let displayName = "Hanging"
    let capabilities: ModelCapabilities

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { _ in }
    }
    func warm() async {}
}

final class ProviderRouterTests: XCTestCase {
    private var now = Date(timeIntervalSince1970: 1_800_000_000)
    private lazy var clock: @Sendable () -> Date = { self.now }

    private func router(_ providers: [any ModelProvider], preference: [ProviderID] = []) -> ProviderRouter {
        ProviderRouter(providers: providers, preference: preference, clock: clock)
    }

    func testCancelledStreamDoesNotMarkProviderDown() async throws {
        let router = router([
            HangingProvider(id: .codex, capabilities: [.vision, .streaming]),
        ])
        let request = ModelRequest(messages: [.user([.text("hi")])], tier: .fast)

        for _ in 0..<2 {
            let decision = try await router.route(RouteRequirement(capabilities: [.vision], tier: .fast))
            let consumer = Task { for try await _ in decision.provider.stream(request) {} }
            try await Task.sleep(for: .milliseconds(20))
            consumer.cancel()
            _ = await consumer.result
        }

        let decision = try await router.route(RouteRequirement(capabilities: [.vision], tier: .fast))
        XCTAssertEqual(decision.provider.id, .codex, "cancelling a turn must not count against provider health")
    }

    func testExplicitProviderCannotFallBackWhenMissingOrIncapable() async throws {
        let router = router([
            StubProvider(id: .openAI, displayName: "OpenAI", capabilities: [.vision, .tools, .streaming]),
            StubProvider(id: "local.text", displayName: "Local text", capabilities: [.local, .streaming]),
        ])
        let selected = try await router.route(RouteRequirement(providerID: "local.text"))
        XCTAssertEqual(selected.provider.id, "local.text")
        await router.reportFailure("local.text")
        await router.reportFailure("local.text")
        let again = try await router.route(RouteRequirement(providerID: "local.text"))
        XCTAssertEqual(again.provider.id, "local.text", "The only brain someone picked is tried again, not switched off for a minute")
        for requirement in [
            RouteRequirement(providerID: "missing"),
            RouteRequirement(capabilities: [.vision], providerID: "local.text"),
            RouteRequirement(capabilities: [.local, .vision])
        ] {
            do {
                _ = try await router.route(requirement)
                XCTFail("A restricted request must not escape to OpenAI")
            } catch let error as ModelProviderError {
                XCTAssertEqual(error.kind, .notConfigured)
                XCTAssertTrue(error.localizedDescription.contains("Settings"))
                XCTAssertFalse(error.localizedDescription.contains("router:"))
                if requirement.capabilities.contains(.local) {
                    XCTAssertTrue(error.localizedDescription.contains("No remote model was used"))
                }
            }
        }
    }
}
