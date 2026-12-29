import AppKit
import PerryBrain
import UniformTypeIdentifiers

/// What people otherwise do in Finder by hand: a file is copied, moved, renamed or binned, or a folder is made.
struct FileStep: Equatable, Sendable {
    enum Action: String, Sendable { case copy, move, bin, attach, folder = "make folder" }

    let action: Action, from: String, to: String?
    /// "copy a to b to c" can be cut in two places, and only what is on the disk says which.
    private let words: String

    private static let folderPattern = #/(?i)(?:make|create|new|add)\s+(?:a\s+)?(?:new\s+)?folder\s+(?:called\s+|named\s+|at\s+)?(["“']?[~\/].+)/#
    private static let binPattern = #/(?i)(?:bin|trash)\s+(?:the\s+)?(?:files?|folders?)?\s*(["“']?\S.*)/#
    private static let attachPattern = #/(?i)(?:attach|insert|paste)\s+(?:the\s+)?(?:files?\s+)?(["“']?\S.*)/#
    private static let movePattern = #/(?i)(copy|duplicate|move|rename)\s+(?:the\s+)?((?:files?|folders?)\s+)?(\S.*?)\s+(?:to|as|into)\s+(\S.*)/#
    private static let pathStart = #/^["“']?[~\/]/#
    private static let fileEnd = #/\.\w{1,5}["”']?$/#
    private static let destinationSeparator = #/(?i)\s+(?:to|as|into)\s+/#

    init?(_ text: String) {
        if let match = text.wholeMatch(of: Self.folderPattern) {
            (action, from, to, words) = (.folder, Self.bare(String(match.1)), nil, "")
        } else if let match = text.wholeMatch(of: Self.binPattern), Self.isFile(String(match.1)) {
            (action, from, to, words) = (.bin, Self.bare(String(match.1)), nil, "")
        } else if let match = text.wholeMatch(of: Self.attachPattern), Self.isPath(String(match.1)) || text.lowercased().hasPrefix("attach file ") {
            (action, from, to, words) = (.attach, Self.bare(String(match.1)), nil, "")
        } else if let match = text.wholeMatch(of: Self.movePattern), match.2 != nil || Self.isPath(String(match.3)) {
            (action, from, to) = (["copy", "duplicate"].contains(match.1.lowercased()) ? .copy : .move, Self.bare(String(match.3)), Self.bare(String(match.4)))
            words = String(text[match.3.startIndex...])
        } else {
            return nil
        }
    }

    var told: String { to == nil ? "\(action.rawValue) \(action == .folder ? "" : "file ")\(from)" : "\(action.rawValue) file \(from) to \(to ?? "")" }

    private static func bare(_ text: String) -> String { NamedStepsTool.plain(text.trimmingCharacters(in: .whitespaces)).trimmingCharacters(in: ["'"]) }
    private static func isPath(_ text: String) -> Bool { text.firstMatch(of: pathStart) != nil }
    private static func isFile(_ text: String) -> Bool { isPath(text) || text.firstMatch(of: fileEnd) != nil }

    /// The file an app has open, or the folder Finder shows. Finder only says where the things in it are.
    static func open(in pid: pid_t) -> URL? {
        guard let window = AXQuery.frontWindow(AXUIElementCreateApplication(pid)) else { return nil }
        if let file = AXQuery.string(window, kAXDocumentAttribute).flatMap(URL.init(string:)) { return file.isFileURL && !file.path.contains("/Library/Containers/") ? file : nil }
        guard AXQuery.string(window, kAXIdentifierAttribute) == "FinderWindow" else { return nil }
        var queue = [window], index = 0
        while index < queue.count, index < 400 {
            defer { index += 1 }
            if ["AXImage", "AXTextField"].contains(AXQuery.string(queue[index], kAXRoleAttribute)) {
                if let item = AXQuery.raw(queue[index], kAXURLAttribute) as? URL, let file = (item as NSURL).filePathURL { return file.deletingLastPathComponent() }
            } else {
                queue += AXQuery.elements(queue[index], kAXChildrenAttribute)
            }
        }
        return nil
    }

    // MARK: Doing it

    /// `folder` is the one open in Finder, which a name without a path is in.
    func run(in folder: URL?, front pid: pid_t? = nil, context: ToolContext, asked request: String) async throws -> String {
        func place(_ text: String) -> URL? { AppTools.path(text) ?? folder?.appending(path: text) }
        guard var source = place(from) else { throw NamedStepsTool.Stopped(reason: "say where “\(from)” is, as a path. The step find file \(from) tells.") }
        if action == .folder {
            if await AppTools.isThere(source) == true { return "\(Self.short(source)) is already there." }
            try await Self.work { try FileManager.default.createDirectory(at: source, withIntermediateDirectories: true) }
            return "Made the folder \(Self.short(source))."
        }
        var to = to
        if !source.lastPathComponent.contains("*"), await AppTools.isThere(source) != true {
            for cut in words.ranges(of: Self.destinationSeparator) {
                guard let file = place(Self.bare(String(words[..<cut.lowerBound]))), await AppTools.isThere(file) == true else { continue }
                (source, to) = (file, Self.bare(String(words[cut.upperBound...])))
                break
            }
        }
        let files = try await Self.matching(source)
        guard !files.isEmpty else { throw NamedStepsTool.Stopped(reason: "there is no file or folder at \(Self.short(source)). \(await AppTools.likeIt(source))Nothing was changed.") }
        if action == .bin {
            let names = files.prefix(3).map(\.lastPathComponent).joined(separator: ", ") + (files.count > 3 ? " and \(files.count - 3) more" : "")
            if !Leave.wasAsked(.remove, title: "Move to Bin", request: request) {
                guard await Leave.ask("press.remove", "Move \(names) to the Bin", lasts: false, context: context) else {
                    throw NamedStepsTool.Stopped(reason: "the user was asked, and didn't agree to put \(names) in the Bin. Leave it, and finish the rest of what they asked.")
                }
                try await context.checkContinuation()
            }
            try await Self.work { for file in files { try ToolContext.requireDispatch(); try FileManager.default.trashItem(at: file, resultingItemURL: nil) } }
            return "Put in the Bin: \(names)."
        }
        if action == .attach {
            let names = files.prefix(3).map(\.lastPathComponent).joined(separator: ", ") + (files.count > 3 ? " and \(files.count - 3) more" : "")
            guard let pid, try await Clipboard.lend(files.map { [.fileURL: $0.absoluteString] }, to: pid, within: .seconds(2)) else {
                throw NamedStepsTool.Stopped(reason: "nothing here took \(names). Put the cursor where it should go first, or use the button or menu command that adds a file.", needsPicture: true)
            }
            return "Put \(names) in where the cursor was."
        }
        guard let to, let goal = AppTools.path(to) ?? (to.contains("/") ? place(to) : source.deletingLastPathComponent().appending(path: to)) else {
            throw NamedStepsTool.Stopped(reason: "say where it should go, as a path.")
        }
        let action = action, isMany = files.count > 1 || source.lastPathComponent.contains("*")
        let placed: [URL] = try await Self.work {
            var isFolder: ObjCBool = false
            let isInside = FileManager.default.fileExists(atPath: goal.path, isDirectory: &isFolder) && isFolder.boolValue
            if !isInside, isMany || to.hasSuffix("/") { try ToolContext.requireDispatch(); try FileManager.default.createDirectory(at: goal, withIntermediateDirectories: true) }
            let pairs = files.map { file -> (from: URL, to: URL) in
                if isInside || isMany || to.hasSuffix("/") { return (file, goal.appending(path: file.lastPathComponent)) }
                // "Call it budget 2027" leaves the kind of file out, and it stays what it was.
                let isNamed = file.pathExtension.isEmpty || goal.pathExtension.lowercased() == file.pathExtension.lowercased() || UTType(filenameExtension: goal.pathExtension)?.isDynamic == false
                return (file, isNamed ? goal : goal.deletingLastPathComponent().appending(path: "\(goal.lastPathComponent).\(file.pathExtension)"))
            }
            for pair in pairs where FileManager.default.fileExists(atPath: pair.to.path) && !Self.isSame(pair.from, pair.to) {
                throw NamedStepsTool.Stopped(reason: "there already is a \(Self.short(pair.to)), and Perry doesn't write over it by itself. Give another name, or if the user wants that one replaced, bin it first. Nothing was changed.")
            }
            for pair in pairs {
                try ToolContext.requireDispatch()
                if action == .copy { try FileManager.default.copyItem(at: pair.from, to: pair.to) } else { try FileManager.default.moveItem(at: pair.from, to: pair.to) }
            }
            return pairs.map(\.to)
        }
        let verb = action == .copy ? "Copied" : "Moved"
        guard placed.count == 1 else { return "\(verb) \(placed.count) files into \(Self.short(goal)): \(placed.prefix(12).map(\.lastPathComponent).joined(separator: ", "))\(placed.count > 12 ? " and \(placed.count - 12) more" : "")." }
        return "\(verb) \(Self.short(files[0])) to \(Self.short(placed[0]))."
    }

    /// "~/Downloads/*.pdf" is every PDF there.
    private static func matching(_ source: URL) async throws -> [URL] {
        let pattern = source.lastPathComponent, folder = source.deletingLastPathComponent()
        guard pattern.contains("*") else { return await AppTools.isThere(source) == true ? [source] : [] }
        return try await work {
            try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil, options: .skipsHiddenFiles)
                .filter { fnmatch(pattern, $0.lastPathComponent, FNM_CASEFOLD) == 0 }.sorted { $0.lastPathComponent < $1.lastPathComponent }
        }
    }

    /// On a disk that takes capitals and small letters for the same, a new spelling of a name is the file itself.
    private static func isSame(_ one: URL, _ other: URL) -> Bool {
        func id(_ url: URL) -> (any NSObjectProtocol)? { (try? url.resourceValues(forKeys: [.fileResourceIdentifierKey]))?.fileResourceIdentifier }
        return one.path != other.path && id(one)?.isEqual(id(other)) == true
    }

    /// macOS can hold this up for as long as it asks the user whether Perry may touch a folder.
    private static func work<T: Sendable>(_ body: @escaping @Sendable () throws -> T) async throws -> T {
        do { return try await Task(priority: .userInitiated) {
            try ToolContext.requireDispatch()
            return try body()
        }.value } catch let error as CocoaError where [.fileReadNoPermission, .fileWriteNoPermission].contains(error.code) {
            throw NamedStepsTool.Stopped(reason: "macOS doesn't let Perry touch that folder. Do it in Finder instead, where it can: select the file and use the menus.")
        } catch let error as CocoaError {
            throw NamedStepsTool.Stopped(reason: "that didn't work: \(error.localizedDescription)")
        }
    }

    private static func short(_ url: URL) -> String { FileFinder.short(url) }
}
