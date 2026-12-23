import Foundation
@testable import PerryBrain
import XCTest

final class LocalServerDiscoveryTests: XCTestCase {
    private func fetcher(returning body: String, for host: String) -> LocalServerDiscovery.Fetcher {
        { request in
            guard request.url?.host == host else {
                throw URLError(.cannotConnectToHost)
            }
            let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: nil)!
            return (Data(body.utf8), response)
        }
    }

    private func fetcher(failingForAll: Bool) -> LocalServerDiscovery.Fetcher {
        { _ in throw URLError(.cannotConnectToHost) }
    }

    func testOllamaDiscovery() async throws {
        let discovery = LocalServerDiscovery(fetch: fetcher(returning: #"{"models":[{"name":"llama3.2-vision:latest","details":{"families":["mllama"]}},{"name":"qwen3:latest","details":{"families":["qwen3"]}}]}"#, for: "127.0.0.1"))
        let models = await discovery.discover()
        let ollama = models.filter { $0.server == .ollama }
        XCTAssertEqual(ollama.count, 2)
        XCTAssertEqual(ollama.map(\.name), ["llama3.2-vision:latest", "qwen3:latest"])
        XCTAssertEqual(ollama.first?.id, "local.ollama.llama3.2-vision:latest")
    }

    func testLMStudioDiscovery() async throws {
        let fetcher: LocalServerDiscovery.Fetcher = { request in
            let body: String
            switch request.url?.path {
            case "/v1/models":
                body = #"{"data":[{"id":"gemma3-12b"},{"id":"plain-text-model"}]}"#
            default:
                throw URLError(.cannotConnectToHost)
            }
            let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: nil)!
            return (Data(body.utf8), response)
        }
        let discovery = LocalServerDiscovery(fetch: fetcher)
        let models = await discovery.discover()
        let lmStudio = models.filter { $0.server == .lmStudio }
        XCTAssertEqual(lmStudio.count, 2)
        XCTAssertEqual(lmStudio.map(\.name), ["gemma3-12b", "plain-text-model"])
    }
}
