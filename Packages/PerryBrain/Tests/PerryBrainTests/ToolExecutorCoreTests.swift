import XCTest
import PerryCore
@testable import PerryBrain

final class ToolExecutorCoreTests: XCTestCase {
    private var root: URL!
    private var backend: LocalWorkspaceFiles!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        backend = try LocalWorkspaceFiles(root: root)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: root)
    }

    private func call(_ name: String, _ args: [String: JSONValue] = [:]) -> ToolCall {
        ToolCall(id: "c1", name: name, arguments: .object(args))
    }

    private func fileHost() -> PerryToolHost {
        PerryToolHost(executors: FileToolExecutors.make(backend: backend))
    }

    private func parse(_ result: ToolResult) throws -> JSONValue {
        guard case .text(let text)? = result.content.first else {
            XCTFail("expected text result")
            return .null
        }
        return try JSONValue(parsing: Data(text.utf8))
    }

    func testWriteRefusesExisting() async throws {
        try await backend.write(path: "a.txt", contents: "1")
        await XCTAssertThrowsErrorAsync(try await backend.write(path: "a.txt", contents: "2"))
    }

    func testEscapesRejected() async throws {
        await XCTAssertThrowsErrorAsync(try await backend.read(path: "../outside.txt", maxBytes: 10))
        await XCTAssertThrowsErrorAsync(try await backend.read(path: "/etc/hosts", maxBytes: 10))
        await XCTAssertThrowsErrorAsync(try await backend.write(path: "../evil.txt", contents: "x"))
        await XCTAssertThrowsErrorAsync(try await backend.move(source: "a", destination: "../b"))
    }

    func testSymlinkEscapeRejected() async throws {
        let link = root.appendingPathComponent("link.txt")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: URL(fileURLWithPath: "/etc/hosts"))
        await XCTAssertThrowsErrorAsync(try await backend.read(path: "link.txt", maxBytes: 10))
    }

    func testFilesToolsDeniedOnGuideSurface() async throws {
        let host = fileHost()
        for name in ["files.list", "files.read", "files.write", "files.trash"] {
            let result = await host.handle(
                call(name, ["path": .string("x")]),
                context: ToolContext(surface: .guide)
            )
            XCTAssertTrue(result.isError, "\(name) should be denied on guide")
        }
    }

    func testFilesTrashRunsWithoutAskingAndCanBeUndone() async throws {
        try await backend.write(path: "victim.txt", contents: "x")
        let result = await fileHost().handle(
            call("files.trash", ["path": .string("victim.txt")]),
            context: ToolContext(surface: .talk)
        )
        XCTAssertFalse(result.isError)
        let after = try await backend.list(path: ".")
        XCTAssertTrue(after.isEmpty)
        XCTAssertEqual(try parse(result)["undo"]?["tool"]?.stringValue, "files.move")
    }

    func testFilesOverwriteRunsWithoutAskingAndKeepsTheOldContentsForUndo() async throws {
        try await backend.write(path: "a.txt", contents: "old")
        let result = await fileHost().handle(
            call("files.overwrite", ["path": .string("a.txt"), "contents": .string("new")]),
            context: ToolContext(surface: .agent)
        )
        XCTAssertFalse(result.isError)
        let now = try await backend.read(path: "a.txt", maxBytes: 10)
        XCTAssertEqual(now.text, "new")
        XCTAssertEqual(try parse(result)["undo"]?["arguments"]?["contents"]?.stringValue, "old")
    }

    private func integrationHost(
        writeEnabled: Bool = true,
        calls: LockedCalls = LockedCalls()
    ) -> PerryToolHost {
        let backend = FakeIntegrations(writeEnabled: writeEnabled, calls: calls)
        return PerryToolHost(executors: IntegrationToolExecutors.make(backend: backend))
    }

    func testIntegrationReadRefusesWriteOp() async throws {
        let host = integrationHost()
        let result = await host.handle(
            call("integrations.read", [
                "service": .string("notion"), "operation": .string("create_page"),
            ]),
            context: ToolContext(surface: .agent)
        )
        XCTAssertTrue(result.isError)
    }

    func testIntegrationWriteNeedsApprovalAndEnabledFlag() async throws {
        let calls = LockedCalls()
        let offHost = integrationHost(writeEnabled: false, calls: calls)
        let off = await offHost.handle(
            call("integrations.write", [
                "service": .string("notion"), "operation": .string("create_page"),
            ]),
            context: ToolContext(surface: .agent, approve: { _, _ in .approvedOnce })
        )
        XCTAssertTrue(off.isError)
        XCTAssertEqual(calls.all.count, 0)

        let onHost = integrationHost(writeEnabled: true, calls: calls)
        let noApprover = await onHost.handle(
            call("integrations.write", [
                "service": .string("notion"), "operation": .string("create_page"),
            ]),
            context: ToolContext(surface: .agent)
        )
        XCTAssertTrue(noApprover.isError)
        XCTAssertEqual(calls.all.count, 0)

        let approved = await onHost.handle(
            call("integrations.write", [
                "service": .string("notion"), "operation": .string("create_page"),
            ]),
            context: ToolContext(surface: .agent, approve: { _, _ in .approvedOnce })
        )
        XCTAssertFalse(approved.isError)
        XCTAssertEqual(calls.all.map { $0.1 }, ["create_page"])
    }
}

private final class LockedCalls: @unchecked Sendable {
    private let lock = NSLock()
    private var values: [(String, String, JSONValue)] = []
    var all: [(String, String, JSONValue)] { lock.withLock { values } }
    func record(_ s: String, _ o: String, _ a: JSONValue) { lock.withLock { values.append((s, o, a)) } }
}

private final class FakeIntegrations: IntegrationBackend {
    let writeEnabled: Bool
    let calls: LockedCalls

    init(writeEnabled: Bool, calls: LockedCalls) {
        self.writeEnabled = writeEnabled
        self.calls = calls
    }

    func services() async throws -> [IntegrationService] {
        [IntegrationService(
            id: "notion", name: "Notion", connected: true, writeEnabled: writeEnabled,
            operations: [
                IntegrationOperation(
                    name: "search", description: "Search pages", isWrite: false,
                    inputSchema: .object([
                        "type": .string("object"),
                        "properties": .object(["query": .object(["type": .string("string")])]),
                    ])
                ),
                IntegrationOperation(name: "create_page", description: "Create a page", isWrite: true),
            ]
        ), IntegrationService(id: "slack", name: "Slack", connected: false, writeEnabled: false, operations: [])]
    }

    func perform(service: String, operation: String, arguments: JSONValue) async throws -> JSONValue {
        calls.record(service, operation, arguments)
        return .object(["ok": .bool(true)])
    }
}

private extension XCTestCase {
    func XCTAssertThrowsErrorAsync<T>(
        _ expression: @autoclosure () async throws -> T,
        file: StaticString = #filePath, line: UInt = #line
    ) async {
        do {
            _ = try await expression()
            XCTFail("expected error", file: file, line: line)
        } catch {}
    }
}
