import XCTest
@testable import PerryBrain

private struct StubBridge: MCPBridge {
    var specs: [ToolSpec] = []
    var result: ToolResult = .text("c1", "done")
    func tools() async throws -> [ToolSpec] { specs }
    func call(name: String, arguments: JSONValue) async throws -> ToolResult { result }
}

final class MCPServerTests: XCTestCase {
    private func parse(_ line: String?) throws -> JSONValue {
        guard let line, let data = line.data(using: .utf8) else {
            XCTFail("no response line")
            return .null
        }
        return try JSONValue(parsing: data)
    }

    func testEveryToolAsksClaudeCodeToKeepLargeResults() async throws {
        let spec = ToolSpec(name: "files_read", description: "Read.", inputSchema: .object([:]), surfaces: [.agent])
        let server = MCPServer(bridge: StubBridge(specs: [spec]), version: "1.0")
        let response = try await parse(server.handle(#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#))
        let tool = response["result"]?["tools"]?.arrayValue?.first
        XCTAssertEqual(tool?["_meta"]?["anthropic/maxResultSizeChars"]?.doubleValue, 500_000)
    }

    func testToolsCall() async throws {
        let server = MCPServer(
            bridge: StubBridge(result: ToolResult(callID: "x", content: [.text("5 rows added")])),
            version: "1.0"
        )
        let response = try await parse(server.handle(
            #"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui.click","arguments":{"id":"e1"}}}"#
        ))
        XCTAssertEqual(response["result"]?["content"]?.arrayValue?.first?["text"]?.stringValue, "5 rows added")
        XCTAssertEqual(response["result"]?["isError"], .bool(false))
    }
}

final class SocketAuthTests: XCTestCase {
    private var dir: URL!

    override func setUp() {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: dir)
    }

    func testMintedTokenFileIsPrivate() throws {
        let token = try SocketAuth.mintToken(in: dir)
        XCTAssertEqual(token.count, 64)
        let attrs = try FileManager.default.attributesOfItem(
            atPath: dir.appendingPathComponent(SocketAuth.tokenFileName).path
        )
        XCTAssertEqual(attrs[.posixPermissions] as? Int, 0o600)
    }

    /// The two programs share no code, so nothing else notices when only one of them changes.
    func testTheHelperReadsTheTokenFileTheServerWrites() throws {
        let package = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let helper = try String(contentsOf: package.appendingPathComponent("Sources/perry-mcp/main.swift"), encoding: .utf8)
        XCTAssertTrue(helper.contains("\"\(SocketAuth.tokenFileName)\""))
    }

    func testMintTokenRotatesAndRetiresThePreviousToken() throws {
        let first = try SocketAuth.mintToken(in: dir)
        let second = try SocketAuth.mintToken(in: dir)
        XCTAssertNotEqual(first, second)
        XCTAssertTrue(SocketAuth.authorize(second, in: dir))
        XCTAssertFalse(SocketAuth.authorize(first, in: dir))
    }
}
