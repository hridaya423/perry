import XCTest
import PerryGuide
import PerryOverlay
@testable import Perry

@MainActor
final class VoiceReadinessTests: XCTestCase {
    private var statuses: [String] = []
    private var overlayState: PerryCursorState!
    private var controller: VoiceController!
    private let preferenceKeys = [PerryPreferences.$speechOutputEnabled.key, PerryPreferences.$realtimeVoiceEndpoint.key, PerryPreferences.$realtimeVoiceModel.key]

    override func setUp() {
        super.setUp()
        overlayState = PerryCursorState()
        restoreDefaultsAfterTest(preferenceKeys)
        UserDefaults.standard.set(false, forKey: PerryPreferences.$speechOutputEnabled.key)
        controller = VoiceController(
            overlayState: overlayState,
            workers: ScreenWorkerService(),
            notifier: ReadinessNotifier(),
            supportDirectory: { nil },
            hooks: VoiceController.Hooks(
                setStatus: { [weak self] text in self?.statuses.append(text) }
            )
        )
    }

    override func tearDown() {
        controller?.cancelInput()
        controller = nil
        overlayState = nil
        super.tearDown()
    }

    func testReleaseBeforePermissionResultDoesNotClaimListening() async {
        let permission = PermissionStub()
        var captureCalls = 0
        controller.requestDictationPermission = { await permission.request() }
        controller.startDictationCapture = { captureCalls += 1 }

        controller.beginDictation()
        let permissionRequested = await eventually { await permission.requestCount == 1 }
        XCTAssertTrue(permissionRequested)
        controller.finishDictation()
        await permission.resolve(true)

        let captureStarted = await eventually(timeout: 0.5) { captureCalls == 1 }
        XCTAssertFalse(captureStarted)
        XCTAssertEqual(overlayState.voiceState, .idle)
        XCTAssertEqual(overlayState.buddyState, .idle)
    }

    func testRealtimeDictationCommitsForTranscriptionSoTheBrainAnswers() async throws {
        var made: RealtimeVoiceSession?
        var fixture: ResponseStreamFixture?
        configureRealtime { configuration, apiKey, onEvent in
            let transport = ResponseStreamFixture(configuration: configuration, frames: [], acceptsFinishInput: true, acceptsAudio: true)
            fixture = transport
            let session = RealtimeVoiceSession(configuration: configuration, apiKey: apiKey, transport: transport, onEvent: onEvent)
            session.beginEmptyInputFixture()
            made = session
            return session
        }
        controller.beginDictation()
        let session = try XCTUnwrap(made)
        let transport = try XCTUnwrap(fixture)
        let ingress = RealtimeVoiceAudioIngress(capacity: 1)
        session.installAudioIngressFixtureForTesting(ingress)
        ingress.yield(RealtimeVoiceAudioPacket(data: Data([1, 0]), sessionID: 1, utteranceGeneration: 1))
        let audioLanded = await transport.waitUntilAudioCount(1, timeout: .seconds(1))
        XCTAssertTrue(audioLanded)

        controller.finishDictation()

        let committed = await transport.waitUntilOperationCount(1)
        XCTAssertTrue(committed)
        let operations = await transport.operationLog()
        XCTAssertEqual(operations, [.commitInput(RealtimeVoicePacketTag(sessionID: 1, utteranceGeneration: 1))])
    }

    func testSessionReadyAfterReleaseDoesNotReactivateListening() async throws {
        let transport = ReadinessRealtimeTransport(events: [.sessionReady])
        var session: RealtimeVoiceSession?
        configureRealtime { configuration, apiKey, onEvent in
            let made = RealtimeVoiceSession(
                configuration: configuration,
                apiKey: apiKey,
                transport: transport,
                onEvent: onEvent
            )
            made.beginEmptyInputFixture()
            session = made
            return made
        }

        controller.beginDictation()
        let made = try XCTUnwrap(session)
        await made.receiveCurrentFixtureEvents()
        XCTAssertEqual(overlayState.voiceState, .listening)

        controller.finishDictation()
        await transport.push(.sessionReady)
        await made.receiveCurrentFixtureEvents()

        XCTAssertNotEqual(overlayState.voiceState, .listening)
        XCTAssertNotEqual(overlayState.buddyState, .listening)
        _ = await eventually { self.overlayState.voiceState == .idle }
        XCTAssertNotEqual(overlayState.voiceState, .listening)
        XCTAssertNotEqual(overlayState.buddyState, .listening)
    }

    private func configureRealtime(
        sessionFactory: @escaping @MainActor (
            RealtimeVoiceConfiguration,
            String,
            @escaping (RealtimeVoiceEvent) -> Void
        ) -> RealtimeVoiceSession
    ) {
        UserDefaults.standard.set("wss://example.invalid", forKey: PerryPreferences.$realtimeVoiceEndpoint.key)
        UserDefaults.standard.set("fixture-model", forKey: PerryPreferences.$realtimeVoiceModel.key)
        controller.readRealtimeVoiceAPIKey = { "fixture" }
        controller.makeRealtimeVoiceSession = sessionFactory
    }

    private func eventually(
        timeout: TimeInterval = 2,
        condition: @escaping @MainActor () async -> Bool
    ) async -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while !(await condition()) {
            guard Date() < deadline else { return false }
            try? await Task.sleep(nanoseconds: 5_000_000)
        }
        return true
    }
}

private actor PermissionStub {
    private var result: Bool?
    private var waiters: [CheckedContinuation<Bool, Never>] = []
    private(set) var requestCount = 0

    func request() async -> Bool {
        requestCount += 1
        if let result { return result }
        return await withCheckedContinuation { waiters.append($0) }
    }

    func resolve(_ value: Bool) {
        result = value
        let pending = waiters
        waiters.removeAll()
        pending.forEach { $0.resume(returning: value) }
    }
}

private actor AsyncGate {
    private var isOpen = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    func wait() async {
        if isOpen { return }
        await withCheckedContinuation { waiters.append($0) }
    }

    func open() {
        isOpen = true
        let pending = waiters
        waiters.removeAll()
        pending.forEach { $0.resume() }
    }
}

private actor ReadinessRealtimeTransport: RealtimeVoiceTransport {
    private var events: [RealtimeVoiceTransportEvent]
    private let connectGate: AsyncGate?
    private(set) var connectCalls = 0

    init(events: [RealtimeVoiceTransportEvent] = [], connectGate: AsyncGate? = nil) {
        self.events = events
        self.connectGate = connectGate
    }

    func connect() async throws {
        connectCalls += 1
        await connectGate?.wait()
    }

    func sendAudio(_ data: Data) async throws {
        XCTFail("Unexpected microphone audio")
    }

    func finishInput(tag: RealtimeVoicePacketTag, request: RealtimeVoiceResponseRequest) async throws {
        XCTFail("Unexpected input commit")
    }

    func commitInput(tag: RealtimeVoicePacketTag) async throws {
        XCTFail("Unexpected transcription commit")
    }

    func cancelResponse() async throws {
        XCTFail("Unexpected response cancellation")
    }

    func clearInput() async throws {}

    func sendText(_ text: String, request: RealtimeVoiceResponseRequest) async throws {
        XCTFail("Unexpected text input")
    }

    func receive() async throws -> RealtimeVoiceTransportEvent {
        guard !events.isEmpty else { throw CancellationError() }
        return events.removeFirst()
    }

    func close() async {}

    func push(_ event: RealtimeVoiceTransportEvent) {
        events.append(event)
    }
}

private final class ReadinessNotifier: AppNotificationClient, @unchecked Sendable {
    func configure(
        onApprove: @escaping @MainActor @Sendable (TaskID, String, UUID) -> Void,
        onDeny: @escaping @MainActor @Sendable (TaskID, UUID) -> Void,
        onOpen: @escaping @MainActor @Sendable () -> Void
    ) {}

    func requestAuthorization() async -> Bool { true }

    func deliver(_ notification: TaskNotification) async {}
}
