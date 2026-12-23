import XCTest
import PerryCore
@testable import PerryBrain

private final class FakeTransport: MCPTransport, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var requests: [(method: String, params: JSONValue?)] = []
    var handlers: [String: (JSONValue?) throws -> JSONValue] = [:]
    var closed = false

    func request(method: String, params: JSONValue?) async throws -> JSONValue {
        lock.withLock { requests.append((method, params)) }
        guard let handler = handlers[method] else {
            throw MCPError(code: -32601, message: "unknown method: \(method)")
        }
        return try handler(params)
    }

    func notify(method: String, params: JSONValue?) async throws {
        lock.withLock { requests.append((method, params)) }
    }

    func close() async { lock.withLock { closed = true } }
}

private func fakeInitializeResult() -> JSONValue {
    .object([
        "protocolVersion": .string(MCPServer.protocolVersion),
        "capabilities": .object(["tools": .object([:])]),
        "serverInfo": .object(["name": .string("Fake Tools"), "version": .string("1.0")]),
    ])
}

private func fakeTools(_ cursor: String?) -> JSONValue {
    let search: JSONValue = .object([
        "name": .string("search"), "description": .string("Search things"),
        "inputSchema": .object(["type": .string("object")]),
        "annotations": .object(["readOnlyHint": .bool(true)]),
    ])
    let mutate: JSONValue = .object([
        "name": .string("mutate"), "description": .string("Change things"),
        "inputSchema": .object(["type": .string("object")]),
    ])
    if cursor == "page2" {
        return .object(["tools": .array([mutate])])
    }
    return .object(["tools": .array([search]), "nextCursor": .string("page2")])
}

final class MCPConnectorTests: XCTestCase {
    private func connector(transport: FakeTransport) -> MCPConnector {
        transport.handlers["initialize"] = { _ in fakeInitializeResult() }
        transport.handlers["tools/list"] = { params in fakeTools(params?["cursor"]?.stringValue) }
        transport.handlers["tools/call"] = { params in
            .object([
                "content": .array([.object([
                    "type": .string("text"),
                    "text": .string("echo:\(params?["name"]?.stringValue ?? "")"),
                ])]),
                "isError": .bool(false),
            ])
        }
        return MCPConnector(transport: transport, clientVersion: "test")
    }

    func testListToolsPaginates() async throws {
        let transport = FakeTransport()
        let conn = connector(transport: transport)
        try await conn.initialize()
        let tools = try await conn.listTools()
        XCTAssertEqual(tools.map(\.name), ["search", "mutate"])
        XCTAssertEqual(tools.first?.readOnlyHint, true)
        XCTAssertEqual(tools.last?.readOnlyHint, nil)
        let listCalls = transport.requests.filter { $0.method == "tools/list" }
        XCTAssertEqual(listCalls.count, 2)
        XCTAssertEqual(listCalls.last?.params?["cursor"]?.stringValue, "page2")
    }

    func testExecutorsBridgeTiersAndCalls() async throws {
        let conn = connector(transport: FakeTransport())
        try await conn.initialize()
        let executors = try await conn.makeExecutors()
        let host = PerryToolHost(executors: executors)

        let names = host.specs(for: .agent).map(\.name)
        XCTAssertEqual(names, ["mcp.fake-tools.mutate", "mcp.fake-tools.search"])

        let read = await host.handle(
            ToolCall(id: "c1", name: "mcp.fake-tools.search", arguments: .object([:])),
            context: ToolContext(surface: .agent)
        )
        XCTAssertFalse(read.isError)

        let denied = await host.handle(
            ToolCall(id: "c2", name: "mcp.fake-tools.mutate", arguments: .object([:])),
            context: ToolContext(surface: .agent)
        )
        XCTAssertTrue(denied.isError)

        let approved = await host.handle(
            ToolCall(id: "c3", name: "mcp.fake-tools.mutate", arguments: .object([:])),
            context: ToolContext(surface: .agent, approve: { _, _ in .approvedOnce })
        )
        XCTAssertFalse(approved.isError)
        guard case .text(let text)? = approved.content.first else { return XCTFail() }
        XCTAssertEqual(text, "echo:mutate")

        let talkWithoutApproval = await host.handle(
            ToolCall(id: "c4", name: "mcp.fake-tools.mutate", arguments: .object([:])),
            context: ToolContext(surface: .talk)
        )
        XCTAssertTrue(talkWithoutApproval.isError)
    }

    func testTierOverride() async throws {
        let conn = connector(transport: FakeTransport())
        try await conn.initialize()
        let executors = try await conn.makeExecutors(tierOverrides: ["mutate": .red])
        XCTAssertEqual(executors.first { $0.spec.name == "mcp.fake-tools.mutate" }?.spec.tier, .red)
    }
}

private final class FakeHTTPPerformer: MCPHTTPPerforming, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var requests: [URLRequest] = []
    var responses: [(status: Int, contentType: String, body: String, sessionID: String?)] = []

    func data(for request: URLRequest) async throws -> (HTTPURLResponse, Data) {
        lock.withLock { requests.append(request) }
        let http = HTTPURLResponse(
            url: request.url!, statusCode: 200, httpVersion: nil, headerFields: nil
        )!
        return (http, Data())
    }

    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        lock.withLock { requests.append(request) }
        let canned = lock.withLock { () -> (status: Int, contentType: String, body: String, sessionID: String?) in
            responses.isEmpty ? (200, "application/json", "", nil) : responses.removeFirst()
        }
        var fields: [String: String] = ["Content-Type": canned.contentType]
        if let sessionID = canned.sessionID { fields["Mcp-Session-Id"] = sessionID }
        let http = HTTPURLResponse(
            url: request.url!, statusCode: canned.status, httpVersion: nil, headerFields: fields
        )!
        let body = canned.body
        let stream = AsyncThrowingStream<String, Error> { continuation in
            body.split(separator: "\n", omittingEmptySubsequences: false).forEach {
                continuation.yield(String($0))
            }
            continuation.finish()
        }
        return (http, stream)
    }
}

private func jsonResponse(_ result: JSONValue, id: Double) -> String {
    let message = JSONValue.object(["jsonrpc": .string("2.0"), "id": .number(id), "result": result])
    return String(data: try! message.data(), encoding: .utf8)!
}

final class HTTPMCPTransportTests: XCTestCase {
    private let endpoint = URL(string: "http://127.0.0.1:9999/mcp")!

    func testSSEResponseEndsOnMatchingID() async throws {
        let performer = FakeHTTPPerformer()
        let sse = """
        event: message
        data: {"jsonrpc":"2.0","method":"notifications/progress","params":{"n":1}}

        event: message
        data: {"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"t1","description":"x","inputSchema":{"type":"object"}}]}}

        """
        performer.responses = [
            (200, "application/json", jsonResponse(fakeInitializeResult(), id: 1), nil),
            (202, "application/json", "", nil),
            (200, "text/event-stream", sse, nil),
        ]
        let transport = try HTTPMCPTransport(endpoint: endpoint, performer: performer)
        let conn = MCPConnector(transport: transport, clientVersion: "test")
        try await conn.initialize()
        let tools = try await conn.listTools()
        XCTAssertEqual(tools.map(\.name), ["t1"])
    }

    func testLoopbackPolicy() {
        XCTAssertThrowsError(
            try HTTPMCPTransport(endpoint: URL(string: "http://example.com/mcp")!)
        )
        XCTAssertNoThrow(
            try HTTPMCPTransport(endpoint: URL(string: "https://mcp.example.com/mcp")!)
        )
    }
}
