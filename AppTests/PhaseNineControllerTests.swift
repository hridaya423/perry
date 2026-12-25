import XCTest
import PerryBrain
@testable import Perry

@MainActor
final class PerrySchedulerControllerTests: XCTestCase {
    private var directory: URL!

    override func setUp() async throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-scheduler-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: directory)
    }

    private func makeScheduler(
        provider: PhaseNineProvider, busy: Bool = false, awake: Bool = true
    ) -> (PerrySchedulerController, PerryStore) {
        let store = PerryStore(directory: directory.appendingPathComponent("perrys"))
        let coordinator = AgentCoordinator(
            provider: { _ in provider },
            host: PerryToolHost(executors: []),
            threads: ThreadStore(directory: directory.appendingPathComponent("threads")),
            consent: ToolConsentStore(directory: nil)
        )
        return (PerrySchedulerController(store: store, coordinator: coordinator, isBusy: { busy }, isAwake: { awake }), store)
    }

    func testTickSkipsWhenAsleepOfflineOrBusy() async throws {
        let provider = PhaseNineProvider()
        let (scheduler, store) = makeScheduler(provider: provider, awake: false)
        scheduler.start()
        defer { scheduler.stop() }
        await scheduler.joinAll()
        _ = try await store.create(job: "never runs", schedule: RoutineSchedule(kind: .interval(1)))

        await scheduler.tick(now: Date(), awake: false, network: true)
        await scheduler.tick(now: Date(), awake: true, network: false)
        await scheduler.joinAll()
        XCTAssertTrue(provider.requests.isEmpty)
    }
}

private final class PhaseNineProvider: ModelProvider, @unchecked Sendable {
    let id: ProviderID = "fixture.phase-nine"
    let displayName = "Fixture"
    let capabilities: ModelCapabilities = [.streaming, .tools, .vision]
    private let text: String
    private let throwing: Bool
    private let lock = NSLock()
    private var recorded: [ModelRequest] = []
    var requests: [ModelRequest] { lock.withLock { recorded } }

    init(text: String = "Done.", throwing: Bool = false) {
        self.text = text
        self.throwing = throwing
    }

    func warm() async {}
    func contextWindow(for tier: ModelTier) async throws -> Int? { nil }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        lock.withLock { recorded.append(request) }
        let text = self.text
        let throwing = self.throwing
        return AsyncThrowingStream { continuation in
            let task = Task {
                if throwing {
                    continuation.yield(.textDelta("partial"))
                    continuation.finish(throwing: URLError(.timedOut))
                    return
                }
                continuation.yield(.textDelta(text))
                continuation.yield(.done(.endTurn))
                continuation.finish()
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}
