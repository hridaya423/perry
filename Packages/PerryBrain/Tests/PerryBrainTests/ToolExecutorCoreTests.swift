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

    func testWorkbookUndoCannotReplaceALaterEdit() async throws {
        let path = root.appendingPathComponent("Invoices.xlsx")
        let parts = [
            "[Content_Types].xml": #"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
            "_rels/.rels": #"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            "xl/_rels/workbook.xml.rels": #"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            "xl/workbook.xml": #"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Invoices" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            "xl/worksheets/sheet1.xml": #"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Status</t></is></c><c r="B1" t="inlineStr"><is><t>Amount</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Overdue</t></is></c><c r="B2"><v>731</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>Paid</t></is></c><c r="B3"><v>713</v></c></row></sheetData></worksheet>"#,
        ]
        for (name, xml) in parts {
            let url = root.appendingPathComponent(name)
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(xml.utf8).write(to: url)
        }
        let zip = Process()
        zip.currentDirectoryURL = root
        zip.executableURL = URL(fileURLWithPath: "/usr/bin/zip")
        zip.arguments = ["-q", path.path] + parts.keys.sorted()
        try zip.run()
        zip.waitUntilExit()
        let original = try Data(contentsOf: path)
        let host = fileHost(), context = ToolContext(surface: .agent, approve: { _,_ in .approvedOnce })
        let export = call("files.sheet", [
            "path": .string("Invoices.xlsx"), "source": .string("Invoices"), "sheet": .string("Due"),
            "column": .string("Status"), "equals": .string("Overdue"), "number": .string("Amount"),
            "over": .string("500"), "order": .string("descending"),
        ])
        try FileManager.default.setAttributes([.posixPermissions: 0o440], ofItemAtPath: path.path)
        let blocked = await host.handle(export, context: context)
        XCTAssertTrue(blocked.isError)
        XCTAssertEqual(try Data(contentsOf: path), original)
        try FileManager.default.setAttributes([.posixPermissions: 0o640], ofItemAtPath: path.path)
        let approveAfterReplacement = ToolContext(surface: .agent, approve: { _, _ in
            do { try original.write(to: path, options: .atomic) }
            catch { XCTFail(error.localizedDescription) }
            return .approvedOnce
        })
        let replaced = await host.handle(export, context: approveAfterReplacement)
        XCTAssertTrue(replaced.isError)
        XCTAssertEqual(try Data(contentsOf: path), original)
        guard replaced.isError else { return }

        let existing = "xl/worksheets/Sheet2.xml"
        try Data("Other worksheet".utf8).write(to: root.appendingPathComponent(existing))
        let add = Process()
        add.currentDirectoryURL = root
        add.executableURL = URL(fileURLWithPath: "/usr/bin/zip")
        add.arguments = ["-q", path.path, existing]
        try add.run()
        add.waitUntilExit()
        XCTAssertEqual(add.terminationStatus, 0)
        let ambiguous = try Data(contentsOf: path)
        let collision = await host.handle(export, context: context)
        XCTAssertTrue(collision.isError)
        XCTAssertEqual(try Data(contentsOf: path), ambiguous)
        try original.write(to: path)
        for changed in [false, true] {
            let result = await host.handle(export, context: context)
            guard !result.isError else { return XCTFail(String(describing: result.content)) }
            XCTAssertEqual(try FileManager.default.attributesOfItem(atPath: path.path)[.posixPermissions] as? Int, 0o640)
            let extract = Process(), pipe = Pipe()
            extract.executableURL = URL(fileURLWithPath: "/usr/bin/unzip")
            extract.arguments = ["-p", path.path, "xl/worksheets/sheet2.xml"]
            extract.standardOutput = pipe
            try extract.run()
            let xml = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            extract.waitUntilExit()
            XCTAssertTrue(xml.contains("<v>731</v>"))
            XCTAssertFalse(xml.contains("713"))
            let undo = try XCTUnwrap(try parse(result)["undo"])
            let revert = ToolCall(id: "undo", name: try XCTUnwrap(undo["tool"]?.stringValue), arguments: try XCTUnwrap(undo["arguments"]))
            if changed { try Data("newer".utf8).write(to: path) }
            let restored = await host.handle(revert, context: context)
            XCTAssertEqual(restored.isError, changed)
            XCTAssertEqual(try Data(contentsOf: path), changed ? Data("newer".utf8) : original)
        }
    }

    func testTableExportKeepsTheSourceAndRefusesUndoAfterAnEdit() async throws {
        let original = "ID,Status,Amount\n731,Overdue,625\n713,Paid,1200\n551,Overdue,500\n843,Overdue,1075.50\n"
        try await backend.write(path: "invoices.csv", contents: original)
        let host = fileHost(), context = ToolContext(surface: .agent)
        let export = call("files.table", [
            "source": .string("invoices.csv"), "path": .string("due.csv"),
            "column": .string("Status"), "equals": .string("Overdue"),
            "number": .string("Amount"), "over": .string("500"), "order": .string("descending"),
        ])
        let result = await host.handle(export, context: context)
        XCTAssertFalse(result.isError)
        let source = try await backend.read(path: "invoices.csv", maxBytes: 1024)
        let table = try await backend.read(path: "due.csv", maxBytes: 1024)
        XCTAssertEqual(source.text, original)
        XCTAssertEqual(table.text, "ID,Status,Amount\n843,Overdue,1075.50\n731,Overdue,625\n")
        func undo(_ result: ToolResult) throws -> ToolCall {
            let action = try XCTUnwrap(try parse(result)["undo"])
            return ToolCall(id: "undo", name: try XCTUnwrap(action["tool"]?.stringValue), arguments: try XCTUnwrap(action["arguments"]))
        }
        let undone = await host.handle(try undo(result), context: context)
        XCTAssertFalse(undone.isError)
        let restored = await host.handle(export, context: context)
        let remove = try undo(restored)
        _ = try await backend.overwrite(path: "due.csv", contents: "my own changes")
        for action in [remove, export] {
            let denied = await host.handle(action, context: context)
            XCTAssertTrue(denied.isError)
            let kept = try await backend.read(path: "due.csv", maxBytes: 1024)
            XCTAssertEqual(kept.text, "my own changes")
        }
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
