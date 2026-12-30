import CoreServices
import Foundation
import os
import UniformTypeIdentifiers

/// Finds a file the way people ask for one: by some words of its name, its kind, and the folder it is in.
struct FileFinder {
    private struct Found { let url: URL, isFolder: Bool, bytes: Int, changed: Date }

    /// A literal document name from the user's words. A ranked or unfinished search cannot authorize an open.
    struct Reference: Equatable, Sendable {
        let name: String
        let parent: String?
        let path: URL?

        private static let literal = #/(?:^|[\s“"'])((?:~?\/(?:[\p{L}\p{N}_.-]+\/)*)?(?:[\p{L}\p{N}_-]+\.){1,4}[\p{L}0-9]{1,12})(?=$|[\s,!?;”"']|\.(?:$|\s))/#

        init?(_ request: String) {
            guard request.utf8.count <= 4096, request.contains(".") || request.localizedCaseInsensitiveContains(" dot ") else { return nil }
            let words = request.replacing(#/(?i) dot /#, with: ".")
            let names = Set(words.matches(of: Self.literal).compactMap { match -> String? in
                let token = String(match.1)
                guard token.utf8.count <= 1024, let ext = token.split(separator: ".").last?.lowercased(),
                      !["ai", "app", "com"].contains(ext), let type = UTType(filenameExtension: ext), type.isDeclared,
                      [.text, .pdf, .image, .spreadsheet, .presentation].contains(where: { type.conforms(to: $0) }),
                      !type.conforms(to: .script), !type.conforms(to: .executable), !PreparedText.isSecret(token) else { return nil }
                return token
            })
            guard names.count == 1, let token = names.first else { return nil }
            let folders = Set(words.lowercased().matches(of: #/\b(?:open|go to|in|under|inside|from) (?:the |my )?([\p{L}\p{N}_-]+) folder\b/#).map { String($0.1) })
            guard folders.count <= 1 else { return nil }
            parent = folders.first
            path = token.contains("/") ? URL(filePath: (token as NSString).expandingTildeInPath, directoryHint: .notDirectory).standardizedFileURL : nil
            name = (path?.lastPathComponent ?? token).lowercased()
            if let path, !matches(path) { return nil }
        }

        var canPrepare: Bool {
            guard let path else { return true }
            return path.path.hasPrefix(FileManager.default.homeDirectoryForCurrentUser.path + "/") && !isGuarded(path)
        }

        func matches(_ url: URL) -> Bool {
            guard url.lastPathComponent.lowercased() == name,
                  parent == nil || parent == url.deletingLastPathComponent().lastPathComponent.lowercased() else { return false }
            guard let path, url.standardizedFileURL.path != path.path else { return true }
            guard url.path.caseInsensitiveCompare(path.path) == .orderedSame, let original = Document(path) else { return false }
            return original == Document(url)
        }

        static func permitsSelection(_ document: URL?, request: String) -> Bool {
            if let asked = Self(request) { return document.map(asked.matches) == true }
            return request.utf8.count <= 4096 && !request.localizedCaseInsensitiveContains(" dot ") && request.firstMatch(of: literal) == nil
        }
    }

    struct Document: Equatable, Sendable {
        let url: URL
        private let device: dev_t, node: ino_t, size: off_t
        private let seconds: Int, nanos: Int

        init?(_ file: URL) {
            let path = file.standardizedFileURL
            guard path.isFileURL, !isClutter(path.path) else { return nil }
            // Foundation spells the system aliases /var and /tmp without their /private prefix.
            let native = path.path.hasPrefix("/var/") || path.path.hasPrefix("/tmp/") ? "/private" + path.path : path.path
            let fd = Darwin.open(native, O_EVTONLY | O_CLOEXEC | O_NOFOLLOW_ANY | O_NONBLOCK)
            guard fd >= 0 else { return nil }
            defer { Darwin.close(fd) }
            var info = stat()
            guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_mode & 0o111 == 0 else { return nil }
            var bytes = [CChar](repeating: 0, count: Int(MAXPATHLEN))
            guard fcntl(fd, F_GETPATH, &bytes) == 0 else { return nil }
            let actual = URL(fileURLWithFileSystemRepresentation: bytes, isDirectory: false, relativeTo: nil)
            guard actual.path.caseInsensitiveCompare(native) == .orderedSame else { return nil }
            (url, device, node, size) = (actual, info.st_dev, info.st_ino, info.st_size)
            (seconds, nanos) = (info.st_mtimespec.tv_sec, info.st_mtimespec.tv_nsec)
        }

        var isCurrent: Bool { Self(url) == self }
    }

    /// Search metadata only. The owning turn can discard this task as soon as the speaker corrects the name.
    struct Lookup: Sendable {
        let reference: Reference
        let result: Task<Document?, Never>

        init(_ reference: Reference) {
            self.reference = reference
            result = Task.detached(priority: .userInitiated) {
                guard !Task.isCancelled else { return nil }
                if let path = reference.path { return Document(path) }
                let matches = await indexed(["kMDItemFSName == \"\(reference.name)\"c"], in: FileManager.default.homeDirectoryForCurrentUser, needsAll: true)
                let exact = matches.filter { reference.matches($0.url) }
                guard !Task.isCancelled, exact.count == 1 else { return nil }
                return Document(exact[0].url)
            }
        }
    }

    private let words: [String], kind: Kind?, folder: URL?, wants: String
    private static let most = 10, patience: Duration = .milliseconds(1500), slowIndex: Duration = .seconds(4)
    private static let filler: Set<String> = ["the", "a", "an", "my", "that", "file", "files", "document", "called", "named", "with", "name", "about", "newest", "latest", "recent", "last", "most", "of", "all", "any", "for", "and"]
    private static let folderHint = #/(?i)(.*?)\s*\b(?:in|inside|under|from|on)\s+(?:the\s+|my\s+)?(\S.*?)(?:\s+folder)?/#
    private static let clutter = #/\/(?:\.[^\/]+|node_modules|DerivedData|target|__pycache__|[^\/]+\.(?:app|framework|xcassets|photoslibrary))\/|\/\.[^\/]+$/#
    private static let privatePrefix = #/^\/private(?=\/(?:tmp|var|etc)\b)/#

    private enum Kind {
        case type(UTType), folder

        init?(_ word: String) {
            switch word {
            case "pdf", "pdfs": self = .type(.pdf)
            case "photo", "photos", "picture", "pictures", "image", "images", "screenshot", "screenshots": self = .type(.image)
            case "video", "videos", "movie", "movies", "recording", "recordings": self = .type(.audiovisualContent)
            case "song", "songs", "audio", "music": self = .type(.audio)
            case "spreadsheet", "spreadsheets": self = .type(.spreadsheet)
            case "presentation", "presentations", "slides", "deck": self = .type(.presentation)
            case "zip", "archive", "archives": self = .type(.archive)
            case "folder", "folders": self = .folder
            default: return nil
            }
        }

        /// "Screenshot" says what a file is called as well.
        static func isInNames(_ word: String) -> Bool { word.hasPrefix("screenshot") || word.hasPrefix("recording") }

        func takes(_ found: Found) -> Bool {
            switch self {
            case .folder: found.isFolder
            case .type(let type): !found.isFolder && UTType(filenameExtension: found.url.pathExtension)?.conforms(to: type) == true
            }
        }

        var query: String {
            switch self {
            case .folder: "kMDItemContentType == \"public.folder\""
            case .type(let type): "kMDItemContentTypeTree == \"\(type.identifier)\""
            }
        }
    }

    init(_ text: String) {
        var text = text.trimmingCharacters(in: .whitespacesAndNewlines), folder: URL?
        if let match = text.wholeMatch(of: Self.folderHint), let place = Self.place(String(match.2)) { (text, folder) = (String(match.1), place) }
        self.folder = folder
        wants = text
        let all = PreparedText.key(text).split { !$0.isLetter && !$0.isNumber }.map(String.init).filter { !Self.filler.contains($0) }
        kind = all.lazy.compactMap(Kind.init).first
        words = all.filter { Kind($0) == nil || Kind.isInNames($0) && all.count == 1 }
    }

    private static func place(_ name: String) -> URL? {
        if let path = AppTools.path(name) { return path }
        let home = FileManager.default.homeDirectoryForCurrentUser
        switch name.lowercased() {
        case "downloads", "documents", "desktop", "movies", "music", "pictures": return home.appending(path: name.capitalized)
        case "tmp", "temp", "/tmp": return URL(filePath: "/tmp")
        case "home", "home folder", "~": return home
        case "icloud", "icloud drive": return home.appending(path: "Library/Mobile Documents/com~apple~CloudDocs")
        default: return nil
        }
    }

    /// Where the model thought the file was is often a guess.
    func told() async -> String {
        let (told, isFound) = await search()
        // "My bazaar wish list" is kept on a site, not in a file.
        guard !isFound, !words.isEmpty, kind == nil else { return told }
        return told + ". What the user means may be kept in an app or on a site instead of in a file: the step open <its name> goes there"
    }

    private func search() async -> (told: String, isFound: Bool) {
        if let folder, await AppTools.isThere(folder) == false {
            guard let meant = AppTools.meant(by: folder) else { return await FileFinder(wants).search(after: "There is no folder \(Self.short(folder)). \(await AppTools.likeIt(folder))Elsewhere: ") }
            return await FileFinder("\(wants) in \(meant.path)").search(after: "There is no folder \(Self.short(folder)), but there is \(Self.short(meant)). ")
        }
        guard let folder, !words.isEmpty else {
            let inside = words.isEmpty ? nil : Task { await holding() }
            return await toldHere(await named(), holding: inside)
        }
        // The index can take seconds, so the whole Mac is asked along with the folder.
        let there = Task { await Self.within(folder) { _ in true } }, elsewhere = Task { [wants] in await FileFinder(wants).named() }, inside = Task { await holding() }
        let here = await named()
        guard here.0.isEmpty else { return await toldHere(here, in: there, holding: inside) }
        let late = best(await there.value ?? []).0
        guard late.isEmpty else { return await toldHere(here, in: there, ranked: late, holding: inside) }
        let (found, hasAll) = await elsewhere.value
        guard !found.isEmpty, hasAll else { return await toldHere(here, in: there, ranked: late, holding: inside) }
        let isSeen = await there.value?.isEmpty == false
        return ("\(isSeen ? "Nothing in \(Self.short(folder)) is called that." : Self.unseen(folder)) Found elsewhere, best first: \(Self.list(found))", true)
    }

    private func search(after note: String) async -> (told: String, isFound: Bool) {
        let (told, isFound) = await search()
        return (note + told, isFound)
    }

    /// What was just saved there is there all the same, and a model that is told otherwise saves it again.
    private static func unseen(_ folder: URL) -> String { "Perry can't see into \(short(folder)), because it is empty or macOS doesn't allow it. This doesn't mean the file isn't there. A Finder window of it shows what is." }

    private func toldHere(_ found: ([Found], hasAll: Bool), in listing: Task<[Found]?, Never>? = nil, ranked: [Found]? = nil, holding inside: Task<[Found], Never>? = nil) async -> (told: String, isFound: Bool) {
        let place = folder.map { "in \(Self.short($0))" } ?? "on this Mac", called = words.joined(separator: " ")
        let (named, hasAll) = found
        if !named.isEmpty, hasAll { return ("\(named.count == 1 ? "Found" : "Found, best first"): \(Self.list(named))", true) }
        let holding = if words.isEmpty { [Found]() } else if let inside { await inside.value } else { await holding() }
        if !holding.isEmpty { return ("No name \(place) has all of “\(called)” in it, but these files have it inside, newest first: \(Self.list(holding))" + (named.isEmpty ? "" : ". Closest by name: \(Self.list(Array(named.prefix(4))))"), true) }
        if !named.isEmpty { return ("No name \(place) has all of “\(called)” in it. Closest: \(Self.list(named))", false) }
        guard let folder else { return ("No file \(place) has \(wants) in its name or its text. Try fewer words, or one that would be in its name", false) }
        guard let there = if let listing { await listing.value } else { await Self.within(folder, where: { _ in true }) } else { return ("\(Self.short(folder)) didn't answer. It may be in a cloud, or macOS may be asking the user whether Perry may look in it. Look for it in Finder or in an Open window instead", true) }
        let late = ranked ?? best(there).0
        guard late.isEmpty else { return ("Found, best first: \(Self.list(late))", true) }
        guard !there.isEmpty else { return (Self.isGuarded(folder) ? Self.unseen(folder) : "\(Self.short(folder)) is empty", true) }
        return ("\(words.isEmpty ? "Nothing of that kind is \(place)." : "Nothing \(place) is called \(called).") The newest there: \(Self.list(Self.newest(there)))", false)
    }

    /// How well a name answers to the words: how many of them it has, and then how closely. People say "shopping" for shop.txt.
    private func score(_ found: Found) -> (count: Int, sum: Int) {
        let filename = found.url.lastPathComponent
        // With no words, only a wordless name or stem earns the whole-name bonus.
        if words.isEmpty, let first = filename.first, first.isLetter || first.isNumber, filename.utf8.allSatisfy({ $0 < 128 }) { return (0, 0) }
        let name = PreparedText.key(filename), parts = name.split { !$0.isLetter && !$0.isNumber }
        let scores = words.map { word in
            parts.contains { $0 == word } ? 3 : parts.contains { min($0.count, word.count) >= 3 && ($0.hasPrefix(word) || word.hasPrefix($0)) } ? 2 : name.contains(word) ? 1 : 0
        }
        // "The w14 recipe" can be recipe.txt in a folder called w14.
        let holder = PreparedText.key(found.url.deletingLastPathComponent().lastPathComponent).split { !$0.isLetter && !$0.isNumber }, held = zip(words, scores).count { word, score in score == 0 && holder.contains { $0 == word } }
        // "rc30" is the folder of that name before anything else that has it in its own.
        let isWhole = parts.map(String.init) == words || PreparedText.key(found.url.deletingPathExtension().lastPathComponent).split { !$0.isLetter && !$0.isNumber }.map(String.init) == words
        return (scores.count { $0 > 0 } + held, scores.reduce(0, +) + held + (isWhole ? 1 : 0))
    }

    private func best(_ found: [Found]) -> ([Found], hasAll: Bool) {
        let scored = found.filter { kind?.takes($0) != false }.map { (file: $0, score: score($0)) }
        guard let most = scored.map(\.score.count).max(), most > 0 || words.isEmpty else { return ([], false) }
        let kept = scored.filter { $0.score.count == most }.sorted { ($0.score.sum, $0.file.changed) > ($1.score.sum, $1.file.changed) }
        return (kept.prefix(Self.most).map(\.file), most == words.count)
    }

    private func named() async -> ([Found], hasAll: Bool) {
        if let folder, !Self.isGuarded(folder) { return best(await Self.within(folder) { _ in true } ?? []) }
        let stems = words.map { "kMDItemFSName == \"*\($0.prefix(4))*\"cd" }
        async let elsewhere = folder == nil ? Self.within(URL(filePath: "/tmp")) { _ in true } ?? [] : []
        let scope = folder ?? FileManager.default.homeDirectoryForCurrentUser
        let some = stems.count > 1 ? Task { [narrowed] in await Self.indexed(["(\(stems.joined(separator: " || ")))"] + narrowed, in: scope) } : nil
        let all = best(await Self.indexed(stems + narrowed, in: scope) + elsewhere)
        guard !all.hasAll, stems.count > 1 else { return all }
        let loose = await some?.value ?? []
        return best(await loose + elsewhere)
    }

    private func holding() async -> [Found] {
        guard folder.map(Self.isGuarded) ?? true else { return [] }
        let found = await Self.indexed(words.map { "kMDItemTextContent == \"\($0)\"cd" } + narrowed, in: folder ?? FileManager.default.homeDirectoryForCurrentUser)
        return Self.newest(found.filter { kind?.takes($0) != false })
    }

    private var narrowed: [String] {
        (kind.map { [$0.query] } ?? (words.isEmpty ? ["kMDItemContentTypeTree == \"public.content\""] : [])) + (words.isEmpty ? ["kMDItemFSContentChangeDate >= $time.today(-90)"] : [])
    }

    /// macOS asks the user before it lets an app list these.
    private static func isGuarded(_ folder: URL) -> Bool {
        let path = folder.path, home = FileManager.default.homeDirectoryForCurrentUser.path
        return path == home || ["Desktop", "Documents", "Downloads", "Library"].contains { path.hasPrefix("\(home)/\($0)") }
    }

    /// Nothing a person would call a file of theirs.
    private static func isClutter(_ path: String) -> Bool {
        path.firstMatch(of: Self.clutter) != nil || path.contains("/Library/") && !path.contains("/Mobile Documents/")
    }

    private static func read(_ url: URL) -> Found? {
        guard let values = try? url.resourceValues(forKeys: [.isDirectoryKey, .isPackageKey, .fileSizeKey, .contentModificationDateKey, .addedToDirectoryDateKey]) else { return nil }
        return Found(url: url, isFolder: values.isDirectory == true && values.isPackage != true, bytes: values.fileSize ?? 0,
                     changed: max(values.contentModificationDate ?? .distantPast, values.addedToDirectoryDate ?? .distantPast))
    }

    private static func newest(_ found: [Found]) -> [Found] { Array(found.sorted { $0.changed > $1.changed }.prefix(most)) }

    /// A folder kept in a cloud, or one macOS is asking the user about, can take forever.
    private static func within(_ folder: URL, where isWanted: @escaping @Sendable (Found) -> Bool) async -> [Found]? {
        let seen = OSAllocatedUnfairLock(initialState: [Found]())
        let hasAnswered = await waiting { isLate in
            guard let files = FileManager.default.enumerator(at: folder.resolvingSymlinksInPath(), includingPropertiesForKeys: [.isDirectoryKey, .fileSizeKey, .contentModificationDateKey], options: [.skipsHiddenFiles, .skipsPackageDescendants]) else { return }
            for case let url as URL in files {
                if isLate() { return }
                if files.level > 6 || ["node_modules", "DerivedData", "target"].contains(url.lastPathComponent) { files.skipDescendants() }
                if let found = read(url), isWanted(found) { seen.withLock { $0.append(found) } }
            }
        }
        let found = seen.withLock { $0 }
        return hasAnswered || !found.isEmpty ? found : nil
    }

    private static func indexed(_ parts: [String], in folder: URL, needsAll: Bool = false) async -> [Found] {
        let seen = OSAllocatedUnfairLock(initialState: [Found]()), started = ContinuousClock.now
        let complete = await waiting(needsAll ? patience : slowIndex) { isLate in
            guard let query = MDQueryCreate(kCFAllocatorDefault, parts.joined(separator: " && ") as CFString, nil, nil) else { return }
            // Asked about a folder Perry may not look in, the index never says that it is done.
            MDQuerySetSearchScope(query, [isGuarded(folder) ? FileManager.default.homeDirectoryForCurrentUser.path : folder.path] as CFArray, 0)
            guard MDQueryExecute(query, CFOptionFlags(kMDQueryWantsUpdates.rawValue)) else { return }
            while !MDQueryIsGatheringComplete(query), !isLate() || !needsAll && MDQueryGetResultCount(query) == 0 && ContinuousClock.now < started + slowIndex { CFRunLoopRunInMode(.defaultMode, 0.03, false) }
            defer { MDQueryStop(query) }
            guard !needsAll || MDQueryIsGatheringComplete(query) && MDQueryGetResultCount(query) <= 3000 else { return }
            MDQueryDisableUpdates(query)
            for index in 0..<min(MDQueryGetResultCount(query), 3000) {
                guard let raw = MDQueryGetResultAtIndex(query, index) else { continue }
                let item = Unmanaged<MDItem>.fromOpaque(raw).takeUnretainedValue()
                guard let path = MDItemCopyAttribute(item, kMDItemPath) as? String, path.hasPrefix(folder.path + "/"), !isClutter(path), let found = read(URL(filePath: path)) else { continue }
                seen.withLock { $0.append(found) }
            }
        }
        guard !needsAll || complete else { return [] }
        return seen.withLock { $0 }
    }

    /// False when it never came back.
    private static func waiting(_ limit: Duration = patience, _ work: @escaping @Sendable (_ isLate: () -> Bool) -> Void) async -> Bool {
        let deadline = ContinuousClock.now + patience
        return await withCheckedContinuation { (done: CheckedContinuation<Bool, Never>) in
            let isWaiting = OSAllocatedUnfairLock(initialState: true)
            func finish(_ hasAnswered: Bool) { if isWaiting.withLock({ let was = $0; $0 = false; return was }) { done.resume(returning: hasAnswered) } }
            Thread.detachNewThread { work { ContinuousClock.now >= deadline }; finish(true) }
            DispatchQueue.global().asyncAfter(deadline: .now() + .milliseconds(500) + .nanoseconds(Int(limit / .nanoseconds(1)))) { finish(false) }
        }
    }

    static func short(_ url: URL) -> String { (url.path as NSString).abbreviatingWithTildeInPath.replacing(Self.privatePrefix, with: "") }

    private static func list(_ found: [Found]) -> String {
        found.map { file in
            let size = file.isFolder ? "folder" : file.bytes.formatted(.byteCount(style: .file))
            return "\(short(file.url)) (\(size), \(file.changed.formatted(.relative(presentation: .named))))"
        }.joined(separator: " | ")
    }
}
