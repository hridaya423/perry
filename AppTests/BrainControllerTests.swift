import XCTest
import PerryBrain
import PerryRuntimes
import PerryGuide
@testable import Perry

@MainActor
final class BrainControllerTests: XCTestCase {
    private func isolatedDefaults() throws -> UserDefaults {
        let name = "BrainControllerTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        addTeardownBlock { defaults.removePersistentDomain(forName: name) }
        return defaults
    }

    private func defaults(with profile: ModelProfile) throws -> UserDefaults {
        let defaults = try isolatedDefaults()
        let store = ModelProfileStore(defaults: defaults)
        store.save([profile])
        store.activeID = profile.id
        return defaults
    }

    private let customProfile = ModelProfile(id: "fixture", presetID: "custom", baseURL: URL(string: "https://models.example.invalid/v1")!, model: "fixture")

    func testWindowPicturesAreOffUntilAllowedForThatService() throws {
        let brain = BrainController(defaults: try isolatedDefaults(), discoverLocalModels: { [] }, codexFactory: { nil })
        XCTAssertFalse(brain.quickPicturesAllowed)
        XCTAssertNil(brain.quickEyes())
        brain.quickPicturesAllowed = true
        brain.quickProfileID = "another-service"
        XCTAssertFalse(brain.quickPicturesAllowed, "allowing one service must not carry over to the next")
    }

    func testMaintenanceJoinsBrowserSignInBeforeItsHomeIsRemoved() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let script = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Packages/PerryBrain/Tests/PerryBrainTests/Fixtures/fake-codex-app-server.py")
        let process = CodexAppServerProcess(configuration: .init(
            binaryURL: URL(fileURLWithPath: "/usr/bin/python3"), codexHome: root.appendingPathComponent("home"),
            workingDirectory: root.appendingPathComponent("work"), processArguments: ["-u", script.path],
            extraEnvironment: ["SCENARIO": "b", "FAKE_LOG": root.appendingPathComponent("requests.jsonl").path]
        ))
        var retainedProvider: CodexAppServerProvider? = CodexAppServerProvider(process: process)
        let opened = expectation(description: "Sign-in reached browser handoff")
        let brain = BrainController(
            defaults: try isolatedDefaults(), discoverLocalModels: { [] }, codexFactory: { retainedProvider },
            openAuthenticationURL: { url in
                XCTAssertEqual(url.host, "example.invalid")
                opened.fulfill()
                return true
            }
        )
        var completions: [Bool] = []
        brain.signInWithChatGPT { completions.append($0) }
        await fulfillment(of: [opened], timeout: 5)
        XCTAssertTrue(brain.isSigningIn)
        await brain.stopSetup()
        XCTAssertFalse(brain.isSigningIn)
        XCTAssertTrue(completions.isEmpty)
        XCTAssertNil(brain.signInError)
        retainedProvider = nil
        try FileManager.default.removeItem(at: root)
        brain.reopenAdmission()
        await brain.refresh()
        XCTAssertEqual(brain.account, .unknown)
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.path))
    }

    func testOnlyPassedLocalCapabilitiesRouteAndChangedRevisionInvalidatesThem() async throws {
        var revision = "first-revision"
        let defaults = try isolatedDefaults()
        let brain = BrainController(
            readCredential: { _ in nil }, transport: CapabilityTestTransport(), defaults: defaults,
            discoverLocalModels: { [.init(server: .ollama, baseURL: URL(string: "http://127.0.0.1:11434")!, name: "test-model", revision: revision)] }
        )
        brain.modelChoice = .local
        await brain.refresh()
        let model = try XCTUnwrap(brain.localModels.first)
        brain.checkLocalModel(model)
        let deadline = Date().addingTimeInterval(5)
        while brain.localChecks[model.id] == .checking, Date() < deadline { try await Task.sleep(for: .milliseconds(10)) }
        guard case .checked(_, let result) = brain.localChecks[model.id] else { return XCTFail("Expected a completed capability check") }
        XCTAssertEqual(result.capabilities, [.streaming, .tools])
        let routed = try await brain.route(RouteRequirement(capabilities: [.tools]))
        XCTAssertEqual(routed.provider.id, model.id)
        do {
            _ = try await brain.route(RouteRequirement(capabilities: [.vision]))
            XCTFail("A failed image check must exclude screen requests")
        } catch let error as ModelProviderError { XCTAssertEqual(error.kind, .notConfigured) }

        var serverIsUp = false
        let relaunched = BrainController(
            readCredential: { _ in nil }, transport: CapabilityTestTransport(), defaults: defaults,
            discoverLocalModels: { serverIsUp ? [.init(server: .ollama, baseURL: URL(string: "http://127.0.0.1:11434")!, name: "test-model", revision: revision)] : [] }
        )
        await relaunched.refresh()
        XCTAssertFalse(relaunched.localTaskCapable, "A remembered check does not count while its server is down")
        serverIsUp = true
        await relaunched.refresh()
        XCTAssertEqual(relaunched.localChecks[model.id], .checked(model, result))
        XCTAssertTrue(relaunched.localTaskCapable)

        revision = "replaced-revision"
        await relaunched.refresh()
        XCTAssertNil(relaunched.localChecks[model.id], "A remembered check does not cover a changed model")
        await brain.refresh()
        XCTAssertNil(brain.localChecks[model.id])
        do {
            _ = try await brain.route(RouteRequirement(capabilities: [.tools]))
            XCTFail("New model contents require new checks")
        } catch let error as ModelProviderError { XCTAssertEqual(error.kind, .notConfigured) }
    }

    func testLocalChoicePersistsAndNeverEscapesToChatGPT() async throws {
        let defaults = try isolatedDefaults()
        let brain = BrainController(readCredential: { _ in
            XCTFail("Local selection must not read remote credentials")
            return "unused-key"
        }, defaults: defaults)
        brain.modelChoice = .local
        do {
            let decision = try await brain.route(RouteRequirement(capabilities: [.tools, .vision], tier: .deep))
            XCTAssertTrue(decision.provider.capabilities.contains(.local))
        } catch let error as ModelProviderError {
            XCTAssertEqual(error.kind, .notConfigured)
        }
        let restored = BrainController(defaults: defaults)
        XCTAssertEqual(restored.modelChoice, .local)
        defaults.set("unknown-choice", forKey: PerryPreferences.$modelChoice.key)
        let unreadableChoice = BrainController(defaults: defaults)
        XCTAssertEqual(unreadableChoice.modelChoice, .local, "An unrecognized setting must not select a remote provider")
    }

    func testCustomProviderReceivesOnlyItsConfiguredEndpointAndModel() async throws {
        let transport = CapturingBrainTransport()
        var profile = customProfile
        profile.model = "custom-test-model"
        let brain = BrainController(
            readCredential: { [profile] in $0 == profile.keyAccount ? "custom-test-key" : nil },
            transport: transport, defaults: try defaults(with: profile)
        )
        brain.modelChoice = .direct
        let decision = try await brain.route(RouteRequirement(capabilities: [.vision, .tools]))
        XCTAssertEqual(decision.provider.id, "custom")
        do {
            for try await _ in decision.provider.stream(ModelRequest(messages: [.user([.text("Test")])])) {}
            XCTFail("Expected the recording transport to stop the request")
        } catch CapturingBrainTransport.Recorded.request {}
        let requests = await transport.requests
        let request = try XCTUnwrap(requests.first)
        XCTAssertEqual(requests.count, 1)
        XCTAssertEqual(request.url?.absoluteString, "https://models.example.invalid/v1/chat/completions")
        let payload = try JSONSerialization.jsonObject(with: XCTUnwrap(request.httpBody)) as? [String: Any]
        XCTAssertEqual(payload?["model"] as? String, "custom-test-model")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer custom-test-key")
    }

    func testUnreadableCredentialDoesNotSilentlySelectAnotherProvider() throws {
        let brain = BrainController(readCredential: { _ in throw CocoaError(.fileReadNoPermission) }, defaults: try defaults(with: customProfile))
        XCTAssertThrowsError(try brain.router())
    }

    func testLegacySingleEndpointMigratesIntoTheActiveProfile() throws {
        let defaults = try isolatedDefaults()
        defaults.set("https://api.groq.com/openai/v1", forKey: PerryPreferences.$byokVisionEndpoint.key)
        defaults.set("llama-fixture", forKey: PerryPreferences.$byokVisionModel.key)
        let brain = BrainController(defaults: defaults)
        let profile = try XCTUnwrap(brain.activeProfile)
        XCTAssertEqual(profile.presetID, "groq")
        XCTAssertEqual(profile.model, "llama-fixture")
        XCTAssertEqual(profile.keyAccount, RuntimeCatalog.byokVisionKeychainAccount)
        XCTAssertEqual(ModelProfileStore(defaults: defaults).load(), [profile])
    }
}

private actor CapturingBrainTransport: HTTPLineStreaming {
    enum Recorded: Error { case request }
    private(set) var requests: [URLRequest] = []

    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        requests.append(request)
        throw Recorded.request
    }
}

private struct CapabilityTestTransport: HTTPLineStreaming {
    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(request.httpBody)) as? [String: Any])
        let messages = try XCTUnwrap(body["messages"] as? [[String: Any]])
        let last = try XCTUnwrap(messages.last)
        let delta: [String: Any]
        let finish: String
        if last["role"] as? String == "tool" {
            delta = ["content": try XCTUnwrap(last["content"] as? String)]
            finish = "stop"
        } else if body["tools"] != nil {
            delta = ["tool_calls": [["index": 0, "id": "check", "type": "function", "function": ["name": "perry_capability_check", "arguments": "{\"value\":\"test\"}"]]]]
            finish = "tool_calls"
        } else if let content = last["content"] as? [[String: Any]], content.contains(where: { $0["type"] as? String == "image_url" }) {
            delta = ["content": "Cannot read the image"]
            finish = "stop"
        } else {
            delta = ["content": "PERRY_READY"]
            finish = "stop"
        }
        let data = try JSONSerialization.data(withJSONObject: ["choices": [["delta": delta, "finish_reason": finish]]])
        let response = try XCTUnwrap(HTTPURLResponse(url: XCTUnwrap(request.url), statusCode: 200, httpVersion: nil, headerFields: nil))
        return (response, AsyncThrowingStream { continuation in
            continuation.yield("data: " + String(decoding: data, as: UTF8.self))
            continuation.yield("")
            continuation.yield("data: [DONE]")
            continuation.yield("")
            continuation.finish()
        })
    }
}
