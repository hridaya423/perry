import Darwin
import Foundation
import PerryBrain
import XCTest
@testable import Perry

final class MCPSocketTests: XCTestCase {
    func testMCPDisconnectAndServerStopCancelPendingWorkAndDropQueuedEffects() async throws {
        for disconnect in [true, false] {
            let windows = FakeWindows()
            let service = windows.makeService()
            let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
            let entered = expectation(description: "Tool started")
            let cancelled = expectation(description: "Tool cancelled")
            let waiting = MCPWaitingExecutor(entered: { entered.fulfill() }, cancelled: { cancelled.fulfill() })
            let observations = AgentObservationStore()
            let lease = ForegroundWorkerLease()
            let host = PerryToolHost(executors:
                ScreenTools(workers: service, lease: lease, observations: observations).executors + [waiting]
            )
            let server = PerryMCPSocket(host: host, directory: socketDirectory, workers: service, workerLease: lease, observations: observations)
            try server.start()
            addTeardownBlock {
                await server.stop()
                try TestTempDirectory.remove(socketDirectory)
            }
            let client = try MCPFixtureClient(directory: socketDirectory)
            defer { client.close() }
            _ = try client.request(#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"screen.observe","arguments":{"bundleID":"fixture.shared"}}}"#)
            try client.sendLine(#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fixture.wait"}}"#)
            await fulfillment(of: [entered], timeout: 5)
            try client.sendLine(#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fixture.wait","arguments":{"effect":true}}}"#)
            if disconnect { client.close() }
            else {
                server.closeAdmission()
                XCTAssertThrowsError(try server.start())
                try await service.shutdown()
            }
            await fulfillment(of: [cancelled], timeout: 5)
            await server.stop()
            XCTAssertEqual(waiting.effects, 0)
        }
    }

    func testScopedTokenServesOnlyItsTurnToolsUntilClosed() async throws {
        let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
        let server = PerryMCPSocket(host: PerryToolHost(executors: []), directory: socketDirectory, workers: ScreenWorkerService(), workerLease: ForegroundWorkerLease())
        try server.start()
        addTeardownBlock {
            await server.stop()
            try TestTempDirectory.remove(socketDirectory)
        }
        let stranger = try MCPFixtureClient(directory: socketDirectory, token: "invalid-token")
        defer { stranger.close() }
        XCTAssertTrue(stranger.isClosedByServer())
        let scope = try server.openScope(EchoBridge())
        let client = try MCPFixtureClient(directory: socketDirectory, token: scope.token)
        defer { client.close() }
        let listed = try client.request(#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        XCTAssertEqual(listed["result"]?["tools"]?.arrayValue?.compactMap { $0["name"]?.stringValue }, ["probe_echo"])
        let called = try client.request(#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"probe_echo","arguments":{}}}"#)
        XCTAssertEqual(called["result"]?["content"]?.arrayValue?.first?["text"]?.stringValue, "The secret word is pelican.")
        scope.close()
        XCTAssertThrowsError(try client.request(#"{"jsonrpc":"2.0","id":4,"method":"tools/list"}"#), "an open connection must lose access when its turn ends")
        let refused = try MCPFixtureClient(directory: socketDirectory, token: scope.token)
        defer { refused.close() }
        XCTAssertThrowsError(try refused.request(#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#))
    }
}

private final class MCPFixtureClient {
    private var fd: Int32

    init(directory: URL, token: String? = nil) throws {
        fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.EIO) }
        var timeout = timeval(tv_sec: 3, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        var noSignal: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(directory.appendingPathComponent("perry-mcp.sock").path.utf8CString)
        guard bytes.count <= MemoryLayout.size(ofValue: address.sun_path) else {
            Darwin.close(fd)
            throw POSIXError(.ENAMETOOLONG)
        }
        _ = withUnsafeMutablePointer(to: &address.sun_path.0) { dest in
            bytes.withUnsafeBufferPointer { memcpy(dest, $0.baseAddress, $0.count) }
        }
        let result = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard result == 0 else { Darwin.close(fd); throw POSIXError(.ECONNREFUSED) }
        let credential = try token ?? SocketAuth.ensureToken(in: directory)
        try sendLine("{\"token\":\"\(credential)\"}")
    }

    func sendLine(_ line: String) throws {
        let bytes = Array((line + "\n").utf8)
        let sent = bytes.withUnsafeBytes { send(fd, $0.baseAddress, $0.count, 0) }
        guard sent == bytes.count else { throw POSIXError(.EIO) }
    }

    func request(_ line: String) throws -> JSONValue {
        try sendLine(line)
        var reply = Data()
        var buffer = [UInt8](repeating: 0, count: 8192)
        while true {
            let count = recv(fd, &buffer, buffer.count, 0)
            guard count > 0 else { break }
            reply.append(contentsOf: buffer[..<count])
            if let newline = reply.firstIndex(of: 10) {
                return try JSONValue(parsing: Data(reply.prefix(upTo: newline)))
            }
        }
        throw POSIXError(.ETIMEDOUT)
    }

    func isClosedByServer() -> Bool {
        var byte: UInt8 = 0
        return recv(fd, &byte, 1, 0) == 0
    }

    func close() {
        if fd >= 0 { Darwin.close(fd); fd = -1 }
    }
}

private final class MCPWaitingExecutor: ToolExecutor, @unchecked Sendable {
    let entered: @Sendable () -> Void
    let cancelled: @Sendable () -> Void
    private let lock = NSLock()
    private var effectCount = 0
    var effects: Int { lock.withLock { effectCount } }
    let spec = ToolSpec(name: "fixture.wait", description: "Wait", inputSchema: .object([
        "type": .string("object"), "properties": .object(["effect": .object(["type": .string("boolean")])])
    ]), surfaces: [.agent])

    init(entered: @escaping @Sendable () -> Void, cancelled: @escaping @Sendable () -> Void) {
        self.entered = entered
        self.cancelled = cancelled
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        if call.arguments["effect"] == .bool(true) {
            lock.withLock { effectCount += 1 }
            return .text(call.id, "effect")
        }
        entered()
        do {
            try await Task.sleep(for: .seconds(60))
        } catch {
            cancelled()
            throw error
        }
        return .text(call.id, "finished")
    }
}

private struct EchoBridge: MCPBridge {
    static let spec = ToolSpec(name: "probe.echo", description: "Returns a secret word.", inputSchema: .object(["type": .string("object"), "properties": .object([:])]), readOnly: true)

    func tools() async throws -> [ToolSpec] {
        [ToolSpec(name: "probe_echo", description: Self.spec.description, inputSchema: Self.spec.inputSchema, readOnly: true)]
    }

    func call(name: String, arguments: JSONValue) async throws -> ToolResult {
        ToolResult(callID: UUID().uuidString, content: [.text("The secret word is pelican.")])
    }
}
