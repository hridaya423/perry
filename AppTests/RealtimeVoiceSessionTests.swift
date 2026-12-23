import Foundation
import PerryCore
import XCTest
@testable import Perry

let responseRequestTokenPlaceholder = "__PERRY_RESPONSE_REQUEST_TOKEN__"
let firstResponseRequestTokenPlaceholder = "__PERRY_FIRST_RESPONSE_REQUEST_TOKEN__"

enum FixtureTransportError: Error, LocalizedError, Equatable, Sendable {
    case textSend
    case responseCancellation
    case audioSend

    var errorDescription: String? {
        switch self {
        case .textSend:
            return "Fixture text send failed."
        case .responseCancellation:
            return "Fixture response cancellation failed."
        case .audioSend:
            return "Fixture audio send failed."
        }
    }
}

@MainActor
final class RealtimeVoiceSessionTests: XCTestCase {
    func testOpenAIConnectionsUseTheCurrentInterfaceUnlessBetaIsChosen() {
        let openAI = URL(string: "wss://api.openai.com/v1/realtime")!
        let automatic = OpenAICompatibleRealtimeVoiceTransport.request(
            for: RealtimeVoiceConfiguration(endpoint: openAI, model: "gpt-realtime-2.1"), apiKey: "key"
        )
        XCTAssertNil(automatic.value(forHTTPHeaderField: "OpenAI-Beta"))
        XCTAssertEqual(automatic.value(forHTTPHeaderField: "Authorization"), "Bearer key")
        let beta = OpenAICompatibleRealtimeVoiceTransport.request(
            for: RealtimeVoiceConfiguration(endpoint: openAI, model: "gpt-realtime-2.1", protocolMode: .openAIBeta), apiKey: "key"
        )
        XCTAssertEqual(beta.value(forHTTPHeaderField: "OpenAI-Beta"), "realtime=v1")
    }

    func testProviderJSONKeepsLateTranscriptsBoundToTheirOriginalUtterance() async throws {
        let transport = OpenAICompatibleRealtimeVoiceTransport(
            configuration: RealtimeVoiceConfiguration(endpoint: URL(string: "wss://example.invalid")!, model: "test"),
            apiKey: "fixture"
        )
        let oldTag = RealtimeVoicePacketTag(sessionID: 1, utteranceGeneration: 1)
        let newTag = RealtimeVoicePacketTag(sessionID: 1, utteranceGeneration: 2)
        try await transport.prepareCommitFixture(tag: oldTag)
        try await transport.prepareCommitFixture(tag: newTag)
        for json in [
            #"{"type":"input_audio_buffer.committed","item_id":"old"}"#,
            #"{"type":"input_audio_buffer.committed","item_id":"old"}"#,
            #"{"type":"input_audio_buffer.committed","item_id":"new"}"#,
        ] {
            let event = try await transport.decodeEvent(Data(json.utf8))
            XCTAssertEqual(event, .ignored)
        }
        let oldFinal = try await transport.decodeEvent(Data(
            #"{"type":"conversation.item.input_audio_transcription.completed","item_id":"old","transcript":"old command"}"#.utf8
        ))
        let newDelta = try await transport.decodeEvent(Data(
            #"{"type":"conversation.item.input_audio_transcription.delta","item_id":"new","delta":"new"}"#.utf8
        ))
        let newFinal = try await transport.decodeEvent(Data(
            #"{"type":"conversation.item.input_audio_transcription.completed","item_id":"new","transcript":"new command"}"#.utf8
        ))

        XCTAssertEqual(oldFinal, .transcriptFinal("old command", correlation: .matched(oldTag)))
        XCTAssertEqual(newDelta, .transcriptDelta("new", correlation: .matched(newTag)))
        XCTAssertEqual(newFinal, .transcriptFinal("new command", correlation: .matched(newTag)))
        let barrier = RealtimeVoiceCommitBarrier()
        barrier.advance(to: newTag)
        for event in [oldFinal, newFinal, newFinal] {
            guard case .transcriptFinal(let text, .matched(let tag)) = event else {
                XCTFail("Expected correlated final")
                continue
            }
            let result = barrier.offerTranscript(text, source: .realtime, tag: tag)
            if case .committed = result { XCTFail("Dispatched before local input commit") }
        }
        let commit = try XCTUnwrap(barrier.markInputCommitted(newTag))
        XCTAssertEqual(commit.text, "new command")
        XCTAssertEqual(barrier.dispatch(commit), .dispatched)
        XCTAssertNil(barrier.markInputCommitted(newTag))
    }

    func testPushToTalkDisablesAutomaticAudioCommitsInEveryProtocol() async throws {
        for mode in [RealtimeVoiceProtocolMode.openAIGA, .openAIBeta, .compatible, .automatic] {
            let configuration = RealtimeVoiceConfiguration(
                endpoint: URL(string: "wss://api.openai.com/v1/realtime")!,
                model: "test",
                protocolMode: mode
            )
            let transport = OpenAICompatibleRealtimeVoiceTransport(configuration: configuration, apiKey: "fixture")
            let payload = await transport.sessionUpdatePayload()
            let encoded = try JSONSerialization.data(withJSONObject: payload)
            let decoded = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
            XCTAssertEqual(decoded["type"] as? String, "session.update")
            let session = try XCTUnwrap(decoded["session"] as? [String: Any])
            if mode == .openAIGA || mode == .automatic {
                let audio = try XCTUnwrap(session["audio"] as? [String: Any])
                let input = try XCTUnwrap(audio["input"] as? [String: Any])
                XCTAssertTrue(input["turn_detection"] is NSNull, "\(mode) must commit only on release")
                XCTAssertNotNil(input["transcription"])
            } else {
                XCTAssertTrue(session["turn_detection"] is NSNull, "\(mode) must commit only on release")
                XCTAssertNotNil(session["input_audio_transcription"])
            }
        }
    }

    func testCommitBarrierDoesNotDispatchDuplicateAcknowledgementOrFinalTranscript() throws {
        let barrier = RealtimeVoiceCommitBarrier()
        let tag = RealtimeVoicePacketTag(sessionID: 4, utteranceGeneration: 9)
        barrier.advance(to: tag)

        XCTAssertEqual(
            barrier.offerTranscript("first", source: .realtime, tag: tag),
            .pending
        )
        let commit = try XCTUnwrap(barrier.markInputCommitted(tag))
        XCTAssertEqual(barrier.dispatch(commit), .dispatched)
        XCTAssertNil(barrier.markInputCommitted(tag))
        XCTAssertEqual(
            barrier.offerTranscript("duplicate", source: .realtime, tag: tag),
            .duplicate
        )
        XCTAssertEqual(barrier.dispatch(commit), .duplicate)
    }

    func testReleaseBeforeConnectionCompletesDoesNotStartRecording() async {
        let failed = expectation(description: "Released input rejected")
        let gate = SendGate()
        let transport = ConnectionFixture(gate: gate)
        var errors: [String] = []
        let session = RealtimeVoiceSession(
            configuration: RealtimeVoiceConfiguration(endpoint: URL(string: "wss://example.invalid")!, model: "test"),
            apiKey: "fixture",
            transport: transport
        ) { event in
            if case .error(let message) = event {
                errors.append(message)
                failed.fulfill()
            }
            if case .sessionReady = event { XCTFail("Released input became ready") }
        }
        session.start()
        session.finishInput()
        await gate.open()
        await fulfillment(of: [failed], timeout: 2)

        XCTAssertEqual(errors, [RealtimeVoiceError.emptyInput.localizedDescription])
        XCTAssertEqual(session.state, .idle)
        let received = await transport.receiveCount
        XCTAssertEqual(received, 0)
    }

    func testConnectCompletingAfterStopNeverStartsAudio() async {
        let gate = SendGate()
        let transport = ConnectionFixture(gate: gate)
        var audioStarts = 0
        let session = RealtimeVoiceSession(
            configuration: RealtimeVoiceConfiguration(endpoint: URL(string: "wss://example.invalid")!, model: "test"),
            apiKey: "fixture",
            transport: transport
        ) { _ in }
        defer { session.stop() }
        session.audioStartOverrideForTesting = { audioStarts += 1 }

        session.start()
        let blocked = await gate.waitUntilBlocked()
        XCTAssertTrue(blocked)
        session.stop()
        await gate.open()
        try? await Task.sleep(for: .milliseconds(100))

        XCTAssertEqual(audioStarts, 0)
        XCTAssertEqual(session.state, .idle)
    }

    func testPlaintextRemoteVoiceEndpointIsRejectedBeforeConnecting() async {
        let configuration = RealtimeVoiceConfiguration(
            endpoint: URL(string: "ws://api.example.com/realtime")!,
            model: "test"
        )
        let transport = OpenAICompatibleRealtimeVoiceTransport(configuration: configuration, apiKey: "secret")

        do {
            try await transport.connect()
            XCTFail("expected unsafe endpoint to fail")
        } catch let error as NetworkEndpointError {
            XCTAssertEqual(error, .insecureRemoteEndpoint)
        } catch {
            XCTFail("unexpected error: \(error)")
        }
    }
}
