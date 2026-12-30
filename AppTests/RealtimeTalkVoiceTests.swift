import PerryBrain
import XCTest
@testable import Perry

@MainActor
final class RealtimeTalkVoiceTests: XCTestCase {
    private let endpoint = URL(string: "wss://example.invalid")!

    private func makeVoice(
        transport: ResponseStreamFixture,
        connectBudget: TimeInterval = 2
    ) -> RealtimeTalkVoice {
        RealtimeTalkVoice(
            configuration: RealtimeVoiceConfiguration(endpoint: endpoint, model: "test"),
            apiKey: "fixture",
            makeTransport: { transport },
            fallbackInput: RecordingTalkInput(),
            fallbackOutput: RecordingTalkOutput(),
            connectBudget: connectBudget,
            finalizeBudget: 2
        )
    }

    func testTranscribeOnlyCommitPublishesTranscriptWithoutResponse() async throws {
        try await checkTranscript(
            #"{"type":"conversation.item.input_audio_transcription.completed","item_id":"item_a","transcript":"click save"}"#,
            expected: .transcriptFinal("click save")
        )
        for frame in [
            #"{"type":"conversation.item.input_audio_transcription.failed","item_id":"item_a"}"#,
            #"{"type":"conversation.item.input_audio_transcription.completed","item_id":"item_a","transcript":""}"#,
        ] {
            try await checkTranscript(frame, expected: .error(RealtimeVoiceError.emptyInput.localizedDescription))
        }
    }

    private func checkTranscript(_ frame: String, expected: RealtimeVoiceEvent) async throws {
        let firstCommitGate = SendGate()
        let configuration = RealtimeVoiceConfiguration(endpoint: endpoint, model: "test")
        let transport = ResponseStreamFixture(
            configuration: configuration,
            frames: [
                #"{"type":"input_audio_buffer.committed","item_id":"item_a"}"#,
                frame,
            ],
            acceptsFinishInput: true,
            acceptsAudio: true,
            receiveGates: [0: firstCommitGate]
        )
        var events: [RealtimeVoiceEvent] = []
        let session = RealtimeVoiceSession(
            configuration: configuration,
            apiKey: "fixture",
            transport: transport,
            onEvent: { events.append($0) }
        )
        defer { session.stop() }

        session.beginEmptyInputFixture()
        let ingress = RealtimeVoiceAudioIngress(capacity: 1)
        session.installAudioIngressFixtureForTesting(ingress)
        ingress.yield(RealtimeVoiceAudioPacket(data: Data([1, 0]), sessionID: 1, utteranceGeneration: 1))
        let audioLanded = await transport.waitUntilAudioCount(1, timeout: .seconds(1))
        XCTAssertTrue(audioLanded)

        let receiverTask = Task { await session.receiveCurrentFixtureEvents() }
        session.finishInputTranscribing()
        let commitLanded = await transport.waitUntilOperationCount(1)
        XCTAssertTrue(commitLanded)
        await firstCommitGate.open()
        await receiverTask.value

        let operations = await transport.operationLog()
        let tag = RealtimeVoicePacketTag(sessionID: 1, utteranceGeneration: 1)
        XCTAssertEqual(operations, [.commitInput(tag)])
        XCTAssertEqual(events, [expected])
        XCTAssertEqual(session.state, .listening)
    }

    func testRealtimeOutputQueuesTheNextSentenceUntilTheFirstFinishes() async throws {
        let finishGate = SendGate()
        let transport = ResponseStreamFixture(
            configuration: RealtimeVoiceConfiguration(endpoint: endpoint, model: "test"),
            frames: [
                #"{"type":"response.created","response":{"id":"first","metadata":{"\#(RealtimeVoiceResponseRequest.metadataKey)":"\#(responseRequestTokenPlaceholder)"}}}"#,
                #"{"type":"response.done","response":{"id":"first","status":"completed"}}"#,
            ],
            acceptsText: true,
            receiveGates: [1: finishGate]
        )
        let voice = makeVoice(transport: transport)
        defer { voice.session.stop() }
        voice.session.beginEmptyInputFixture()
        voice.session.audioStartOverrideForTesting = {}

        try await voice.input.start()
        voice.output.speak("First sentence.")
        voice.output.speak("Second sentence.")
        let firstLanded = await transport.waitUntilRequestCount(1)
        XCTAssertTrue(firstLanded)

        let receiverTask = Task { await voice.session.receiveCurrentFixtureEvents() }
        let finishBlocked = await finishGate.waitUntilBlocked()
        XCTAssertTrue(finishBlocked)
        let early = await transport.operationLog()
        XCTAssertEqual(early, [.sendText("First sentence.")])
        XCTAssertTrue(voice.output.isSpeaking)

        await finishGate.open()
        await receiverTask.value
        let secondSent = await transport.waitUntilRequestCount(2)
        XCTAssertTrue(secondSent)
        let operations = await transport.operationLog()
        XCTAssertEqual(operations, [.sendText("First sentence."), .sendText("Second sentence.")])
    }

    func testInterruptCutsOffBufferedSpeechAfterTheServerFinishes() async throws {
        let transport = ResponseStreamFixture(
            configuration: RealtimeVoiceConfiguration(endpoint: endpoint, model: "test"),
            frames: [
                #"{"type":"response.created","response":{"id":"first","metadata":{"\#(RealtimeVoiceResponseRequest.metadataKey)":"\#(responseRequestTokenPlaceholder)"}}}"#,
                #"{"type":"response.output_audio.delta","response_id":"first","delta":"AQACAAMA"}"#,
                #"{"type":"response.done","response":{"id":"first","status":"completed"}}"#,
            ],
            acceptsText: true
        )
        let voice = makeVoice(transport: transport)
        defer { voice.session.stop() }
        voice.session.beginEmptyInputFixture()
        voice.session.audioStartOverrideForTesting = {}
        var played: (() -> Void)?
        voice.session.outputScheduleOverrideForTesting = { _, callback in played = callback }

        try await voice.input.start()
        voice.output.speak("Still playing.")
        let started = await transport.waitUntilRequestCount(1)
        XCTAssertTrue(started)
        await voice.session.receiveCurrentFixtureEvents()
        let finish = try XCTUnwrap(played)
        XCTAssertTrue(voice.output.isSpeaking)
        voice.output.shutUp()
        XCTAssertFalse(voice.output.isSpeaking)
        finish()
        XCTAssertFalse(voice.output.isSpeaking)
    }

    func testInputFallsBackWhenSessionCannotListen() async throws {
        let gate = SendGate()
        let blocked = ConnectionFixture(gate: gate)
        let fallback = RecordingTalkInput()
        let voice = RealtimeTalkVoice(
            configuration: RealtimeVoiceConfiguration(endpoint: endpoint, model: "test"),
            apiKey: "fixture",
            makeTransport: { blocked },
            fallbackInput: fallback,
            connectBudget: 0.2,
            finalizeBudget: 0.5
        )
        defer { voice.session.stop() }

        try await voice.input.start()
        let starts = fallback.startCount()
        XCTAssertEqual(starts, 1)
        XCTAssertFalse(voice.input.isUsingRealtime)
        await gate.open()
    }

    func testSilentHoldSettlesEmptyWithoutCommitting() async throws {
        let transport = ResponseStreamFixture(
            configuration: RealtimeVoiceConfiguration(endpoint: endpoint, model: "test"),
            frames: [],
            acceptsAudio: true
        )
        let voice = makeVoice(transport: transport)
        defer { voice.session.stop() }
        voice.session.beginEmptyInputFixture()
        voice.session.audioStartOverrideForTesting = {}

        try await voice.input.start()
        let result = await voice.input.finalize()
        XCTAssertEqual(result.transcript, "")
        XCTAssertTrue(result.words.isEmpty)
        let operations = await transport.operationLog()
        XCTAssertTrue(operations.isEmpty)
        XCTAssertEqual(voice.session.state, .listening)
    }
}

@MainActor
private final class RecordingTalkInput: TalkSpeechInput {
    private(set) var starts = 0
    func start() async throws { starts += 1 }
    func startCount() -> Int { starts }
    func finalize() async -> (transcript: String, words: [SpokenWord]) { ("fallback", []) }
    func cancel() {}
}

@MainActor
private final class RecordingTalkOutput: TalkSpeechOutput {
    var isSpeaking: Bool { false }
    func speak(_ sentence: String) {}
    func shutUp() {}
}
