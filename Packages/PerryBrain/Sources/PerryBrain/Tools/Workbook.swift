import Foundation

/// Updates the three Open XML indexes and one worksheet in a private copy.
/// The archive is never extracted. Only known part names can reach unzip.
struct Workbook {
    private let directory: URL
    private let archive: URL
    private static let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    private static let relationships = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    private static let unsupported = WorkspaceFileError("Use an ordinary .xlsx workbook and a rectangular sheet of plain text and numbers.")
    private static let limit = LocalWorkspaceFiles.maximumWriteBytes

    init(directory: URL, bytes: Data) throws {
        self.directory = directory
        archive = directory.appendingPathComponent("book.xlsx")
        try bytes.write(to: archive, options: .withoutOverwriting)
    }

    private func run(_ program: String, _ arguments: [String]) throws -> Data {
        try ToolContext.requireDispatch()
        let task = Process(), pipe = Pipe()
        task.executableURL = URL(fileURLWithPath: "/usr/bin/" + program)
        task.currentDirectoryURL = directory
        task.environment = ["LC_ALL": "C"]
        task.arguments = arguments
        task.standardOutput = pipe
        task.standardError = FileHandle.nullDevice
        task.standardInput = FileHandle.nullDevice
        try task.run()
        defer { if task.isRunning { task.terminate() } }
        var bytes = Data()
        while let chunk = try pipe.fileHandleForReading.read(upToCount: 65536), !chunk.isEmpty {
            try ToolContext.requireDispatch()
            guard bytes.count + chunk.count <= Self.limit else { throw Self.unsupported }
            bytes.append(chunk)
        }
        task.waitUntilExit()
        guard task.terminationStatus == 0 else { throw Self.unsupported }
        return bytes
    }

    private func part(_ path: String) throws -> Data {
        try run("unzip", ["-p", archive.path, path.replacingOccurrences(of: "[", with: "\\[")])
    }

    private func xml(_ path: String) throws -> XMLDocument {
        let bytes = try part(path)
        guard let text = String(data: bytes, encoding: .utf8), !text.contains("<!DOCTYPE"), !text.contains("\0") else {
            throw Self.unsupported
        }
        return try XMLDocument(data: bytes, options: [.nodeLoadExternalEntitiesNever, .nodePreserveAll])
    }

    private func table(_ name: String, parts: Set<String>) throws -> (String, [XMLElement]) {
        let source = try xml(name)
        guard let root = source.rootElement(), let data = root.elements(forName: "sheetData").first,
              root.elements(forName: "mergeCells").isEmpty else { throw Self.unsupported }
        let strings = parts.contains("xl/sharedStrings.xml")
            ? try xml("xl/sharedStrings.xml").rootElement()?.elements(forName: "si") ?? [] : []
        var rows = "", width: Int?
        let originals = data.elements(forName: "row")
        for (r, row) in originals.enumerated() {
            try ToolContext.requireDispatch()
            let cells = row.elements(forName: "c")
            guard r <= 100_000, row.attr("r") == String(r + 1), row.attr("hidden") != "1",
                  (1...256).contains(cells.count), width == nil || cells.count == width else { throw Self.unsupported }
            width = cells.count
            for (c, cell) in cells.enumerated() {
                guard cell.attr("r") == Self.column(c + 1) + String(r + 1), cell.elements(forName: "f").isEmpty else { throw Self.unsupported }
                let raw = cell.elements(forName: "v").first?.stringValue ?? ""
                let value: String
                switch cell.attr("t") ?? "n" {
                case "inlineStr": value = cell.elements(forName: "is").first?.stringValue ?? ""
                case "s":
                    guard let i = Int(raw), strings.indices.contains(i) else { throw Self.unsupported }
                    value = strings[i].stringValue ?? ""
                case "n", "str": value = raw
                default: throw Self.unsupported
                }
                guard !value.contains(where: { $0.isNewline || $0 == "\t" }), rows.utf8.count + value.utf8.count < Self.limit else { throw Self.unsupported }
                if c != 0 { rows.append("\t") }
                rows.append(value)
            }
            rows.append("\n")
        }
        return (rows, originals)
    }

    private static func column(_ n: Int) -> String {
        (n > 26 ? column((n - 1) / 26) : "") + String(UnicodeScalar(65 + (n - 1) % 26)!)
    }

    func adding(source: String, sheet: String, options: JSONValue) throws -> (Data, Int) {
        guard (1...31).contains(sheet.utf16.count), sheet.rangeOfCharacter(from: .controlCharacters) == nil,
              !sheet.contains(where: { "[]:*?/\\'".contains($0) }), !sheet.trimmingCharacters(in: .whitespaces).isEmpty else {
            throw WorkspaceFileError("Choose a valid new sheet name.")
        }
        let names = String(decoding: try run("unzip", ["-Z1", archive.path]), as: UTF8.self).split(separator: "\n").map(String.init)
        let parts = Set(names)
        guard parts.count == names.count, parts.count < 4096,
              !parts.contains(where: { $0.hasPrefix("_xmlsignatures/") || $0.contains("vbaProject") }) else { throw Self.unsupported }
        let book = "xl/workbook.xml", links = "xl/_rels/workbook.xml.rels", types = "[Content_Types].xml"
        let workbook = try xml(book), references = try xml(links), content = try xml(types)
        guard let root = workbook.rootElement(), root.elements(forName: "workbookProtection").isEmpty,
              let sheets = root.elements(forName: "sheets").first, let rels = references.rootElement(),
              let manifest = content.rootElement() else { throw Self.unsupported }
        let entries = sheets.elements(forName: "sheet")
        guard !entries.contains(where: { $0.attr("name")?.caseInsensitiveCompare(sheet) == .orderedSame }),
              let entry = entries.first(where: { $0.attr("name") == source }), entry.attr("state") ?? "visible" == "visible",
              let id = entry.attributes?.first(where: { $0.localName == "id" })?.stringValue,
              let target = rels.elements(forName: "Relationship").first(where: { $0.attr("Id") == id })?.attr("Target"),
              target.wholeMatch(of: #/(?:\/xl\/)?worksheets\/sheet[0-9]+\.xml/#) != nil else {
            throw WorkspaceFileError("Check the source sheet and choose an unused destination name.")
        }
        let path = target.hasPrefix("/") ? String(target.dropFirst()) : "xl/" + target
        let (sourceText, originals) = try table(path, parts: parts)
        let chosen = try FileToolExecutors.selectedRows(in: sourceText, separator: "\t", options: options)
        let lines = sourceText.split(separator: "\n", omittingEmptySubsequences: false)
        let rows = chosen.map { lines[$0] }.joined(separator: "\n") + "\n"
        let ids = entries.compactMap { $0.attr("sheetId").flatMap(Int.init) }
        guard ids.count == entries.count, let last = ids.max(), last > 0, last < 1_000_000 else { throw Self.unsupported }
        let newID = last + 1, link = "rPerry" + UUID().uuidString.replacingOccurrences(of: "-", with: "")
        let output = "xl/worksheets/sheet\(newID).xml"
        guard !parts.contains(output) else { throw Self.unsupported }
        let item = XMLElement(name: "sheet")
        item.addNamespace(XMLNode.namespace(withName: "r", stringValue: Self.relationships) as! XMLNode)
        item.setAttributesWith(["name": sheet, "sheetId": String(newID), "r:id": link])
        sheets.addChild(item)
        let relation = XMLElement(name: "Relationship")
        relation.setAttributesWith(["Id": link, "Type": Self.relationships + "/worksheet", "Target": String(output.dropFirst(3))])
        rels.addChild(relation)
        let override = XMLElement(name: "Override")
        override.setAttributesWith(["PartName": "/" + output, "ContentType": "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"])
        manifest.addChild(override)
        let outputSheet = XMLElement(name: "worksheet")
        outputSheet.addNamespace(XMLNode.namespace(withName: "", stringValue: Self.ns) as! XMLNode)
        let data = XMLElement(name: "sheetData")
        outputSheet.addChild(data)
        for (r, index) in chosen.enumerated() {
            try ToolContext.requireDispatch()
            let row = XMLElement(name: "row")
            row.setAttributesWith(["r": String(r+1)])
            for (c, original) in originals[index].elements(forName: "c").enumerated() {
                guard let cell = original.copy() as? XMLElement, let address = cell.attribute(forName: "r") else { throw Self.unsupported }
                address.stringValue = Self.column(c+1) + String(r+1)
                row.addChild(cell)
            }
            data.addChild(row)
        }
        let updates = [book: workbook.xmlData, links: references.xmlData, types: content.xmlData, output: XMLDocument(rootElement: outputSheet).xmlData]
        for (name, data) in updates {
            let file = directory.appendingPathComponent(name)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: file, options: .withoutOverwriting)
        }
        _ = try run("zip", ["-q", archive.path] + updates.keys.sorted())
        for (name, bytes) in updates where try part(name) != bytes { throw Self.unsupported }
        guard try table(output, parts: parts).0 == rows,
              try xml(book).rootElement()?.elements(forName: "sheets").first?.elements(forName: "sheet").last?.attributes?.first(where: { $0.localName == "id" })?.stringValue == link,
              try xml(links).rootElement()?.elements(forName: "Relationship").last?.attr("Id") == link,
              try xml(types).rootElement()?.elements(forName: "Override").last?.attr("PartName") == "/" + output,
              let data = LocalWorkspaceFiles.stableSnapshot(of: archive) else { throw Self.unsupported }
        return (data, chosen.count - 1)
    }
}

private extension XMLElement {
    func attr(_ name: String) -> String? { attribute(forName: name)?.stringValue }
}
