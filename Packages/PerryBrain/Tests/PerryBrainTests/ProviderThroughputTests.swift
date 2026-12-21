import Foundation
import XCTest
@testable import PerryBrain

final class ProviderThroughputTests: XCTestCase {
    private func lines(_ chunks: [Data]) -> [String] {
        var splitter = LineSplitter()
        var out = chunks.flatMap { splitter.feed($0) }
        if let tail = splitter.finish() { out.append(tail) }
        return out
    }

    func testSplitterKeepsMultibyteCharactersAndCRLFAcrossAnyChunkBoundary() {
        let wire = Data("data: café 🦦\r\n\r\ndata: second\n\ndata: third\r\rdata: tail".utf8)
        let expected = ["data: café 🦦", "", "data: second", "", "data: third", "", "data: tail"]
        XCTAssertEqual(lines([wire]), expected)
        for size in 1...wire.count {
            let chunks = stride(from: 0, to: wire.count, by: size).map { wire[$0..<min($0 + size, wire.count)] }
            XCTAssertEqual(lines(chunks.map { Data($0) }), expected, "chunk size \(size)")
        }
    }

    func testSplitterWorksOnSlicesWithNonZeroStartIndex() {
        let wire = Data("xxdata: a\ndata: b\n".utf8)
        XCTAssertEqual(lines([wire.dropFirst(2)]), ["data: a", "data: b"])
    }

    func testSplitterDropsNothingAtTheEndOfTheStream() {
        XCTAssertEqual(lines([Data("a\nb".utf8)]), ["a", "b"])
        XCTAssertEqual(lines([Data("a\n".utf8)]), ["a"])
        XCTAssertEqual(lines([]), [])
        XCTAssertEqual(lines([Data("\n\n".utf8)]), ["", ""])
    }

    func testURLSessionStreamsFragmentedChunksInOrder() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [FragmentedProtocol.self]
        let session = URLSession(configuration: configuration)
        defer { session.invalidateAndCancel() }
        let transport = URLSessionLineStreaming(session: session)
        let (response, stream) = try await transport.lines(for: URLRequest(url: URL(string: "https://fixture.invalid/chunks")!))
        XCTAssertEqual(response.statusCode, 200)
        var received: [String] = []
        for try await line in stream { received.append(line) }
        XCTAssertEqual(received, ["data: café 🦦", "", "data: two", "", "data: tail"])
    }

    func testCancellingTheConsumerStopsTheRequest() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [FragmentedProtocol.self]
        let session = URLSession(configuration: configuration)
        defer { session.invalidateAndCancel() }
        FragmentedProtocol.stopped.reset()
        let transport = URLSessionLineStreaming(session: session)
        var request = URLRequest(url: URL(string: "https://fixture.invalid/hang")!)
        request.timeoutInterval = 30
        let (_, stream) = try await transport.lines(for: request)
        let consumer = Task { () -> [String] in
            var got: [String] = []
            for try await line in stream { got.append(line) }
            return got
        }
        try await Task.sleep(for: .milliseconds(100))
        consumer.cancel()
        _ = try? await consumer.value
        let deadline = Date().addingTimeInterval(2)
        while !FragmentedProtocol.stopped.value, Date() < deadline { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(FragmentedProtocol.stopped.value)
    }

    func testReferenceDeltaAddsFactsButNeverKeepsAForgottenOne() throws {
        XCTAssertEqual(CodexReference.delta(sent: "", now: "")?.text, "")
        XCTAssertEqual(CodexReference.delta(sent: "a\nb", now: "b\na")?.text, "")
        let first = try XCTUnwrap(CodexReference.delta(sent: "", now: "Home is Oslo\nPet is Miso")?.text)
        XCTAssertTrue(first.contains("Home is Oslo") && first.contains("Pet is Miso"))
        let added = try XCTUnwrap(CodexReference.delta(sent: "Home is Oslo", now: "Home is Oslo\nPet is Miso")?.text)
        XCTAssertTrue(added.contains("Pet is Miso"))
        XCTAssertFalse(added.contains("Oslo"))
        XCTAssertNil(CodexReference.delta(sent: "Home is Oslo\nPet is Miso", now: "Pet is Miso"), "a deleted memory must not stay in the thread")
        XCTAssertNil(CodexReference.delta(sent: "Home is Oslo", now: "Home is Bergen"), "an edited memory is a removal plus an addition")
    }

    func testSystemSplitsAtTheFirstMarkerSoReferenceTextCannotJoinThePolicy() {
        var request = ModelRequest(system: "policy", messages: [])
        XCTAssertEqual(request.stableSystem, "policy")
        XCTAssertEqual(request.referenceData, "")
        request.system = "policy\n\(ModelRequest.referenceMarker)\nfact one\n\(ModelRequest.referenceMarker)\nfact two"
        XCTAssertEqual(request.stableSystem, "policy")
        XCTAssertTrue(request.referenceData.hasPrefix("fact one"))
        XCTAssertTrue(request.referenceData.contains("fact two"))
    }

    func testRedactionKeepsThePolicyBeforeTheMarkerAndRedactsTheReference() {
        let redactor = Redactor(knownNames: ["Jonathan"])
        var request = ModelRequest(system: "policy\n\(ModelRequest.referenceMarker)\nJonathan likes tea", messages: [])
        request = RedactingProvider.redacted(request, with: redactor)
        XCTAssertTrue(request.stableSystem.hasPrefix("policy"))
        XCTAssertTrue(request.stableSystem.contains(PersonalDetails.note))
        XCTAssertFalse(request.referenceData.contains("Jonathan"))
        XCTAssertTrue(request.referenceData.contains("likes tea"))
        let plain = RedactingProvider.redacted(ModelRequest(system: "policy", messages: []), with: redactor)
        XCTAssertEqual(plain.system, "policy\n\n" + PersonalDetails.note)
    }

    func testOldScreensKeepTheirImagesLongerWhenTheProviderCachesThePrefix() {
        let screen = ModelContentPart.image(data: Data([1]), mimeType: "image/jpeg")
        var messages: [ModelMessage] = [.user([.text("goal")])]
        for index in 0..<5 {
            messages.append(.assistant(text: "", toolCalls: [ToolCall(id: "c\(index)", name: "screen.observe", arguments: .object([:]))]))
            messages.append(.toolResult(callID: "c\(index)", content: [.text("view"), screen], isError: false))
        }
        func imageCount(_ messages: [ModelMessage]) -> Int {
            messages.reduce(0) { count, message in
                guard case .toolResult(_, let parts, _) = message else { return count }
                return count + parts.filter { if case .image = $0 { true } else { false } }.count
            }
        }
        var strict = messages
        AgentLoop.trimStaleObservations(&strict)
        XCTAssertEqual(imageCount(strict), 2)

        var relaxed = Array(messages.prefix(1 + 2 * 4))
        AgentLoop.trimStaleObservations(&relaxed, slack: AgentLoop.cacheFriendlyImageSlack)
        XCTAssertEqual(imageCount(relaxed), 4, "four screens fit inside the slack, so the cached prefix is untouched")
        relaxed = messages
        AgentLoop.trimStaleObservations(&relaxed, slack: AgentLoop.cacheFriendlyImageSlack)
        XCTAssertEqual(imageCount(relaxed), 2, "past the slack the older screens go in one batch")
    }
}

private final class StopFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var flag = false
    var value: Bool { lock.withLock { flag } }
    func set() { lock.withLock { flag = true } }
    func reset() { lock.withLock { flag = false } }
}

private final class FragmentedProtocol: URLProtocol {
    static let stopped = StopFlag()
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "text/event-stream"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        let wire = Array("data: café 🦦\r\n\r\ndata: two\n\ndata: tail".utf8)
        let cuts = [0, 10, 14, 17, 20, wire.count]
        let first = wire.firstIndex(of: 0x0D) ?? 0
        let points = Set(cuts + [first + 1]).sorted()
        for (start, end) in zip(points, points.dropFirst()) {
            client?.urlProtocol(self, didLoad: Data(wire[start..<end]))
        }
        if request.url?.path == "/hang" { return }
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() { Self.stopped.set() }
}
