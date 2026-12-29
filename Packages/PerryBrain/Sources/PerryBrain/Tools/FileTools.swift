import Darwin
import Foundation
import PerryCore

public struct WorkspaceEntry: Sendable, Equatable {
    public var path: String
    public var isDirectory: Bool
    public var byteCount: Int64
    public var modified: Date?

    public init(path: String, isDirectory: Bool, byteCount: Int64, modified: Date?) {
        self.path = path
        self.isDirectory = isDirectory
        self.byteCount = byteCount
        self.modified = modified
    }
}

public struct WorkspaceFileError: Error, Sendable, Equatable, LocalizedError {
    public let message: String
    public init(_ message: String) { self.message = message }
    public var errorDescription: String? { message }
}

public struct LocalWorkspaceFiles: Sendable {
    public static let maximumWriteBytes = 8 * 1_024 * 1_024
    public static let maximumReadBytes = 8 * 1_024 * 1_024

    private let rootURL: URL
    private let rootPath: String

    public init(root: URL) throws {
        let resolved = root.resolvingSymlinksInPath().standardizedFileURL
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: resolved.path, isDirectory: &isDirectory),
              isDirectory.boolValue else {
            throw WorkspaceFileError("workspace root does not exist: \(root.path)")
        }
        self.rootURL = resolved
        self.rootPath = resolved.path.hasSuffix("/") ? resolved.path : resolved.path + "/"
    }

    fileprivate func resolve(_ relative: String, create: Bool = false) throws -> URL {
        let trimmed = relative.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, trimmed != "/" else { return rootURL }
        guard !trimmed.hasPrefix("/"), !trimmed.contains("\0") else {
            throw WorkspaceFileError("path must be relative to the workspace")
        }
        let candidate = rootURL.appendingPathComponent(trimmed).standardizedFileURL
        guard candidate.path == rootURL.path || candidate.path.hasPrefix(rootPath) else {
            throw WorkspaceFileError("path escapes the workspace: \(trimmed)")
        }
        if create {
            let parent = candidate.deletingLastPathComponent()
            let realParent = parent.resolvingSymlinksInPath().standardizedFileURL
            guard realParent.path == rootURL.path || realParent.path.hasPrefix(rootPath) else {
                throw WorkspaceFileError("path escapes the workspace: \(trimmed)")
            }
            var isDirectory: ObjCBool = false
            guard FileManager.default.fileExists(atPath: realParent.path, isDirectory: &isDirectory),
                  isDirectory.boolValue else {
                throw WorkspaceFileError("parent directory does not exist: \(parent.path)")
            }
            return realParent.appendingPathComponent(candidate.lastPathComponent)
        }
        let resolved = candidate.resolvingSymlinksInPath().standardizedFileURL
        guard resolved.path == rootURL.path || resolved.path.hasPrefix(rootPath) else {
            throw WorkspaceFileError("path escapes the workspace: \(trimmed)")
        }
        return resolved
    }

    private func relativePath(of url: URL) -> String {
        let resolved = url.resolvingSymlinksInPath().standardizedFileURL.path
        return resolved.hasPrefix(rootPath) ? String(resolved.dropFirst(rootPath.count)) : url.lastPathComponent
    }

    public func list(path: String) async throws -> [WorkspaceEntry] {
        let url = try resolve(path.isEmpty ? "." : path)
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory),
              isDirectory.boolValue else {
            throw WorkspaceFileError("not a directory: \(path)")
        }
        let children = try FileManager.default.contentsOfDirectory(
            at: url,
            includingPropertiesForKeys: [.isDirectoryKey, .fileSizeKey, .contentModificationDateKey],
            options: [.skipsHiddenFiles]
        )
        return try children.map { child in
            let values = try child.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey, .contentModificationDateKey])
            return WorkspaceEntry(
                path: relativePath(of: child),
                isDirectory: values.isDirectory ?? false,
                byteCount: Int64(values.fileSize ?? 0),
                modified: values.contentModificationDate
            )
        }.sorted { $0.path.localizedCompare($1.path) == .orderedAscending }
    }

    public func read(path: String, maxBytes: Int) async throws -> (text: String, byteCount: Int64, truncated: Bool) {
        let url = try resolve(path)
        let cap = min(max(1, maxBytes), Self.maximumReadBytes)
        let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
        guard (attributes[.type] as? FileAttributeType) == .typeRegular else {
            throw WorkspaceFileError("not a regular file: \(path)")
        }
        let byteCount = (attributes[.size] as? Int64) ?? 0
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        let data = try handle.read(upToCount: cap + 1) ?? Data()
        let truncated = data.count > cap
        let slice = truncated ? data.prefix(cap) : data[...]
        guard let text = String(data: slice, encoding: .utf8) else {
            throw WorkspaceFileError("not UTF-8 text: \(path)")
        }
        return (text, byteCount, truncated)
    }

    public func write(path: String, contents: String) async throws {
        let bytes = Data(contents.utf8)
        guard bytes.count <= Self.maximumWriteBytes else {
            throw WorkspaceFileError("contents exceed \(Self.maximumWriteBytes) bytes")
        }
        let url = try resolve(path, create: true)
        do {
            try ToolContext.requireDispatch()
            try bytes.write(to: url, options: .withoutOverwriting)
        } catch let error as CocoaError where error.code == .fileWriteFileExists {
            throw WorkspaceFileError("already exists: \(path) — use files.overwrite")
        }
    }

    /// Replaces the file and returns the text it held, for undo. Returns the existing text without rewriting when nothing changes.
    public func overwrite(path: String, contents: String) async throws -> String? {
        let bytes = Data(contents.utf8)
        guard bytes.count <= Self.maximumWriteBytes else {
            throw WorkspaceFileError("contents exceed \(Self.maximumWriteBytes) bytes")
        }
        let url = try resolve(path, create: true)
        var info = Darwin.stat()
        let exists = lstat(url.path, &info) == 0
        if exists, info.st_mode & S_IFMT == S_IFDIR {
            throw WorkspaceFileError("a folder is in the way: \(path)")
        }
        if exists, info.st_mode & S_IFMT != S_IFREG {
            throw WorkspaceFileError("expected a regular file: \(path)")
        }
        let existing = exists ? Self.stableSnapshot(of: url) : nil
        if let existing, existing == bytes {
            return String(data: existing, encoding: .utf8)
        }
        let tmp = url.deletingLastPathComponent().appendingPathComponent(".perry-\(UUID().uuidString)")
        try ToolContext.requireDispatch()
        try bytes.write(to: tmp, options: .withoutOverwriting)
        defer { try? FileManager.default.removeItem(at: tmp) }
        if exists {
            try ToolContext.requireDispatch()
            _ = try FileManager.default.replaceItemAt(url, withItemAt: tmp)
        } else {
            try ToolContext.requireDispatch()
            try FileManager.default.moveItem(at: tmp, to: url)
        }
        return existing.flatMap { String(data: $0, encoding: .utf8) }
    }

    /// One bounded read of the file that is about to be replaced. Returns nil when it is too large, unreadable or changed while being read, so undo is never built from a mixed read.
    static func stableSnapshot(of url: URL) -> Data? {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        func signature() -> (size: off_t, seconds: Int, nanos: Int)? {
            var info = Darwin.stat()
            guard fstat(handle.fileDescriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { return nil }
            return (info.st_size, info.st_mtimespec.tv_sec, info.st_mtimespec.tv_nsec)
        }
        guard let before = signature(), before.size <= off_t(maximumWriteBytes),
              let data = try? (handle.read(upToCount: maximumWriteBytes + 1) ?? Data()),
              data.count == Int(before.size),
              let after = signature(),
              after == before else { return nil }
        return data
    }

    public func makeDirectory(path: String) async throws {
        var url = try resolve(path)
        var pending: [URL] = []
        var isDirectory: ObjCBool = false
        while !FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory) {
            pending.append(url)
            url = url.deletingLastPathComponent()
            _ = try resolve(url.path == rootURL.path ? "." : relativePath(of: url), create: false)
        }
        guard isDirectory.boolValue else {
            throw WorkspaceFileError("a file is in the way: \(path)")
        }
        for directory in pending.reversed() {
            try ToolContext.requireDispatch()
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        }
    }

    public func move(source: String, destination: String) async throws {
        let sourceURL = try resolve(source)
        guard FileManager.default.fileExists(atPath: sourceURL.path) else {
            throw WorkspaceFileError("no such file: \(source)")
        }
        let destinationURL = try resolve(destination, create: true)
        guard !FileManager.default.fileExists(atPath: destinationURL.path) else {
            throw WorkspaceFileError("destination exists: \(destination)")
        }
        try ToolContext.requireDispatch()
        try FileManager.default.moveItem(at: sourceURL, to: destinationURL)
    }

    fileprivate static func revision(of url: URL) -> String? {
        var info = Darwin.stat()
        guard lstat(url.path, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { return nil }
        return "\(info.st_dev)-\(info.st_ino)-\(info.st_size)-\(info.st_mtimespec.tv_sec)-\(info.st_mtimespec.tv_nsec)"
    }

    public func trash(path: String, revision: String? = nil) async throws -> String {
        let url = try resolve(path)
        guard FileManager.default.fileExists(atPath: url.path) else {
            throw WorkspaceFileError("no such file: \(path)")
        }
        let rel = relativePath(of: url)
        guard rel != ".trash", !rel.hasPrefix(".trash/") else {
            throw WorkspaceFileError("already in trash: \(path)")
        }
        let trashDir = rootURL.appendingPathComponent(".trash", isDirectory: true)
        try ToolContext.requireDispatch()
        try FileManager.default.createDirectory(at: trashDir, withIntermediateDirectories: true)
        guard try resolve(".trash").path == trashDir.path else {
            throw WorkspaceFileError("The trash directory must be inside the workspace.")
        }
        let stamp = Int(Date().timeIntervalSince1970 * 1000)
        var candidate = trashDir.appendingPathComponent("\(stamp)-\(url.lastPathComponent)")
        var counter = 1
        while FileManager.default.fileExists(atPath: candidate.path) {
            counter += 1
            candidate = trashDir.appendingPathComponent("\(stamp)-\(counter)-\(url.lastPathComponent)")
        }
        if let revision {
            guard try resolve(path, create: true) == url, Self.revision(of: url) == revision else {
                throw WorkspaceFileError("The exported table has changed. Kept the current file.")
            }
        }
        try Task.checkCancellation()
        try ToolContext.requireDispatch()
        try FileManager.default.moveItem(at: url, to: candidate)
        return relativePath(of: candidate)
    }
}

public enum FileToolExecutors {
    public static func make(backend: LocalWorkspaceFiles) -> [any ToolExecutor] {
        [
            ListTool(backend: backend), ReadTool(backend: backend),
            WriteTool(backend: backend), OverwriteTool(backend: backend),
            MkdirTool(backend: backend), MoveTool(backend: backend),
            TrashTool(backend: backend), TableTool(backend: backend),
            SheetTool(backend: backend, restoring: false), SheetTool(backend: backend, restoring: true),
        ]
    }

    private static func json(_ call: ToolCall, _ object: [String: JSONValue]) -> ToolResult {
        let data = (try? JSONValue.object(object).data()) ?? Data()
        return .text(call.id, String(data: data, encoding: .utf8) ?? "{}")
    }

    private static func path(_ call: ToolCall, _ key: String = "path") throws -> String {
        guard let value = call.arguments[key]?.stringValue, !value.isEmpty else {
            throw WorkspaceFileError("missing \(key)")
        }
        return value
    }

    private static func undo(_ tool: String, _ arguments: [String: JSONValue]) -> JSONValue {
        .object(["tool": .string(tool), "arguments": .object(arguments)])
    }

    private struct ListTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.list",
            description: "List files and folders inside the workspace.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object(["path": .object(["type": .string("string")])]),
            ]),
            surfaces: [.agent], readOnly: true
        )
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let entries = try await backend.list(path: call.arguments["path"]?.stringValue ?? ".")
            var shown: [JSONValue] = [], size = 0
            for entry in entries {
                let value = JSONValue.object([
                    "path": .string(entry.path),
                    "isDirectory": .bool(entry.isDirectory),
                    "byteCount": .number(Double(entry.byteCount)),
                ])
                size += ((try? value.data())?.count ?? 0) + 1
                guard size <= MCPServer.maximumResultCharacters else { break }
                shown.append(value)
            }
            var object: [String: JSONValue] = ["entries": .array(shown)]
            if shown.count < entries.count {
                object["truncated"] = .bool(true)
                object["note"] = .string("Cut: showing \(shown.count) of \(entries.count) entries.")
            }
            return FileToolExecutors.json(call, object)
        }
    }

    private struct ReadTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.read",
            description: "Read a UTF-8 text file from the workspace.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "path": .object(["type": .string("string")]),
                    "maxBytes": .object(["type": .string("integer")]),
                ]),
                "required": .array([.string("path")]),
            ]),
            surfaces: [.agent], readOnly: true
        )
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let maxBytes = Int(call.arguments["maxBytes"]?.doubleValue ?? 256 * 1_024)
            let path = try FileToolExecutors.path(call)
            let result = try await backend.read(path: path, maxBytes: maxBytes)
            return FileToolExecutors.json(call, [
                "path": .string(path),
                "text": .string(result.text),
                "byteCount": .number(Double(result.byteCount)),
                "truncated": .bool(result.truncated),
            ])
        }
    }

    private struct SheetTool: ScopedToolExecutor {
        let backend: LocalWorkspaceFiles
        let restoring: Bool

        var spec: ToolSpec {
            let keys = restoring ? ["path", "backup", "revision", "original"] : ["path", "source", "sheet", "column", "equals", "number", "order"]
            var fields = Dictionary(uniqueKeysWithValues: keys.map { ($0, JSONValue.object(["type": .string("string")])) })
            if !restoring {
                fields["over"] = .object(["type": .string("string")])
                fields["order"] = .object(["type": .string("string"), "enum": .array([.string("ascending"), .string("descending")])])
            }
            return ToolSpec(
                name: restoring ? "files.undoSheet" : "files.sheet",
                description: restoring ? "Restore the prior workbook using the exact undo arguments returned by files.sheet." :
                    "In a saved workspace .xlsx workbook at path, add a new sheet named sheet. Use source for the existing sheet name. Select rows where column equals the given text, optionally strictly over a decimal threshold in number, and sort by that number column. Plain data with headers only. Do not use on open or unsaved documents.",
                inputSchema: .object(["type": .string("object"), "properties": .object(fields),
                                      "required": .array(keys.map(JSONValue.string)), "additionalProperties": .bool(false)]),
                tier: .orange, surfaces: [.agent])
        }

        func scope(for call: ToolCall, context: ToolContext) async throws -> ToolApprovalScope {
            guard !context.unattended else { throw WorkspaceFileError("Workbook edits require your approval.") }
            let path = try FileToolExecutors.path(call)
            let url = try backend.resolve(path, create: true)
            guard url.pathExtension.lowercased() == "xlsx", Self.editable(url),
                  let version = LocalWorkspaceFiles.revision(of: url) else { throw WorkbookError.changed }
            var detail = path
            if !restoring {
                let source = try FileToolExecutors.path(call, "source"), sheet = try FileToolExecutors.path(call, "sheet")
                detail += "\nCopy matching rows from “\(source)” to “\(sheet)”."
            }
            return ToolApprovalScope(detail: detail) {
                guard try backend.resolve(path, create: true) == url, Self.editable(url),
                      LocalWorkspaceFiles.revision(of: url) == version else { throw WorkbookError.changed }
            }
        }

        private static func editable(_ url: URL, replacingWith other: URL? = nil) -> Bool {
            var info = Darwin.stat()
            let folder = url.deletingLastPathComponent()
            let locks = ["~$" + url.lastPathComponent, ".~lock." + url.lastPathComponent + "#"]
            guard lstat(url.path, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_nlink == 1,
                  info.st_uid == geteuid(), access(url.path, W_OK) == 0,
                  !locks.contains(where: { FileManager.default.fileExists(atPath: folder.appendingPathComponent($0).path) }) else { return false }
            guard let other else { return true }
            var replacement = Darwin.stat()
            return lstat(other.path, &replacement) == 0 && replacement.st_nlink == 1 &&
                replacement.st_uid == info.st_uid && replacement.st_gid == info.st_gid && replacement.st_mode == info.st_mode
        }

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            guard !context.unattended else { throw WorkspaceFileError("Workbook edits require your approval.") }
            let path = try FileToolExecutors.path(call)
            let url = try backend.resolve(path, create: true)
            guard url.pathExtension.lowercased() == "xlsx", Self.editable(url), let before = LocalWorkspaceFiles.revision(of: url),
                  let bytes = LocalWorkspaceFiles.stableSnapshot(of: url) else { throw WorkbookError.changed }
            try await context.approvalScope?.validate()
            let token = try restoring ? FileToolExecutors.path(call, "backup") : UUID().uuidString
            guard UUID(uuidString: token)?.uuidString == token else { throw WorkbookError.changed }
            let folder = url.deletingLastPathComponent()
            let other = folder.appendingPathComponent(".\(url.lastPathComponent).perry-\(token)")
            let count: Int, replacement: Data
            if restoring {
                guard call.arguments["revision"]?.stringValue == before,
                      let prior = LocalWorkspaceFiles.revision(of: other), prior == call.arguments["original"]?.stringValue,
                      let data = LocalWorkspaceFiles.stableSnapshot(of: other) else { throw WorkbookError.changed }
                replacement = data
                count = 0
            } else {
                (replacement, count) = try Workbook(bytes: bytes).adding(
                    source: FileToolExecutors.path(call, "source"), sheet: FileToolExecutors.path(call, "sheet"), options: call.arguments)
            }
            try await context.checkContinuation()
            guard try backend.resolve(path, create: true) == url else { throw WorkbookError.changed }
            if !restoring {
                try ToolContext.requireDispatch()
                let descriptor = Darwin.open(other.path, O_CREAT | O_WRONLY | O_EXCL | O_NOFOLLOW, 0o600)
                guard descriptor >= 0 else { throw WorkbookError.changed }
                do {
                    let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
                    defer { try? handle.close() }
                    try handle.write(contentsOf: replacement)
                    let source = Darwin.open(url.path, O_RDONLY | O_NOFOLLOW)
                    guard source >= 0 else { throw WorkbookError.changed }
                    defer { Darwin.close(source) }
                    guard fcopyfile(source, descriptor, nil, copyfile_flags_t(COPYFILE_METADATA)) == 0,
                          futimes(descriptor, nil) == 0 else { throw WorkbookError.changed }
                    try handle.synchronize()
                } catch {
                    try? FileManager.default.removeItem(at: other)
                    throw error
                }
            }
            guard let prepared = LocalWorkspaceFiles.revision(of: other) else { throw WorkbookError.changed }
            var exchanged = false
            defer { if !restoring && !exchanged && LocalWorkspaceFiles.revision(of: other) == prepared { try? FileManager.default.removeItem(at: other) } }
            var error: NSError?
            NSFileCoordinator().coordinate(writingItemAt: url, options: .forReplacing, error: &error) { current in
                guard current.path == url.path, Self.editable(current, replacingWith: other),
                      LocalWorkspaceFiles.revision(of: current) == before,
                      LocalWorkspaceFiles.stableSnapshot(of: current) == bytes,
                      LocalWorkspaceFiles.revision(of: other) == prepared, LocalWorkspaceFiles.stableSnapshot(of: other) == replacement,
                      ToolContext.mayDispatch else { return }
                exchanged = renamex_np(current.path, other.path, UInt32(RENAME_SWAP)) == 0
            }
            if let error, !exchanged { throw error }
            guard exchanged else { throw WorkbookError.changed }
            guard let after = LocalWorkspaceFiles.revision(of: url), after == prepared,
                  LocalWorkspaceFiles.stableSnapshot(of: url) == replacement,
                  LocalWorkspaceFiles.revision(of: other) == before, LocalWorkspaceFiles.stableSnapshot(of: other) == bytes else {
                return .unresolved(call.id, "The workbook changed during publication. Both versions were retained. Inspect it before continuing.")
            }
            if restoring {
                if LocalWorkspaceFiles.revision(of: other) == before { try? FileManager.default.removeItem(at: other) }
                return .text(call.id, "Restored and verified the original workbook.")
            }
            return FileToolExecutors.json(call, [
                "path": .string(path), "rows": .number(Double(count)), "verified": .bool(true),
                "undo": FileToolExecutors.undo("files.undoSheet", [
                    "path": .string(path), "backup": .string(token), "revision": .string(after), "original": .string(before)
                ])
            ])
        }
    }

    private enum WorkbookError {
        static let changed = WorkspaceFileError("The workbook or backup changed or is unavailable. Read it again before editing.")
    }

    private struct TableTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.table",
            description: """
            Create a new workspace CSV or TSV from another with the same extension, in one operation. Use for plain UTF-8 tables with a header and no quoted cells or formulas.
            Keep rows where column exactly equals the given text. Sort by the named number column, optionally keeping only values strictly over a decimal threshold. Use exact header names and plain decimals.
            """,
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "source": .object(["type": .string("string")]),
                    "path": .object(["type": .string("string")]),
                    "column": .object(["type": .string("string")]),
                    "equals": .object(["type": .string("string")]),
                    "number": .object(["type": .string("string")]),
                    "over": .object(["type": .string("string")]),
                    "order": .object(["type": .string("string"), "enum": .array([.string("ascending"), .string("descending")])]),
                ]),
                "required": .array(["source", "path", "column", "equals", "number", "order"].map(JSONValue.string)),
                "additionalProperties": .bool(false),
            ]),
            tier: .yellow, surfaces: [.agent]
        )

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let source = try FileToolExecutors.path(call, "source"), path = try FileToolExecutors.path(call)
            let input = try backend.resolve(source), output = try backend.resolve(path, create: true)
            let kind = input.pathExtension.lowercased()
            guard ["csv", "tsv"].contains(kind), output.pathExtension.lowercased() == kind,
                  let sourceRevision = LocalWorkspaceFiles.revision(of: input),
                  let snapshot = LocalWorkspaceFiles.stableSnapshot(of: input),
                  let text = String(data: snapshot, encoding: .utf8) else {
                throw WorkspaceFileError("Use matching CSV or TSV paths and a readable UTF-8 source up to 8 MiB.")
            }
            let chosen = try FileToolExecutors.selectedRows(in: text, separator: kind == "csv" ? "," : "\t", options: call.arguments)
            let lines = text.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
            var data = Data()
            for i in chosen { data.append(contentsOf: lines[i].utf8); data.append(10) }
            let count = chosen.count - 1
            let staged = output.deletingLastPathComponent().appendingPathComponent(".perry-\(UUID().uuidString)")
            try Task.checkCancellation()
            try ToolContext.requireDispatch()
            try data.write(to: staged, options: .withoutOverwriting)
            var published = false
            defer { if !published { try? FileManager.default.removeItem(at: staged) } }
            try await context.checkContinuation()
            guard try backend.resolve(source) == input, try backend.resolve(path, create: true) == output,
                  let revision = LocalWorkspaceFiles.revision(of: staged),
                  LocalWorkspaceFiles.revision(of: input) == sourceRevision,
                  LocalWorkspaceFiles.stableSnapshot(of: input) == snapshot,
                  LocalWorkspaceFiles.revision(of: input) == sourceRevision else {
                throw WorkspaceFileError("The source or destination changed. Read it again.")
            }
            try Task.checkCancellation()
            try ToolContext.requireDispatch()
            guard renamex_np(staged.path, output.path, UInt32(RENAME_EXCL)) == 0 else {
                throw WorkspaceFileError("Could not create a new table at \(path). No file was replaced.")
            }
            published = true
            guard LocalWorkspaceFiles.revision(of: output) == revision,
                  LocalWorkspaceFiles.stableSnapshot(of: output) == data,
                  LocalWorkspaceFiles.revision(of: output) == revision else {
                return .unresolved(call.id, "Published \(path) but could not verify it. Inspect it before making any more changes.")
            }
            return FileToolExecutors.json(call, [
                "path": .string(path), "rows": .number(Double(count)), "verified": .bool(true),
                "undo": FileToolExecutors.undo("files.trash", ["path": .string(path), "revision": .string(revision)]),
            ])
        }

    }

    public static func selectedRows(in text: String, separator: Character, options: JSONValue) throws -> [Int] {
        func decimal(_ value: String) throws -> Decimal {
            guard value.utf8.count <= 32, value.wholeMatch(of: #/-?[0-9]+(?:\.[0-9]+)?/#) != nil,
                  let number = Decimal(string: value, locale: Locale(identifier: "en_US_POSIX")) else {
                throw WorkspaceFileError("Expected a plain decimal value.")
            }
            return number
        }
        let minimum = try options["over"]?.stringValue.map(decimal)
        let descending = options["order"]?.stringValue == "descending"
        let lines = text.split(maxSplits: 100_002, omittingEmptySubsequences: false, whereSeparator: \.isNewline)
        guard lines.count <= 100_001 || (lines.count == 100_002 && lines.last?.isEmpty == true),
              let first = lines.first, !first.isEmpty, !text.contains("\""), !text.contains("\0") else {
            throw WorkspaceFileError("Use a plain table of up to 100,000 rows without quoted fields.")
        }
        let names = first.split(separator: separator, maxSplits: 256, omittingEmptySubsequences: false).map(String.init)
        guard names.count <= 256, !names.contains(""), Set(names).count == names.count,
              let filter = names.firstIndex(where: { $0 == options["column"]?.stringValue }),
              let numeric = names.firstIndex(where: { $0 == options["number"]?.stringValue }),
              let match = options["equals"]?.stringValue else { throw WorkspaceFileError("Expected unique column names and both requested columns.") }
        var rows: [(value: Decimal, index: Int)] = []
        for (index, line) in lines.enumerated() {
            if index.isMultiple(of: 256) { try Task.checkCancellation() }
            if line.isEmpty && index == lines.count - 1 { break }
            let cells = line.split(separator: separator, maxSplits: names.count, omittingEmptySubsequences: false)
            guard cells.count == names.count, !cells.contains(where: { $0.drop(while: \.isWhitespace).first == "=" }) else {
                throw WorkspaceFileError("Column count changed or a formula was found on line \(index + 1).")
            }
            guard index != 0, cells[filter] == match else { continue }
            let value = try decimal(String(cells[numeric]))
            if let minimum, value <= minimum { continue }
            rows.append((value, index))
        }
        rows.sort { descending ? $0.value > $1.value : $0.value < $1.value }
        return [0] + rows.map(\.index)
    }

    private struct WriteTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.write",
            description: "Create a new UTF-8 file in the workspace. Fails if it exists.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "path": .object(["type": .string("string")]),
                    "contents": .object(["type": .string("string")]),
                ]),
                "required": .array([.string("path"), .string("contents")]),
            ]),
            tier: .yellow, surfaces: [.agent]
        )
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let path = try FileToolExecutors.path(call)
            guard let contents = call.arguments["contents"]?.stringValue else {
                throw WorkspaceFileError("missing contents")
            }
            try await backend.write(path: path, contents: contents)
            return FileToolExecutors.json(call, [
                "path": .string(path),
                "created": .bool(true),
                "undo": FileToolExecutors.undo("files.trash", ["path": .string(path)]),
            ])
        }
    }

    private struct OverwriteTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.overwrite",
            description: "Replace the contents of a workspace file (or create it).",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "path": .object(["type": .string("string")]),
                    "contents": .object(["type": .string("string")]),
                ]),
                "required": .array([.string("path"), .string("contents")]),
            ]),
            tier: .yellow, surfaces: [.agent]
        )
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let path = try FileToolExecutors.path(call)
            guard let contents = call.arguments["contents"]?.stringValue else {
                throw WorkspaceFileError("missing contents")
            }
            let previous = try await backend.overwrite(path: path, contents: contents)
            var fields: [String: JSONValue] = ["path": .string(path), "overwritten": .bool(true)]
            if let previous {
                fields["undo"] = FileToolExecutors.undo("files.overwrite", [
                    "path": .string(path), "contents": .string(previous),
                ])
            }
            return FileToolExecutors.json(call, fields)
        }
    }

    private struct MkdirTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.mkdir",
            description: "Create a directory in the workspace, including intermediates.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object(["path": .object(["type": .string("string")])]),
                "required": .array([.string("path")]),
            ]),
            tier: .yellow, surfaces: [.agent]
        )
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let path = try FileToolExecutors.path(call)
            try await backend.makeDirectory(path: path)
            return FileToolExecutors.json(call, [
                "path": .string(path),
                "created": .bool(true),
                "undo": FileToolExecutors.undo("files.trash", ["path": .string(path)]),
            ])
        }
    }

    private struct MoveTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.move",
            description: "Move or rename a file inside the workspace.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "source": .object(["type": .string("string")]),
                    "destination": .object(["type": .string("string")]),
                ]),
                "required": .array([.string("source"), .string("destination")]),
            ]),
            tier: .yellow, surfaces: [.agent]
        )
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let source = try FileToolExecutors.path(call, "source")
            let destination = try FileToolExecutors.path(call, "destination")
            try await backend.move(source: source, destination: destination)
            return FileToolExecutors.json(call, [
                "source": .string(source),
                "destination": .string(destination),
                "undo": FileToolExecutors.undo("files.move", [
                    "source": .string(destination), "destination": .string(source),
                ]),
            ])
        }
    }

    private struct TrashTool: ToolExecutor {
        let backend: LocalWorkspaceFiles
        let spec = ToolSpec(
            name: "files.trash",
            description: "Move a workspace file or folder to the workspace .trash (restorable via files.move).",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object(["path": .object(["type": .string("string")]), "revision": .object(["type": .string("string")])]),
                "required": .array([.string("path")]),
            ]),
            tier: .yellow, surfaces: [.agent]
        )
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let path = try FileToolExecutors.path(call)
            try await context.checkContinuation()
            let trashedTo = try await backend.trash(path: path, revision: call.arguments["revision"]?.stringValue)
            return FileToolExecutors.json(call, [
                "path": .string(path), "trashedTo": .string(trashedTo),
                "undo": FileToolExecutors.undo("files.move", [
                    "source": .string(trashedTo), "destination": .string(path),
                ]),
            ])
        }
    }
}
