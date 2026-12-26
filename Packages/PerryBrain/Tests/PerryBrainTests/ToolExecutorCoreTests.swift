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
