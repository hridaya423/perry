import AppKit
import os
import PerryBrain
import UniformTypeIdentifiers

struct AppTools {
    static let launchName = "app.launch"
    static let quit = "quit by itself as soon as it was opened"
    static let isUnknown = "no app matches"
    static let isLate = "has no window in front yet"
    let observations: AgentObservationStore
    var executors: [any ToolExecutor] { [LaunchTool(observations: observations)] }

    private struct LaunchTool: ToolExecutor {
        let observations: AgentObservationStore
        let spec = ToolSpec(
            name: AppTools.launchName,
            description: "Launch or activate an app.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "name": .object(["type": .string("string"), "description": .string("Its name, like Notes, or its bundle identifier")]),
                ]),
                "required": .array([.string("name")]),
            ]),
            tier: .yellow,
            surfaces: [.agent]
        )

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let name = call.arguments["name"]?.stringValue
            let bundleID = call.arguments["bundleID"]?.stringValue ?? name.flatMap { $0.contains(".") ? $0 : nil }
            guard name != nil || bundleID != nil else {
                return .text(call.id, "app.launch: pass a name or bundleID", isError: true)
            }
            let resolved = await MainActor.run {
                bundleID.flatMap { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) }
                    ?? name.flatMap(AppTools.app(called:))
            }
            guard let resolved else {
                return .text(call.id, "app.launch: \(AppTools.isUnknown)", isError: true)
            }
            let bundle = Bundle(url: resolved)?.bundleIdentifier
            func running() -> NSRunningApplication? {
                bundle.flatMap {
                    NSRunningApplication.runningApplications(withBundleIdentifier: $0).first {
                        !$0.isTerminated && $0.bundleURL?.standardizedFileURL == resolved.standardizedFileURL
                    }
                }
            }
            var app = running()
            let changes = AXAppChangeMonitor()
            let center = NSWorkspace.shared.notificationCenter
            let observers = [NSWorkspace.didLaunchApplicationNotification, NSWorkspace.didActivateApplicationNotification].map {
                center.addObserver(forName: $0, object: nil, queue: nil) { _ in changes.noteSignal() }
            }
            defer { for observer in observers { center.removeObserver(observer) } }
            let reply = OSAllocatedUnfairLock<(pid: pid_t?, failure: String?)?>(initialState: nil)
            let deadline = ContinuousClock.now + (app == nil ? .seconds(12) : .seconds(6))
            try ToolContext.requireDispatch()
            observations.writes(in: nil, runID: context.runID)
            PerfMark.write("launch.requested", runID: context.runID)
            NSWorkspace.shared.openApplication(at: resolved, configuration: .init()) { opened, error in
                reply.withLock { $0 = (opened?.processIdentifier, error?.localizedDescription) }
                changes.noteSignal()
            }

            var armed: pid_t?
            var acknowledged: ContinuousClock.Instant?
            while !Task.isCancelled {
                let mark = changes.changeCount
                if let result = reply.withLock(\.self) {
                    if acknowledged == nil {
                        acknowledged = .now
                        PerfMark.write("launch.reply", runID: context.runID)
                        if let pid = result.pid { app = NSRunningApplication(processIdentifier: pid) }
                    }
                    if app == nil, let failure = result.failure, running() == nil {
                        return .text(call.id, "app.launch failed: \(failure)", isError: true)
                    }
                }
                if app == nil { app = running() }
                if let app {
                    guard !app.isTerminated else { return .text(call.id, "app.launch: \(resolved.deletingPathExtension().lastPathComponent) \(AppTools.quit)", isError: true) }
                    let pid = app.processIdentifier
                    if Self.isInFront(pid) {
                        PerfMark.write("launch.window", runID: context.runID)
                        return launched(app, resolved, call, context.runID)
                    }
                    if ContinuousClock.now >= deadline || acknowledged.map({ .now - $0 >= .seconds(3) }) == true {
                        if !Keys.isAnswering(pid) { Keys.gaveUp(on: pid) }
                        return launched(app, resolved, call, context.runID)
                    }
                    if armed != pid {
                        armed = pid
                        _ = changes.arm(pid: pid, notifications: AXAppChangeMonitor.windows, timeout: 0.015)
                        continue
                    }
                }
                guard ContinuousClock.now < deadline else {
                    return .text(call.id, "The launch request was sent. Check whether the app opened before trying again.", isError: true)
                }
                _ = await changes.wait(after: mark, within: min(deadline - .now, .milliseconds(50)))
            }
            throw CancellationError()
        }

        private func launched(_ app: NSRunningApplication, _ file: URL, _ call: ToolCall, _ runID: UUID) -> ToolResult {
            let front = EnvironmentProbe.frontmostTarget()
            let arrived = front.processID == app.processIdentifier && front.windowID != nil
            if arrived { observations.writes(in: front, runID: runID) }
            return .text(call.id, #"{"launched":"\#(file.deletingPathExtension().lastPathComponent)","bundleID":"\#(app.bundleIdentifier ?? "")"}"#
                + (arrived ? "" : " It \(AppTools.isLate)."))
        }

        private static func isInFront(_ pid: pid_t) -> Bool {
            let front = EnvironmentProbe.frontmostTarget()
            return front.processID == pid && front.windowID != nil
        }
    }

    /// "My browser" is the one links open in.
    static func browser(called name: String) -> URL? {
        isBrowserName(name) ? defaultBrowser : nil
    }

    static func isBrowserName(_ name: some StringProtocol) -> Bool {
        String(name).wholeMatch(of: #/(?i)\s*(?:(?:my|the|a|your|default|usual) )*(?:(?:web|internet) ?)?browser\s*/#) != nil
    }

    static func isBrowser(_ bundleID: String) -> Bool {
        NSWorkspace.shared.urlsForApplications(toOpen: URL(string: "https://example.com")!).contains { Bundle(url: $0)?.bundleIdentifier == bundleID }
    }

    static func site(of address: URL) -> String? {
        guard ["http", "https"].contains(address.scheme?.lowercased() ?? ""), let host = address.host()?.lowercased() else { return nil }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }

    static func isSearch(_ address: URL) -> Bool {
        site(of: address)?.firstMatch(of: #/^(?:google|bing|duckduckgo|ecosia|kagi|yahoo|startpage)\./#) != nil || site(of: address) == "search.brave.com"
    }

    /// The one in front, or else the user's own. One that has stopped answering is passed over for another that is open.
    static func browserAtHand() async -> URL? {
        let all = NSWorkspace.shared.urlsForApplications(toOpen: URL(string: "https://example.com")!)
        func running(_ url: URL) -> pid_t? { Bundle(url: url)?.bundleIdentifier.flatMap { NSRunningApplication.runningApplications(withBundleIdentifier: $0).first?.processIdentifier } }
        let front = EnvironmentProbe.frontmostTarget().bundleID.flatMap { id in all.first { Bundle(url: $0)?.bundleIdentifier == id } }
        guard let own = front ?? defaultBrowser else { return all.first }
        guard let pid = running(own), !Keys.isAnswering(pid) else { return own }
        let limit = ContinuousClock.now + .milliseconds(1500)
        while ContinuousClock.now < limit, Keys.deadFor(pid) == nil {
            if (try? await Task.sleep(for: .milliseconds(100))) == nil || Keys.isAnswering(pid) { return own }
        }
        PerfMark.mark("do.passed_over_browser")
        return all.first { url in running(url).map(Keys.isAnswering) == true } ?? own
    }

    static var defaultBrowser: URL? {
#if DEBUG
        if let lab = ProcessInfo.processInfo.environment["PERRY_LAB_BROWSER"] { return NSWorkspace.shared.urlForApplication(withBundleIdentifier: lab) }
#endif
        return NSWorkspace.shared.urlForApplication(toOpen: URL(string: "https://example.com")!)
    }

    /// "x.com" and "example.org/a?b=c", and not "Notes 2.0" or "com.apple.Notes".
    static func webAddress(_ text: String) -> URL? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        // A router's page or a server at home: "192.168.1.1", "http://printer/".
        if text.wholeMatch(of: #/(?i)(?:https?://[\w.-]+|(?:\d{1,3}\.){3}\d{1,3})(?::\d{1,5})?(?:[/?#]\S*)?/#) != nil { return URL(string: text.contains("://") ? text : "http://\(text)") }
        guard text.wholeMatch(of: #/(?i)(?:https?://)?(?:localhost|(?:[a-z0-9\p{L}](?:[a-z0-9\p{L}-]*[a-z0-9\p{L}])?\.)+(?:localhost|\p{L}{2,}))(?::\d{1,5})?(?:[/?#]\S*)?/#) != nil,
              let url = URL(string: text.contains("://") ? text : text.contains("localhost") ? "http://\(text)" : "https://\(text)") else { return nil }
        guard text.wholeMatch(of: #/(?i)(?:com|org|net|io)\.[\w-]+(?:\.[\w-]+)+/#) == nil else { return nil }
        // "Report.pdf" is a file, whatever countries come to own the ending.
        guard !text.contains("/"), let ending = text.split(separator: ".").last.map(String.init), !["ai", "app"].contains(ending.lowercased()) || app(called: text) != nil else { return url }
        return UTType(filenameExtension: ending)?.isDeclared == true ? nil : url
    }

    /// "/tmp/a.pdf", "~/Downloads" and "file:///tmp/a.pdf". A lone "/" is the disk.
    static func path(_ text: String) -> URL? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines.union(["\"", "“", "”"]))
        if text.lowercased().hasPrefix("file://") { return URL(string: text) }
        guard text.hasPrefix("/") || text == "~" || text.hasPrefix("~/"), !text.contains("\n") else { return nil }
        return URL(filePath: (text as NSString).expandingTildeInPath)
    }

    /// Nil when nothing says so within three seconds.
    static func isThere(_ file: URL) async -> Bool? {
        await withCheckedContinuation { answer in
            let waiting = OSAllocatedUnfairLock(initialState: true)
            func give(_ found: Bool?) { if waiting.withLock({ let was = $0; $0 = false; return was }) { answer.resume(returning: found) } }
            Thread.detachNewThread { give(FileManager.default.fileExists(atPath: file.path)) }
            DispatchQueue.global().asyncAfter(deadline: .now() + 3) { give(nil) }
        }
    }

    /// "The rc30 money folder" can be rc30-money as well as money in rc30, and nobody says which. The place there is, for one there isn't.
    static func meant(by path: URL) -> URL? {
        func bare(_ name: String) -> String { PreparedText.key(name).filter { $0.isLetter || $0.isNumber } }
        var folder = path.standardizedFileURL, said = ""
        while folder.pathComponents.count > 1 {
            said = bare(folder.lastPathComponent) + said
            folder.deleteLastPathComponent()
            let near = ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).filter { bare($0) == said }
            if near.count == 1 { return folder.appending(path: near[0]) }
            if near.count > 1 || !said.isEmpty && folder.path == "/" { return nil }
        }
        return nil
    }

    /// A spoken path is often a letter off.
    static func likeIt(_ file: URL) async -> String {
        let folder = file.deletingLastPathComponent(), wanted = Set(words(file.lastPathComponent))
        guard await isThere(folder) == true else { return "" }
        let near = ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).filter { !wanted.isDisjoint(with: words($0)) }.sorted().prefix(8)
        return near.isEmpty ? "" : "There is: \(near.joined(separator: ", ")). "
    }

    private static func words(_ name: String) -> [String] { name.lowercased().split { !$0.isLetter && !$0.isNumber }.map(String.init).filter { $0.count > 3 } }

    static func runsWhenOpened(_ file: URL, in app: URL? = nil) -> Bool {
        if let bundleID = app.flatMap(Bundle.init(url:))?.bundleIdentifier, !NativeDocumentInput.terminals.contains(bundleID) { return false }
        guard let type = UTType(filenameExtension: file.pathExtension) else { return false }
        return type.conforms(to: .executable) || type.conforms(to: .script) && FileManager.default.isExecutableFile(atPath: file.path) || ["command", "tool", "workflow", "terminal"].contains(file.pathExtension.lowercased())
    }

    static func app(called name: String) -> URL? {
        func bare(_ name: String) -> String { PreparedText.key(name).filter { $0 != " " } }
        func file(_ app: URL) -> String { bare(app.deletingPathExtension().lastPathComponent) }
        if let browser = browser(called: name) { return browser }
        let wanted = bare(name), apps = QuickPick.installedApps()
        guard !wanted.isEmpty else { return nil }
        // An app can be open from anywhere, such as a disk image or a build folder.
        return apps.first { file($0) == wanted } ?? apps.first { bare(QuickPick.shownName($0)) == wanted }
            ?? NSWorkspace.shared.runningApplications.first { $0.activationPolicy == .regular && $0.localizedName.map(bare) == wanted }?.bundleURL
            ?? apps.first { PreparedText.gist($0.deletingPathExtension().lastPathComponent) == PreparedText.gist(name) }
            ?? apps.first { file($0).contains(wanted) }
    }
}
