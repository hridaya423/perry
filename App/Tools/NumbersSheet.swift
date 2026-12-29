import AppKit
import PerryBrain

/// Only the selected table in the requested foreground document can supply rows.
/// The source is never modified. A partial Apple event sequence cannot be retried safely.
struct NumbersSheet: ScopedToolExecutor {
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

    func scope(for call: ToolCall, context: ToolContext) async throws -> ToolApprovalScope {
        guard !context.unattended, let hint = worker.observations.target(runID: context.runID),
              let bundle = hint.bundleID, SheetTable.takes(bundle), let saved = VerifiedAXSession.frontTarget(hint),
              let source = call.arguments["source"]?.stringValue, let sheet = call.arguments["sheet"]?.stringValue else {
            throw ScreenError.targetMismatch
        }
        let run = context.runID
        return ToolApprovalScope(detail: "Copy matching rows from “\(source)” to “\(sheet)”.") {
            guard worker.observations.target(runID: run) == hint, let live = VerifiedAXSession.frontTarget(hint),
                  saved.isAt(live), live.title == saved.title, live.bundleID == bundle else { throw ScreenError.targetMismatch }
        }
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard !context.unattended, let target = worker.observations.target(runID: context.runID),
              let bundle = target.bundleID, SheetTable.takes(bundle), let sheet = call.arguments["sheet"]?.stringValue,
              (1...64).contains(sheet.count), sheet.rangeOfCharacter(from: .controlCharacters) == nil else {
            return .text(call.id, "Select a table in Numbers and choose a new sheet name.", isError: true)
        }
        return try await worker.withWorker(runID: context.runID, resources: targetResources(bundle)) { _ in
            try await context.checkContinuation()
            try await context.approvalScope?.validate()
            guard let window = VerifiedAXSession.frontTarget(target) else { throw ScreenError.targetMismatch }
            let app = NSAppleEventDescriptor(bundleIdentifier: bundle)
            guard AEDeterminePermissionToAutomateTarget(app.aeDesc, typeWildCard, typeWildCard, true) == noErr else {
                return .text(call.id, "Perry needs macOS Automation access to Numbers. No sheet was created.", isError: true)
            }
            let (result, count) = try await Self.request(call, target: window, context: context)
            if result == "stale" {
                return .text(call.id, "Check the selected table, source and destination names. No sheet was created.", isError: true)
            }
            if result == "empty" { return .text(call.id, "No matching rows. Nothing was changed.") }
            if result == "verified" {
                worker.observations.writes(in: target, runID: context.runID)
                return .text(call.id, "Verified \(count) rows in the new Numbers sheet \(sheet).")
            }
            return .unresolved(call.id, "Could not confirm the new Numbers sheet. It may be incomplete. Inspect it before continuing.")
        }
    }

    private static func selected(_ rows: [JSONValue], options: JSONValue) throws -> [Int] {
        let text = try rows.map { row in
            try (row.arrayValue ?? []).map { cell in
                if let number = cell.doubleValue { return String(number) }
                guard let string = cell.stringValue, !string.contains(where: { $0.isNewline || $0 == "\t" }) else {
                    throw WorkspaceFileError("Expected plain text or numbers.")
                }
                return string
            }.joined(separator: "\t")
        }.joined(separator: "\n")
        return try FileToolExecutors.selectedRows(in: text, separator: "\t", options: options)
    }

    @concurrent private static func request(_ call: ToolCall, target: ScreenWindowTarget, context: ToolContext) async throws -> (String, Int) {
        let input = try JSONValue.array([call.arguments, .string("Perry " + UUID().uuidString)]).data()
        let tooLarge = WorkspaceFileError("The selected table is too large.")
        guard input.count <= 256 * 1024 else { throw tooLarge }
        let process = Process(), output = Pipe(), stdin = Pipe()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        process.arguments = ["-l", "JavaScript", "-e", script, String(input.count)]
        process.standardInput = stdin
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        func check() async throws {
            try await context.checkContinuation()
            guard let current = VerifiedAXSession.frontTarget(target.hint), current.isAt(target),
                  current.title == target.title, context.allowsDispatch else { throw ScreenError.targetMismatch }
        }
        try await check()
        try process.run()
        let monitor = Task {
            let until = ContinuousClock.now + .seconds(30)
            while process.isRunning {
                if !context.allowsDispatch || ContinuousClock.now >= until {
                    process.terminate()
                    break
                }
                try await Task.sleep(for: .milliseconds(10))
            }
        }
        let send = stdin.fileHandleForWriting, receive = output.fileHandleForReading
        defer {
            monitor.cancel()
            try? send.close()
            if process.isRunning { process.terminate() }
        }
        guard fcntl(send.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else { throw ScreenError.unsupportedAction }
        try send.write(contentsOf: input)
        var first = Data()
        while first.last != 10 {
            let piece = receive.availableData
            guard !piece.isEmpty else {
                throw WorkspaceFileError("Numbers could not read the selected table.")
            }
            first.append(piece)
            guard first.count <= 256 * 1024 else { throw tooLarge }
        }
        guard let rows = try JSONValue(parsing: first).arrayValue else { return ("stale", 0) }
        let chosen = try selected(rows, options: call.arguments)
        guard chosen.count > 1 else { return ("empty", 0) }
        let indices = try JSONValue.array(chosen.map { .number(Double($0)) }).data()
        try await check()
        do {
            try send.write(contentsOf: indices)
            try send.close()
            let data = receive.readDataToEndOfFile()
            process.waitUntilExit()
            if process.terminationStatus == 0, let result = try JSONValue(parsing: data).stringValue {
                return (result, chosen.count - 1)
            }
        } catch {}
        return ("unconfirmed", 0)
    }

    // User and workbook data travel through stdin, never through executable source.
    private static let script = #"""
    ObjC.import('Foundation')
    function run(argv) {
        const input = $.NSFileHandle.fileHandleWithStandardInput
        const decode = data => JSON.parse(ObjC.unwrap($.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding)))
        const [q, staging] = decode(input.readDataOfLength(Number(argv[0])))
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
        const selected = selection.name(), snapshot = JSON.stringify(rows)
        $.NSFileHandle.fileHandleWithStandardOutput.writeData($(snapshot + "\n").dataUsingEncoding($.NSUTF8StringEncoding))
        const chosen = decode(input.readDataToEndOfFile)
        if (!Array.isArray(chosen) || chosen[0] !== 0 || chosen.some(i => !Number.isInteger(i) || !rows[i]) ||
            !app.frontmost() || app.documents[0].id() !== id || book.name() !== q.document || book.passwordProtected() ||
            book.activeSheet().name() !== q.source || table.selectionRange().name() !== selected ||
            table.locked() || table.filtered() || conflicts() || book.sheets.name().includes(staging) ||
            JSON.stringify(read(table)) !== snapshot || !app.frontmost() || app.documents[0].id() !== id ||
            table.selectionRange().name() !== selected) return stale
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
        function column(n) {
            return (n > 26 ? column(Math.floor((n-1)/26)) : '') + String.fromCharCode(65 + (n-1)%26)
        }
        for (let c=0; c<values[0].length; c++) {
            const letter = column(c+1)
            for (let r=0; r<values.length;) {
                if (r === 0 || r%8 === 0) {
                    if (!app.frontmost() || app.documents[0].id() !== id || created.name() !== staging) throw Error()
                }
                const value = values[r][c]
                let end = r+1
                while (end<values.length && values[end][c] === value) end++
                if (end-r >= 3) {
                    const cells = out.ranges.byName(letter+(r+1)+':'+letter+end).cells
                    try { app.set(cells.value, {to:value}) } catch (_) {}
                    const now = cells.value()
                    if (now.length !== end-r) throw Error()
                    if (now.every(v => v === value)) { r = end; continue }
                    if (now.some(v => v != null)) throw Error()
                }
                while (r<end) { out.rows[r].cells[c].value = value; r++ }
            }
        }
        if (JSON.stringify(read(out)) !== JSON.stringify(values) ||
            JSON.stringify(read(table)) !== snapshot || !app.frontmost() ||
            app.documents[0].id() !== id || conflicts()) throw Error()
        created.name = q.sheet
        if (JSON.stringify(read(book.sheets.byName(q.sheet).tables[0])) !== JSON.stringify(values)) throw Error()
        return JSON.stringify('verified')
    }
    """#
}
