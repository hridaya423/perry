import AppKit
import Foundation
import XCTest
import PerryBrain
import PerryRuntimes
import PerryCore
import PerryGuide
import PerryOverlay
@testable import Perry

@MainActor
final class AgentCoordinatorTests: XCTestCase {
    private func collect(_ events: AsyncStream<AgentLoopEvent>) async -> [AgentLoopEvent] {
        var result: [AgentLoopEvent] = []
        for await event in events { result.append(event) }
        return result
    }

    func testStoppedSuggestionResearchIsJoinedBeforeErasure() async throws {
        let suite = "perry-suggestion-maintenance-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(true, forKey: PerryPreferences.$suggestionsEnabled.key)
        let entered = expectation(description: "Integration discovery entered")
        let backend = SuspendedSuggestionBackend(entered: entered)
        let coordinator = AgentCoordinator(provider: { _ in
            XCTFail("Stopped suggestion research reached a provider")
            return ConversationTestProvider()
        }, host: PerryToolHost(executors: []), threads: ThreadStore(directory: try directory()), consent: ToolConsentStore(directory: nil))
        let suggestions = SuggestionController(coordinator: coordinator, backend: backend, isBusy: { false }, defaults: defaults)
        let morning = try XCTUnwrap(Calendar.current.date(bySettingHour: 9, minute: 0, second: 0, of: Date()))
        suggestions.start(at: morning)
        await fulfillment(of: [entered], timeout: 2)
        suggestions.stop()
        var joined = false
        let join = Task { @MainActor in await suggestions.joinAll(); joined = true }
        await Task.yield()
        XCTAssertFalse(joined)
        await backend.release()
        await join.value
        XCTAssertTrue(joined)
        XCTAssertTrue(suggestions.cards.isEmpty)
        XCTAssertNil(defaults.data(forKey: PerryPreferences.$suggestionsPending.key))
        defaults.removePersistentDomain(forName: suite)
        suggestions.reloadCards()
        XCTAssertTrue(suggestions.cards.isEmpty)
    }

    func testStoppedPerryScheduleFinishesItsRecordBeforeErasure() async throws {
        let root = try directory()
        let store = PerryStore(directory: root)
        let perry = Perry(name: "Fixture", job: "Wait for cancellation", threadID: UUID().uuidString,
            schedule: .init(kind: .once(.distantPast)))
        try JSONEncoder().encode(perry).write(to: root.appendingPathComponent("\(perry.id.uuidString).json"))
        let entered = expectation(description: "Scheduled provider started")
        let coordinator = AgentCoordinator(provider: { _ in
            entered.fulfill()
            try await Task.sleep(for: .seconds(60))
            return ConversationTestProvider()
        }, host: PerryToolHost(executors: []), threads: ThreadStore(directory: root.appendingPathComponent("Threads")), consent: ToolConsentStore(directory: nil))
        let scheduler = PerrySchedulerController(store: store, coordinator: coordinator, isBusy: { false })
        scheduler.start()
        await scheduler.tick(now: Date(), awake: true, network: true)
        await fulfillment(of: [entered], timeout: 2)
        scheduler.stop()
        coordinator.closeAdmission()
        await coordinator.joinAll()
        await scheduler.joinAll()
        let updated = await store.list()
        XCTAssertNotNil(updated.first?.schedule?.lastRun)
        try FileManager.default.removeItem(at: root)
        await Task.yield()
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.path))
    }

    func testMaintenanceRejectsNewRunsAndJoinsCancelledWork() async throws {
        let store = ThreadStore(directory: try directory())
        let coordinator = AgentCoordinator(provider: { _ in ConversationTestProvider() },
            host: PerryToolHost(executors: []), threads: store, consent: ToolConsentStore(directory: nil))
        let entered = expectation(description: "Guide operation entered")
        let release = AsyncStream<Void>.makeStream()
        let id = UUID()
        var finish: AgentFinish?
        _ = coordinator.runGuide(threadID: id, goal: "Guide", runID: UUID(), operation: { _ in
            entered.fulfill()
            for await _ in release.stream { break }
            return ("Partial work", .completed)
        }, onFinish: { finish = $0 })
        await fulfillment(of: [entered], timeout: 2)
        coordinator.closeAdmission()
        let rejected = await collect(coordinator.run(threadID: UUID(), goal: "Must not start"))
        guard case .finished(.failed) = rejected.last else { return XCTFail("Maintenance accepted a new run") }
        await coordinator.joinAll()
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
        XCTAssertEqual(finish, .interrupted)
        let saved = await store.thread(id: id)
        XCTAssertEqual(saved?.turns.last?.outcome, .interrupted)
        XCTAssertNil(saved?.pendingTurn)
        coordinator.reopenAdmission()
        let resumed = await collect(coordinator.run(threadID: UUID(), goal: "New request"))
        XCTAssertEqual(resumed.last, .finished(.completed))
        release.continuation.finish()
    }

    func testSpatialTurnSharesDurableHistoryWithoutRetainingItsScreenshot() async throws {
        let root = try directory()
        let store = ThreadStore(directory: root)
        let observations = AgentObservationStore()
        let id = UUID()
        let runID = UUID()
        let provider = ConversationTestProvider()
        let observation = GuideObservation(
            snapshot: AXSnapshot(appBundleID: "com.example.Editor", windowTitle: "Document", elements: [
                AXElement(stableID: "save", role: .button, label: "Save", frame: AXElementFrame(x: 10, y: 20, width: 30, height: 40), isActionable: true),
                AXElement(stableID: "secret", role: .textField, label: "Private password", frame: AXElementFrame(x: 0, y: 0, width: 20, height: 20), isActionable: true, sensitivity: .secure)
            ]), processID: 42, windowID: 7, screenshotData: Data([1, 2, 3])
        )
        let coordinator = AgentCoordinator(
            provider: { requirement in
                if provider.requests.isEmpty {
                    XCTAssertTrue(requirement.capabilities.contains(.vision))
                    XCTAssertEqual(observations.resolveElement("e1", runID: runID)?.label, "Save")
                    XCTAssertNil(observations.resolveElement("e2", runID: runID))
                    let saved = await store.thread(id: id)
                    XCTAssertEqual(saved?.pendingTurn?.id, runID)
                }
                return provider
            }, host: PerryToolHost(executors: []), threads: store,
            consent: ToolConsentStore(directory: nil), observations: observations
        )
        let first = await collect(coordinator.run(
            threadID: id, goal: "Remember Cedar",
            kind: .talk(.init(observation: observation, bindings: [], skill: "Read the current page before explaining.")), runID: runID
        ))
        XCTAssertEqual(first.last, .finished(.completed))
        guard case .user(let contextParts)? = provider.requests[0].messages.dropLast().last else {
            return XCTFail("spatial context should ride as its own user message")
        }
        let contextText = contextParts.compactMap { part -> String? in
            if case .text(let text) = part { return text }
            return nil
        }.joined(separator: "\n")
        XCTAssertTrue(contextText.contains("Save"))
        XCTAssertFalse(contextText.contains("Private password"))
        XCTAssertTrue(contextText.contains("Read the current page"))
        XCTAssertFalse(provider.requests[0].system.contains("Save"))
        XCTAssertEqual(provider.requests[0].messages.last, .user([.text("Remember Cedar"), .image(data: Data([1, 2, 3]), mimeType: "image/jpeg")]))
        XCTAssertNil(observations.snapshot(runID: runID))
        let second = await collect(coordinator.run(threadID: id, goal: "Which project?"))
        XCTAssertEqual(second.last, .finished(.completed))
        XCTAssertEqual(provider.requests[1].messages, [
            .user([.text("Remember Cedar")]), .assistant(text: "Understood", toolCalls: []), rightNow(provider.requests[1]), .user([.text("Which project?")])
        ], "the date and time come only with the newest question")
        let saved = await ThreadStore(directory: root).thread(id: id)
        XCTAssertEqual(saved?.turns.count, 2)
        XCTAssertNil(saved?.pendingTurn)
    }

    /// The one message before the question that tells the model the date, if it has the right shape.
    private func rightNow(_ request: ModelRequest) -> ModelMessage {
        guard let message = request.messages.dropLast().last, case .user(let parts) = message, case .text(let text)? = parts.first,
              text.hasPrefix("It is "), text.contains(TimeZone.current.identifier), !text.contains("\n") else { return .user([]) }
        return message
    }

    func testFollowUpReceivesPriorConversationAndPersistsExactlyOnce() async throws {
        let root = try directory()
        let store = ThreadStore(directory: root)
        let provider = ConversationTestProvider()
        let coordinator = AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: []),
            threads: store, consent: ToolConsentStore(directory: nil)
        )
        let id = UUID()
        _ = await collect(coordinator.run(threadID: id, goal: "Remember the name Juniper"))
        let events = await collect(coordinator.run(threadID: id, goal: "What name?"))

        XCTAssertEqual(events.last, .finished(.completed))
        XCTAssertEqual(provider.requests.last?.messages, [
            .user([.text("Remember the name Juniper")]),
            .assistant(text: "Understood", toolCalls: []),
            provider.requests.last.map(rightNow) ?? .user([]),
            .user([.text("What name?")])
        ])
        let saved = await ThreadStore(directory: root).thread(id: id)
        XCTAssertEqual(saved?.turns.count, 2)
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
    }

    func testUnwritableRequestNeverCallsProvider() async throws {
        let root = try directory().appendingPathComponent("blocked")
        try Data("not a directory".utf8).write(to: root)
        let provider = ConversationTestProvider()
        var routed = false
        let coordinator = AgentCoordinator(
            provider: { _ in routed = true; return provider }, host: PerryToolHost(executors: []),
            threads: ThreadStore(directory: root), consent: ToolConsentStore(directory: nil)
        )
        let events = await collect(coordinator.run(threadID: UUID(), goal: "Change a file"))
        guard case .finished(.failed) = events.last else { return XCTFail("Expected a visible save failure") }
        XCTAssertFalse(routed)
        XCTAssertTrue(provider.requests.isEmpty)
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
    }

    func testTruncatedAnswerIsSavedAsFailedWithRecoverableInput() async throws {
        let root = try directory()
        let id = UUID()
        let provider = ConversationTestProvider(stopReason: nil)
        let coordinator = AgentCoordinator(
            provider: { _ in provider }, host: PerryToolHost(executors: []),
            threads: ThreadStore(directory: root), consent: ToolConsentStore(directory: nil)
        )
        let events = await collect(coordinator.run(threadID: id, goal: "Summarize my document"))
        guard case .finished(.failed) = events.last else { return XCTFail("Expected incomplete response failure") }
        let saved = await ThreadStore(directory: root).thread(id: id)
        XCTAssertEqual(saved?.turns.last?.outcome, .failed)
        XCTAssertEqual(saved?.turns.last?.answer, "Understood")
        XCTAssertEqual(saved?.draft, "Summarize my document")
        XCTAssertNotNil(saved?.turns.last?.failureReason)
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
        XCTAssertEqual(provider.requests.count, 1)
    }

    func testProviderFailureIsSavedAndDoesNotFallback() async throws {
        let root = try directory()
        let id = UUID()
        let coordinator = AgentCoordinator(
            provider: { _ in throw ModelProviderError(kind: .unauthenticated, provider: .codex, message: "Sign in") },
            host: PerryToolHost(executors: []), threads: ThreadStore(directory: root),
            consent: ToolConsentStore(directory: nil)
        )
        let events = await collect(coordinator.run(threadID: id, goal: "Summarise my week"))
        guard case .finished(.providerError) = events.last else { return XCTFail("Expected the original provider failure") }
        let saved = await ThreadStore(directory: root).thread(id: id)
        XCTAssertEqual(saved?.turns.first?.outcome, .failed)
        XCTAssertTrue(saved?.turns.first?.failureReason?.contains("Sign in") == true)
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
    }

    func testStopDuringProviderSetupRetiresTheRun() async throws {
        let root = try directory()
        let entered = expectation(description: "Provider setup entered")
        let id = UUID()
        let provider = ConversationTestProvider()
        let coordinator = AgentCoordinator(
            provider: { _ in
                entered.fulfill()
                try await Task.sleep(for: .seconds(60))
                return provider
            }, host: PerryToolHost(executors: []),
            threads: ThreadStore(directory: root), consent: ToolConsentStore(directory: nil)
        )
        let stream = coordinator.run(threadID: id, goal: "Do something")
        await fulfillment(of: [entered], timeout: 2)
        coordinator.stop(threadID: id)
        let events = await collect(stream)
        XCTAssertEqual(events.last, .finished(.interrupted))
        XCTAssertTrue(provider.requests.isEmpty)
        let saved = await ThreadStore(directory: root).thread(id: id)
        XCTAssertEqual(saved?.turns.first?.outcome, .interrupted)
        XCTAssertNil(saved?.pendingTurn)
        XCTAssertTrue(coordinator.runningThreads.isEmpty)
    }
}

private final class ConversationTestProvider: ModelProvider, @unchecked Sendable {
    let id: ProviderID = .codex
    let displayName = "Test"
    let capabilities: ModelCapabilities
    private let stopReason: ModelStopReason?
    private let condenseStopReason: ModelStopReason?
    private let capacity: Int?
    init(capabilities: ModelCapabilities = [.vision, .tools, .streaming], stopReason: ModelStopReason? = .endTurn, condenseStopReason: ModelStopReason? = nil, capacity: Int? = nil) {
        self.capabilities = capabilities
        self.stopReason = stopReason
        self.condenseStopReason = condenseStopReason
        self.capacity = capacity
    }
    private let lock = NSLock()
    private var recorded: [ModelRequest] = []
    var requests: [ModelRequest] { lock.withLock { recorded } }

    func warm() async {}
    func contextWindow(for tier: ModelTier) async throws -> Int? { capacity }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        lock.withLock { recorded.append(request) }
        let reason = request.system.contains("Condense earlier conversation")
            ? (condenseStopReason ?? stopReason)
            : stopReason
        return AsyncThrowingStream { continuation in
            continuation.yield(.textDelta("Understood"))
            if let reason { continuation.yield(.done(reason)) }
            continuation.finish()
        }
    }
}

private actor SuspendedSuggestionBackend: IntegrationBackend {
    let entered: XCTestExpectation
    private var continuation: CheckedContinuation<Void, Never>?

    init(entered: XCTestExpectation) { self.entered = entered }

    func services() async throws -> [IntegrationService] {
        await withCheckedContinuation { continuation in
            self.continuation = continuation
            entered.fulfill()
        }
        return [.init(id: "fixture", name: "Fixture", connected: true, writeEnabled: false,
                      operations: [.init(name: "read", description: "Read fixture", isWrite: false)])]
    }

    func release() {
        continuation?.resume()
        continuation = nil
    }

    func perform(service: String, operation: String, arguments: JSONValue) async throws -> JSONValue {
        XCTFail("Maintenance fixture must not execute integration operations")
        return .null
    }
}

extension XCTestCase {
    func liveChatGPTProcess(root: URL) throws -> CodexAppServerProcess {
        guard ProcessInfo.processInfo.environment["PERRY_LIVE_CHATGPT_TESTS"] == "1" else {
            throw XCTSkip("Set TEST_RUNNER_PERRY_LIVE_CHATGPT_TESTS=1 to use the signed-in account with synthetic data.")
        }
        let runtime = try CodexRuntime.locateExecutable()
        XCTAssertTrue(FileManager.default.isExecutableFile(atPath: runtime.path))
        return CodexAppServerProcess(configuration: CodexAppServerConfiguration(
            binaryURL: runtime,
            codexHome: FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(
                ProcessInfo.processInfo.environment["PERRY_TEST_CODEX_PROFILE"] == "1" ? ".codex" : "Library/Application Support/Perry/CodexRuntime"
            ),
            workingDirectory: root.appendingPathComponent("runtime")
        ))
    }
}
