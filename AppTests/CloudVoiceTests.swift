@testable import Perry
import AVFoundation
import PerryBrain
import XCTest

final class CloudVoiceTests: XCTestCase {
    func testRemovingAKeyTheKeychainWillNotDeleteThrowsAndLeavesTheKeyInPlace() throws {
        let backend = FlakyCredentialBackend()
        backend.save("sk-proj-key", account: VoiceService.openAI.keyAccount)
        backend.refuse(deletes: true)

        XCTAssertThrowsError(try VoiceService.openAI.removeStoredKey(keychain: backend))
        XCTAssertEqual(backend.accounts, [VoiceService.openAI.keyAccount])

        backend.refuse()
        try VoiceService.openAI.removeStoredKey(keychain: backend)
        XCTAssertEqual(backend.accounts, [])
    }

    func testRequestsAskForRawPCMAt24kHz() throws {
        let eleven = VoiceService.elevenLabs.speechRequest(text: "Hi.", voiceID: "v1", key: "k", previous: "Before.", speed: 1)
        XCTAssertEqual(eleven.url?.absoluteString, "https://api.elevenlabs.io/v1/text-to-speech/v1/stream?output_format=pcm_24000")
        XCTAssertEqual(eleven.value(forHTTPHeaderField: "xi-api-key"), "k")
        let elevenBody = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(eleven.httpBody)) as? [String: Any])
        XCTAssertEqual(elevenBody["model_id"] as? String, "eleven_flash_v2_5")
        XCTAssertEqual(elevenBody["previous_text"] as? String, "Before.")

        let openAI = VoiceService.openAI.speechRequest(text: "Hi.", voiceID: "marin", key: "k", previous: nil, speed: 1)
        let openAIBody = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(openAI.httpBody)) as? [String: Any])
        XCTAssertEqual(openAIBody["response_format"] as? String, "pcm")
        XCTAssertEqual(openAI.value(forHTTPHeaderField: "Authorization"), "Bearer k")

        let cartesia = VoiceService.cartesia.speechRequest(text: "Hi.", voiceID: "c1", key: "k", previous: nil, speed: 1)
        let cartesiaBody = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(cartesia.httpBody)) as? [String: Any])
        let format = try XCTUnwrap(cartesiaBody["output_format"] as? [String: Any])
        XCTAssertEqual(format["encoding"] as? String, "pcm_s16le")
        XCTAssertEqual(format["sample_rate"] as? Int, 24_000)
        XCTAssertNotNil(cartesia.value(forHTTPHeaderField: "Cartesia-Version"))
    }
}

final class StubSpeechProtocol: URLProtocol {
    nonisolated(unsafe) static var status = 200
    nonisolated(unsafe) static var body = Data()

    static func session() -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [StubSpeechProtocol.self]
        return URLSession(configuration: configuration)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let response = HTTPURLResponse(url: request.url!, statusCode: Self.status, httpVersion: nil, headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Self.body)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

private final class UnhurriedProtocol: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var answers = false
    nonisolated(unsafe) static var requests = 0

    static func voice(answers: Bool) -> CloudVoice {
        Self.answers = answers
        requests = 0
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [UnhurriedProtocol.self]
        return CloudVoice(provider: .elevenLabs, voiceID: "v", key: "k",
                          session: URLSession(configuration: configuration), patience: 0.5)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.requests += 1
        guard Self.answers else { return }
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "audio/pcm"])!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(count: 2))
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.7) { [self] in
            client?.urlProtocol(self, didLoad: Data(count: 2))
            client?.urlProtocolDidFinishLoading(self)
        }
    }

    override func stopLoading() {}
}

@MainActor
final class SilentCloudVoiceTests: XCTestCase {
    func testAVoiceThatNeverAnswersIsGivenUpOnForTheRestOfTheReply() async throws {
        let player = NeuralSpeechPlayer()
        let voice = UnhurriedProtocol.voice(answers: false)
        let handed = expectation(description: "both sentences handed back")
        var sentences: [String] = []
        player.onFailure = { text, _ in
            sentences.append(text)
            if sentences.count == 2 { handed.fulfill() }
        }
        player.enqueue("One.", voice: voice)
        player.enqueue("Two.", voice: voice)
        await fulfillment(of: [handed], timeout: 1.2)
        XCTAssertEqual(sentences, ["One.", "Two."])
        XCTAssertEqual(UnhurriedProtocol.requests, 1)
    }

    func testAVoiceThatHasStartedIsNotCutOffForBeingSlow() async throws {
        var bytes = 0
        for try await chunk in UnhurriedProtocol.voice(answers: true).audio(for: "One.", previous: nil) { bytes += chunk.count }
        XCTAssertEqual(bytes, 4)
    }
}

private struct CrashingVoice: NeuralVoice {
    var spellsNumbers: Bool { false }
    func audio(for text: String, previous: String?) -> AsyncThrowingStream<Data, Error> {
        AsyncThrowingStream { $0.finish(throwing: NeuralSpeechError(message: "The local voice stopped unexpectedly.")) }
    }
}

final class PCMChunkerTests: XCTestCase {
    private func drain(_ pieces: [Data], minimum: (Int) -> Int) -> [Data] {
        var chunker = PCMChunker()
        var out: [Data] = []
        for (index, piece) in pieces.enumerated() {
            if let pcm = chunker.append(piece, minimum: minimum(index)) { out.append(pcm) }
        }
        if let tail = chunker.finish() { out.append(tail) }
        return out
    }

    func testSplitDeliveryReassemblesTheSameSamplesInOrder() {
        let source = Data((0..<20_001).map { UInt8(truncatingIfNeeded: $0 &* 7) })
        for size in [1, 2, 3, 1_023, 4_799, 4_801, 20_001] {
            let pieces = stride(from: 0, to: source.count, by: size).map { source[$0..<min($0 + size, source.count)] }.map(Data.init)
            let out = drain(pieces) { $0 == 0 ? PCMChunker.firstBytes : PCMChunker.steadyBytes }
            XCTAssertTrue(out.allSatisfy { $0.count % 2 == 0 && !$0.isEmpty }, "size \(size)")
            XCTAssertEqual(out.reduce(Data(), +), source.prefix(20_000), "size \(size)")
        }
    }
}

private final class CountingProtocol: URLProtocol {
    nonisolated(unsafe) static var onRequest: ((URLRequest) -> Void)?

    static func session() -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [CountingProtocol.self]
        return URLSession(configuration: configuration)
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.onRequest?(request)
        client?.urlProtocol(self, didReceive: HTTPURLResponse(url: request.url!, statusCode: 404, httpVersion: nil, headerFields: nil)!, cacheStoragePolicy: .notAllowed)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

final class CloudConnectionWarmTests: XCTestCase {
    override func tearDown() {
        CountingProtocol.onRequest = nil
        super.tearDown()
    }

    func testWarmingSendsNoKeyOrTextAndIsThrottled() async throws {
        let sent = expectation(description: "one warm request")
        let lock = NSLock()
        nonisolated(unsafe) var requests: [URLRequest] = []
        CountingProtocol.onRequest = { request in
            lock.withLock { requests.append(request) }
            sent.fulfill()
        }
        let session = CountingProtocol.session()
        let start = Date(timeIntervalSinceNow: 5_000_000)
        VoiceService.cartesia.warmConnection(session: session, now: start)
        VoiceService.cartesia.warmConnection(session: session, now: start.addingTimeInterval(5))
        await fulfillment(of: [sent], timeout: 5)
        try await Task.sleep(for: .milliseconds(200))
        let first = lock.withLock { requests }
        XCTAssertEqual(first.count, 1)
        XCTAssertEqual(first.first?.httpMethod, "HEAD")
        XCTAssertEqual(first.first?.url?.host, "api.cartesia.ai")
        XCTAssertNil(first.first?.httpBody)
        XCTAssertNil(first.first?.value(forHTTPHeaderField: "Authorization"))

        let again = expectation(description: "warm again after the window")
        CountingProtocol.onRequest = { _ in again.fulfill() }
        VoiceService.cartesia.warmConnection(session: session, now: start.addingTimeInterval(30))
        await fulfillment(of: [again], timeout: 5)
    }
}

private struct HangingVoice: NeuralVoice {
    let abandoned: XCTestExpectation
    var started: XCTestExpectation?
    var spellsNumbers: Bool { false }
    func audio(for text: String, previous: String?) -> AsyncThrowingStream<Data, Error> {
        let abandoned = abandoned
        started?.fulfill()
        return AsyncThrowingStream { $0.onTermination = { _ in abandoned.fulfill() } }
    }
}

private struct ToneVoice: NeuralVoice {
    var spellsNumbers: Bool { false }
    func audio(for text: String, previous: String?) -> AsyncThrowingStream<Data, Error> {
        AsyncThrowingStream { stream in
            let samples = [Int16](repeating: 4096, count: 4800) + [Int16](repeating: 8192, count: 2400)
            stream.yield(samples.withUnsafeBytes { Data($0) })
            stream.finish()
        }
    }
}

@MainActor
final class NeuralSpeechPlayerTests: XCTestCase {
    func testStopAbandonsTheClauseBeingSynthesizedAndNeverStartsTheNext() async throws {
        let player = NeuralSpeechPlayer()
        let started = expectation(description: "first clause requested exactly once")
        let abandoned = expectation(description: "first stream abandoned")
        let voice = HangingVoice(abandoned: abandoned, started: started)
        player.enqueue("One.", voice: voice, routeKey: "a")
        player.enqueue("Two.", voice: voice, routeKey: "a")
        XCTAssertNotNil(player.activeVoice(forRouteKey: "a"))
        XCTAssertNil(player.activeVoice(forRouteKey: "b"), "a changed route must not reuse the voice already playing")
        await fulfillment(of: [started], timeout: 5)
        player.stop()
        XCTAssertNil(player.activeVoice(forRouteKey: "a"))
        await fulfillment(of: [abandoned], timeout: 5)
        try await Task.sleep(for: .milliseconds(300))
    }

    /// A headset that changes mode, or sound that moves to another device, stops the engine in the middle of a sentence.
    func testSpeechCarriesOnAfterTheSoundMovesToAnotherDevice() async throws {
        let player = NeuralSpeechPlayer()
        let engine = player.engine, format = NeuralSpeechPlayer.format
        try engine.enableManualRenderingMode(.offline, format: format, maximumFrameCount: 1200)
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1200))
        let scheduled = expectation(description: "speech queued")
        let finished = expectation(description: "said to the end")
        player.onScheduled = { scheduled.fulfill() }
        player.onIdle = { finished.fulfill() }
        player.enqueue("One.", voice: ToneVoice())
        await fulfillment(of: [scheduled], timeout: 1)
        XCTAssertEqual(try engine.renderOffline(1200, to: buffer), .success)
        XCTAssertEqual(buffer.floatChannelData?[0][100], 0.125)
        engine.stop()
        NotificationCenter.default.post(name: .AVAudioEngineConfigurationChange, object: engine)
        var tail = 0
        let deadline = ContinuousClock.now + .milliseconds(800)
        while player.isSpeaking, ContinuousClock.now < deadline {
            if engine.isRunning, try engine.renderOffline(1200, to: buffer) == .success,
               let samples = buffer.floatChannelData?[0] {
                tail += UnsafeBufferPointer(start: samples, count: Int(buffer.frameLength)).count { $0 == 0.25 }
            }
            try await Task.sleep(for: .milliseconds(1))
        }
        XCTAssertEqual(tail, 2400, "the end of the sentence was dropped or repeated")
        await fulfillment(of: [finished], timeout: 0.2)
        XCTAssertFalse(player.isSpeaking)
    }

    func testAFailedSentenceIsHandedBackToBeSpokenAnotherWay() async throws {
        let player = NeuralSpeechPlayer()
        let handed = expectation(description: "handed back")
        player.onFailure = { text, _ in
            XCTAssertEqual(text, "Did I say your name right?")
            handed.fulfill()
        }
        player.enqueue("Did I say your name right?", voice: CrashingVoice())
        await fulfillment(of: [handed], timeout: 5)
    }
}
