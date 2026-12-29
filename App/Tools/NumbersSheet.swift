import AppKit
import PerryBrain

/// Only the selected table in the requested foreground document can supply rows.
/// The source is never modified. A partial Apple event sequence cannot be retried safely.
struct NumbersSheet: ToolExecutor {
    let worker: ToolWorkerContext
    let spec: ToolSpec = {
        let keys = ["document", "source", "table", "sheet", "column", "equals", "number", "order"]
        var fields = Dictionary(uniqueKeysWithValues: (keys + ["over"]).map { ($0, JSONValue.object(["type": .string("string")])) })
        fields["order"] = .object(["type": .string("string"), "enum": .array([.string("ascending"), .string("descending")])])
        return ToolSpec(name: "numbers.sheet", description: """
            In the selected Numbers document, copy matching rows from the selected table on source to a new sheet.
            Use exact document, source sheet, table and column names. First row contains headers. Keep rows where column equals the given text.
            Sort by number, optionally keeping only values strictly over a decimal threshold. Only plain text and numbers, no formulas. Up to 500 cells.
            """, inputSchema: .object(["type": .string("object"), "properties": .object(fields),
                    "required": .array(keys.map(JSONValue.string)), "additionalProperties": .bool(false)]),
            tier: .orange, surfaces: [.agent])
    }()

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard !context.unattended, let target = worker.observations.target(runID: context.runID),
              let bundle = target.bundleID, SheetTable.takes(bundle), let sheet = call.arguments["sheet"]?.stringValue,
              (1...64).contains(sheet.count), sheet.rangeOfCharacter(from: .controlCharacters) == nil else {
            return .text(call.id, "Select a table in Numbers and choose a new sheet name.", isError: true)
        }
        return try await worker.withWorker(runID: context.runID, resources: targetResources(bundle)) { _ in
            try await context.checkContinuation()
            guard let window = VerifiedAXSession.frontTarget(target) else { throw ScreenError.targetMismatch }
            let app = NSAppleEventDescriptor(bundleIdentifier: bundle)
            guard AEDeterminePermissionToAutomateTarget(app.aeDesc, typeWildCard, typeWildCard, true) == noErr else {
                return .text(call.id, "Perry needs macOS Automation access to Numbers. No sheet was created.", isError: true)
            }
            let snapshot = try await Self.request(call, target: window, context: context)
            guard let items = snapshot.arrayValue, items.count == 4, let rows = items[3].arrayValue else {
                return .text(call.id, "Select one plain table with a header in the named sheet and document. Nothing was changed.", isError: true)
            }
            let text = try rows.map { row in
                try (row.arrayValue ?? []).map { cell in
                    if let number = cell.doubleValue { return String(number) }
                    guard let string = cell.stringValue, !string.contains(where: { $0.isNewline || $0 == "\t" }) else {
                        throw WorkspaceFileError("Expected plain text or numbers.")
                    }
                    return string
                }.joined(separator: "\t")
            }.joined(separator: "\n")
            let chosen = try FileToolExecutors.selectedRows(in: text, separator: "\t", options: call.arguments)
            guard chosen.count > 1 else { return .text(call.id, "No matching rows. Nothing was changed.") }
            try await context.checkContinuation()
            do {
                let result = try await Self.request(call, target: window, context: context, snapshot: snapshot, chosen: chosen)
                if result.stringValue == "stale" { return .text(call.id, "The selection or source changed. No sheet was created.", isError: true) }
                if result.stringValue == "verified" {
                    worker.observations.writes(in: target, runID: context.runID)
                    return .text(call.id, "Verified \(chosen.count - 1) rows in the new Numbers sheet \(sheet).")
                }
            } catch {}
            var result = ToolResult.text(call.id, "Could not confirm the new Numbers sheet. It may be incomplete. Inspect it before continuing.", isError: true)
            result.isOver = true
            return result
        }
    }

    @concurrent private static func request(_ call: ToolCall, target: ScreenWindowTarget, context: ToolContext,
                                           snapshot: JSONValue = .null, chosen: [Int] = []) async throws -> JSONValue {
        let args = JSONValue.array([call.arguments, snapshot, .array(chosen.map { .number(Double($0)) }),
                                    .string("Perry " + UUID().uuidString)])
        let input = try args.data()
        guard input.count <= 256 * 1024 else { throw WorkspaceFileError("The selected table is too large.") }
        let process = Process(), output = Pipe(), stdin = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        process.arguments = ["-l", "JavaScript", "-e", script]
        process.standardInput = stdin
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        guard let current = VerifiedAXSession.frontTarget(target.hint), current.isAt(target),
              current.title == target.title, context.allowsDispatch else { throw ScreenError.targetMismatch }
        try process.run()
        let monitor = Task {
            let until = ContinuousClock.now + .seconds(15)
            while process.isRunning {
                if !context.allowsDispatch || ContinuousClock.now >= until {
                    process.terminate()
                    break
                }
                try await Task.sleep(for: .milliseconds(10))
            }
        }
        defer {
            monitor.cancel()
            if process.isRunning { process.terminate() }
        }
        try stdin.fileHandleForWriting.write(contentsOf: input)
        try stdin.fileHandleForWriting.close()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw WorkspaceFileError("Numbers could not complete the request.") }
        return try JSONValue(parsing: data)
    }

    // User and workbook data travel through stdin, never through executable source.
    private static let script = #"""
    ObjC.import('Foundation')
    function run() {
        const input = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile
        const [q, previous, chosen, staging] = JSON.parse(ObjC.unwrap($.NSString.alloc.initWithDataEncoding(input, $.NSUTF8StringEncoding)))
        const app = Application('com.apple.iWork.Numbers')
        const stale = JSON.stringify('stale')
        if (!app.running() || !app.frontmost() || !app.documents.length) return stale
        const id = app.documents[0].id()
        const book = app.documents.byId(id), source = book.sheets.byName(q.source)
        const conflicts = () => book.sheets.name().some(n => n.toLowerCase() === q.sheet.toLowerCase())
        if (book.name() !== q.document || book.activeSheet().name() !== q.source || book.passwordProtected() ||
            conflicts() || book.sheets.name().includes(staging)) return stale
        const tables = source.tables.whose({name:q.table})()
        if (tables.length !== 1) return stale
        const table = tables[0], selection = table.selectionRange()
        if (!selection || table.filtered() || table.locked()) return stale
        function read(t) {
            const h = t.rowCount(), w = t.columnCount()
            if (h*w > 500 || h < 2 || w < 2 || t.cells.formula().some(f => f != null && f !== '')) return null
            let rows = [], values = t.cells.value()
            if (values.length !== h*w || values.some(v => typeof v !== 'number' &&
                (typeof v !== 'string' || v.length > 2048 || /^\s*=/.test(v)))) return null
            for (let r = 0; r < h; r++) rows.push(values.slice(r*w, (r+1)*w))
            return rows
        }
        const rows = read(table)
        if (!rows) return stale
        const snapshot = [book.id(), source.name(), selection.name(), rows]
        if (!previous) return JSON.stringify(snapshot)
        if (JSON.stringify(snapshot) !== JSON.stringify(previous) || !app.frontmost() ||
            app.documents[0].id() !== id || book.activeSheet().name() !== q.source || table.selectionRange().name() !== previous[2]) return stale
        const values = chosen.map(i => rows[i])
        const sheet = app.Sheet({name:staging})
        book.sheets.push(sheet)
        const created = book.sheets.byName(staging)
        if (created.tables.length > 1) throw Error()
        if (!created.tables.length) created.tables.push(app.Table())
        const out = created.tables[0]
        out.headerRowCount = 1
        out.headerColumnCount = 0
        out.footerRowCount = 0
        out.rowCount = values.length
        out.columnCount = values[0].length
        for (let r=0; r<values.length; r++) {
            if (!app.frontmost() || app.documents[0].id() !== previous[0]) throw Error()
            for (let c=0; c<values[r].length; c++) out.rows[r].cells[c].value = values[r][c]
        }
        if (JSON.stringify(read(out)) !== JSON.stringify(values) ||
            JSON.stringify(read(table)) !== JSON.stringify(previous[3]) || !app.frontmost() ||
            app.documents[0].id() !== id || conflicts()) throw Error()
        created.name = q.sheet
        if (JSON.stringify(read(book.sheets.byName(q.sheet).tables[0])) !== JSON.stringify(values)) throw Error()
        return JSON.stringify('verified')
    }
    """#
}
