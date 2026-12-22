@testable import Perry
import PerryBrain
import XCTest

final class CloudVoiceTests: XCTestCase {
    func testKeyShapesMapToProviders() {
        XCTAssertEqual(VoiceService.provider(forKey: "sk_" + String(repeating: "a1", count: 24)), .elevenLabs)
        XCTAssertEqual(VoiceService.provider(forKey: "sk_car_" + String(repeating: "Ab3", count: 8)), .cartesia)
        XCTAssertEqual(VoiceService.provider(forKey: "sk-proj-" + String(repeating: "xY9_", count: 10)), .openAI)
        XCTAssertNil(VoiceService.provider(forKey: "hello there"))
        XCTAssertNil(VoiceService.provider(forKey: "sk_short"))
    }

    func testRemovingAKeyTheKeychainWillNotDeleteThrowsAndLeavesTheKeyInPlace() throws {
        let backend = FlakyCredentialBackend()
        try backend.save("sk-proj-key", account: VoiceService.openAI.keyAccount)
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

    func testStreamYieldsAudioAndReportsRejectedKeys() async throws {
        let session = StubSpeechProtocol.session()
        StubSpeechProtocol.status = 200
        StubSpeechProtocol.body = Data(repeating: 7, count: 10_000)
        var received = Data()
        for try await chunk in CloudVoice(provider: .openAI, voiceID: "marin", key: "k", session: session).audio(for: "Hi.", previous: nil) {
            received.append(chunk)
        }
        XCTAssertEqual(received, StubSpeechProtocol.body)

        StubSpeechProtocol.status = 401
        StubSpeechProtocol.body = Data("{}".utf8)
        do {
            for try await _ in CloudVoice(provider: .elevenLabs, voiceID: "v", key: "bad", session: session).audio(for: "Hi.", previous: nil) {}
            XCTFail("a rejected key must throw")
        } catch {
            XCTAssertEqual(error.localizedDescription, "ElevenLabs did not accept the voice key.")
        }
    }

    func testElevenLabsVoicesParseAndPreferWarmPremades() {
        let json = Data(#"{"voices":[{"voice_id":"a","name":"Adam","labels":{"accent":"american"}},{"voice_id":"s","name":"Sarah - warm"}]}"#.utf8)
        let voices = VoiceService.elevenLabs.parseVoices(json)
        XCTAssertEqual(voices.map(\.id), ["a", "s"])
        XCTAssertEqual(voices.first?.detail, "american")
        XCTAssertEqual(VoiceService.elevenLabs.preferredVoice(in: voices)?.id, "s")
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

private struct ToneVoice: NeuralVoice {
    var spellsNumbers: Bool { false }
    func audio(for text: String, previous: String?) -> AsyncThrowingStream<Data, Error> {
        AsyncThrowingStream { continuation in
            continuation.yield(Data(repeating: 0, count: 24_000 * 2 / 5))
            continuation.finish()
        }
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

    func testFirstBufferIsPlayableEarlierThanSteadyState() {
        XCTAssertLessThan(PCMChunker.firstBytes, PCMChunker.steadyBytes)
        XCTAssertEqual(PCMChunker.firstBytes % 2, 0)
        var chunker = PCMChunker()
        XCTAssertNil(chunker.append(Data(count: PCMChunker.firstBytes - 2), minimum: PCMChunker.firstBytes))
        XCTAssertEqual(chunker.append(Data(count: 2), minimum: PCMChunker.firstBytes)?.count, PCMChunker.firstBytes)
        XCTAssertNil(chunker.append(Data(count: PCMChunker.steadyBytes - 2), minimum: PCMChunker.steadyBytes))
        XCTAssertEqual(chunker.append(Data(count: 2), minimum: PCMChunker.steadyBytes)?.count, PCMChunker.steadyBytes)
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

    func testAShortReplyStillFlushesOnFinish() {
        XCTAssertEqual(drain([Data([1, 2, 3])]) { _ in PCMChunker.steadyBytes }, [Data([1, 2])])
        XCTAssertEqual(drain([Data([1])]) { _ in PCMChunker.steadyBytes }, [])
    }
}

@MainActor
final class SpeechRouteKeyTests: XCTestCase {
    private func defaults() -> UserDefaults {
        let name = "perry.test.routekey.\(UUID().uuidString)"
        let suite = UserDefaults(suiteName: name)!
        addTeardownBlock { suite.removePersistentDomain(forName: name) }
        return suite
    }

    func testKeyChangesWhenLanguageVoiceRateEngineOrKeyChange() throws {
        let suite = defaults()
        let engine = SpeechEngineChoice.cloud(.openAI)
        let base = VoiceController.speechRouteKey(for: "en", engine: engine, defaults: suite)
        XCTAssertEqual(base, VoiceController.speechRouteKey(for: "en", engine: engine, defaults: suite))
        XCTAssertNotEqual(base, VoiceController.speechRouteKey(for: "fr", engine: engine, defaults: suite))
        XCTAssertNotEqual(base, VoiceController.speechRouteKey(for: "en", engine: .cloud(.elevenLabs), defaults: suite))
        XCTAssertNotEqual(base, VoiceController.speechRouteKey(for: "en", engine: .system, defaults: suite))

        suite.set("cedar", forKey: VoiceService.openAI.voicePreferenceKey)
        XCTAssertNotEqual(base, VoiceController.speechRouteKey(for: "en", engine: engine, defaults: suite))

        let withVoice = VoiceController.speechRouteKey(for: "en", engine: engine, defaults: suite)
        suite.set(1.3, forKey: PerryPreferences.$speechRate.key)
        XCTAssertNotEqual(withVoice, VoiceController.speechRouteKey(for: "en", engine: engine, defaults: suite))

        let backend = FlakyCredentialBackend()
        try backend.save("sk-proj-key", account: VoiceService.openAI.keyAccount)
        let before = VoiceController.speechRouteKey(for: "en", engine: engine, defaults: suite)
        try VoiceService.openAI.removeStoredKey(keychain: backend)
        XCTAssertNotEqual(before, VoiceController.speechRouteKey(for: "en", engine: engine, defaults: suite))
    }

    func testSavingANewKeyInvalidatesTheWarmedVoice() {
        let suite = defaults()
        let before = VoiceController.speechRouteKey(for: "en", engine: .cloud(.cartesia), defaults: suite)
        VoiceService.noteKeyChanged()
        XCTAssertNotEqual(before, VoiceController.speechRouteKey(for: "en", engine: .cloud(.cartesia), defaults: suite))
    }
}

final class PronunciationCacheTests: XCTestCase {
    func testReadsOnceThenFollowsTheFileWhenItChanges() throws {
        let directory = try directory()
        let cache = PronunciationCache()
        XCTAssertEqual(cache.entries(in: directory), [])
        XCTAssertEqual(cache.entries(in: nil), [])

        let store = PronunciationStore(directory: directory)
        try store.set(Pronunciation(written: "Hridya", spoken: "Hree-dya"))
        XCTAssertEqual(cache.entries(in: directory).map(\.written), ["Hridya"])

        try store.set(Pronunciation(written: "Perry", spoken: "Perry"))
        XCTAssertEqual(cache.entries(in: directory).map(\.written), ["Hridya", "Perry"])

        try store.remove(written: "Hridya")
        XCTAssertEqual(cache.entries(in: directory).map(\.written), ["Perry"])
    }

    func testAnotherDirectoryNeverReusesTheFirstOnesEntries() throws {
        let first = try directory(), second = try directory()
        try PronunciationStore(directory: first).set(Pronunciation(written: "Sam", spoken: "Sam"))
        let cache = PronunciationCache()
        XCTAssertEqual(cache.entries(in: first).map(\.written), ["Sam"])
        XCTAssertEqual(cache.entries(in: second), [])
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

    func testSpeechRequestsGiveUpOnAStalledFirstByte() {
        for provider in [VoiceService.elevenLabs, .openAI, .cartesia] {
            let request = provider.speechRequest(text: "Hi.", voiceID: "v", key: "k", previous: nil, speed: 1)
            XCTAssertLessThanOrEqual(request.timeoutInterval, 20, provider.name)
        }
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

    func testAnAbandonedKokoroRequestIsSkippedWithoutStartingTheHelper() async {
        let skipped = expectation(description: "skipped")
        KokoroHelper().synthesize(.init(text: "Hi.", voice: "af_heart", speed: 1), isCancelled: { true }) { result in
            if case .failure(let error) = result, error is CancellationError { skipped.fulfill() }
        }
        await fulfillment(of: [skipped], timeout: 5)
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

    func testAFailedVoiceSaysWhichWhyAndWhatPerryDidInstead() {
        let rejected = NeuralSpeechError(message: "OpenAI rejected the key.")
        XCTAssertEqual(
            VoiceController.voiceFailureMessage(engine: .cloud(.openAI), error: rejected, fallback: "Ava"),
            "\(VoiceService.openAI.name) couldn’t speak. OpenAI rejected the key. I’m using Ava for now."
        )
        XCTAssertEqual(
            VoiceController.voiceFailureMessage(engine: .kokoro, error: rejected, fallback: nil),
            "The voice on this Mac stopped working. This reply is in text."
        )
    }

    func testQueuedSentencesPlayThenReportIdle() async throws {
        let player = NeuralSpeechPlayer()
        let idle = expectation(description: "idle")
        player.onIdle = { idle.fulfill() }
        player.onError = { XCTFail($0) }
        player.enqueue("One.", voice: ToneVoice())
        player.enqueue("Two.", voice: ToneVoice())
        XCTAssertTrue(player.isSpeaking)
        await fulfillment(of: [idle], timeout: 5)
        XCTAssertFalse(player.isSpeaking)
    }

    func testStopSilencesWithoutIdleCallback() async throws {
        let player = NeuralSpeechPlayer()
        player.onIdle = { XCTFail("stop must not report a finished reply") }
        player.enqueue("One.", voice: ToneVoice())
        player.stop()
        XCTAssertFalse(player.isSpeaking)
        try await Task.sleep(for: .seconds(1))
    }
}

final class KokoroKeepAliveTests: XCTestCase {
    func testAHelperStartedOnlyToWarmIdlesOutSooner() {
        var keepAlive = KokoroKeepAlive()
        XCTAssertEqual(keepAlive.extend(now: 100, spoke: false), KokoroKeepAlive.afterWarm)
        XCTAssertLessThan(KokoroKeepAlive.afterWarm, KokoroKeepAlive.afterSpeech)
        XCTAssertEqual(keepAlive.extend(now: 100, spoke: true), KokoroKeepAlive.afterSpeech)
    }

    func testAWarmRequestNeverShortensTheWindowEarnedBySpeaking() {
        var keepAlive = KokoroKeepAlive()
        _ = keepAlive.extend(now: 100, spoke: true)
        let remaining = keepAlive.extend(now: 110, spoke: false)
        XCTAssertEqual(remaining, KokoroKeepAlive.afterSpeech - 10)
        XCTAssertEqual(keepAlive.deadline, 100 + KokoroKeepAlive.afterSpeech)
    }

    func testAWarmRequestPastTheDeadlineStartsAFreshShortWindow() {
        var keepAlive = KokoroKeepAlive()
        _ = keepAlive.extend(now: 0, spoke: true)
        let later = KokoroKeepAlive.afterSpeech + 5
        XCTAssertTrue(keepAlive.isExpired(now: later))
        XCTAssertEqual(keepAlive.extend(now: later, spoke: false), KokoroKeepAlive.afterWarm)
        XCTAssertFalse(keepAlive.isExpired(now: later))
    }

    func testExpiryIsExactAndAResetHelperHoldsNoWindow() {
        var keepAlive = KokoroKeepAlive()
        _ = keepAlive.extend(now: 50, spoke: false)
        XCTAssertFalse(keepAlive.isExpired(now: 50 + KokoroKeepAlive.afterWarm - 0.001))
        XCTAssertTrue(keepAlive.isExpired(now: 50 + KokoroKeepAlive.afterWarm))
        _ = keepAlive.extend(now: 50, spoke: true)
        keepAlive.reset()
        XCTAssertTrue(keepAlive.isExpired(now: 0), "a helper that exited must not carry its old window into the next one")
        XCTAssertEqual(keepAlive.extend(now: 0, spoke: false), KokoroKeepAlive.afterWarm)
    }
}
