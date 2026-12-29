import AppKit
import Foundation
import PerryBrain

enum BrowserError: Error, Equatable, LocalizedError {
    case remoteDebuggingOff
    case notRunning
    case notThisBrowser(String)
    case permissionBlocked
    case noTab
    case protectedPage
    case timedOut(String)
    case connectionLost
    case deliveryUnknown(String)
    case tabClosed
    case interrupted(sent: Int, of: Int)
    case chrome(String)

    var mayHaveApplied: Bool {
        switch self {
        case .timedOut, .deliveryUnknown: return true
        default: return false
        }
    }

    var errorDescription: String? {
        switch self {
        case .remoteDebuggingOff:
            return "Remote debugging is off in the browser. Call browser.connect: it asks the user, then turns it on."
        case .notRunning:
            return "No browser is letting Perry in. If Chrome, Edge, Brave or Arc is open, call browser.connect: it asks the user, then turns on remote debugging."
        case .notThisBrowser(let name):
            return "The browser tools don't work with \(name), and \(name) needs none: ui.do and screen.observe read its page and act on it."
        case .permissionBlocked:
            return "Chrome is waiting for you to click Allow on its “Allow remote debugging?” prompt."
        case .noTab:
            return "There’s no web page open in the browser."
        case .protectedPage:
            return "I won’t look at or use a page that holds sensitive information."
        case .timedOut(let method):
            return "The browser took too long to answer (\(method)). It may still have run, so look at the page before repeating it."
        case .connectionLost:
            return "The connection to the browser closed before the command was sent. Try again."
        case .deliveryUnknown(let method):
            return "The connection to the browser closed while “\(method)” was running, so it may or may not have happened. Look at the page before repeating it."
        case .tabClosed:
            return "The tab Perry was using is gone. Call browser.tabs, then browser.switch or browser.open."
        case .interrupted(let sent, let total):
            return sent == 0
                ? "The page changed before the command was sent, so nothing was done. Look at the page again."
                : "The page changed or the browser session ended after \(sent) of \(total) steps, so Perry stopped. The first \(sent) were sent. Look at the page before repeating them."
        case .chrome(let message):
            return message
        }
    }
}

enum ChromeEndpoint {
    struct Browser: Equatable {
        let profile: String
        let bundleID: String
    }

    static let browsers = [
        Browser(profile: "Library/Application Support/Google/Chrome", bundleID: "com.google.Chrome"),
        Browser(profile: "Library/Application Support/Google/Chrome Beta", bundleID: "com.google.Chrome.beta"),
        Browser(profile: "Library/Application Support/Google/Chrome Dev", bundleID: "com.google.Chrome.dev"),
        Browser(profile: "Library/Application Support/Google/Chrome Canary", bundleID: "com.google.Chrome.canary"),
        Browser(profile: "Library/Application Support/Google/Chrome for Testing", bundleID: "com.google.chrome.for.testing"),
        Browser(profile: "Library/Application Support/Chromium", bundleID: "org.chromium.Chromium"),
        Browser(profile: "Library/Application Support/Arc/User Data", bundleID: "company.thebrowser.Browser"),
        Browser(profile: "Library/Application Support/Dia/User Data", bundleID: "company.thebrowser.dia"),
        Browser(profile: "Library/Application Support/Comet", bundleID: "ai.perplexity.comet"),
        Browser(profile: "Library/Application Support/Microsoft Edge", bundleID: "com.microsoft.edgemac"),
        Browser(profile: "Library/Application Support/Microsoft Edge Beta", bundleID: "com.microsoft.edgemac.Beta"),
        Browser(profile: "Library/Application Support/Microsoft Edge Dev", bundleID: "com.microsoft.edgemac.Dev"),
        Browser(profile: "Library/Application Support/Microsoft Edge Canary", bundleID: "com.microsoft.edgemac.Canary"),
        Browser(profile: "Library/Application Support/BraveSoftware/Brave-Browser", bundleID: "com.brave.Browser"),
        Browser(profile: "Library/Application Support/Vivaldi", bundleID: "com.vivaldi.Vivaldi"),
    ]

    struct RunningApp: Equatable {
        let bundleID: String
        let name: String
    }

    static func browser(named name: String?, running: [RunningApp], windowOrder: [String]) -> Browser? {
        let open = running.filter { app in browsers.contains { $0.bundleID == app.bundleID } }
        let bundleID: String?
        if let name {
            bundleID = open.first { $0.name.caseInsensitiveCompare(name) == .orderedSame || $0.bundleID.caseInsensitiveCompare(name) == .orderedSame }?.bundleID
        } else {
            bundleID = windowOrder.first { owner in open.contains { $0.bundleID == owner } }
        }
        return bundleID.flatMap { id in browsers.first { $0.bundleID == id } }
    }

    static func isBrowser(bundleID: String) -> Bool {
        browsers.contains { $0.bundleID.caseInsensitiveCompare(bundleID) == .orderedSame }
    }

    /// The name of a browser that has no remote debugging Perry can use, such as Safari.
    static func otherBrowser(_ bundleID: String?) -> String? {
        guard let bundleID, !isBrowser(bundleID: bundleID), AppTools.isBrowser(bundleID) else { return nil }
        return QuickPick.appName(bundleID)
    }

    @MainActor
    static func onScreenWindows() -> [(bundleID: String, title: String?)] {
        let windows = WindowList.copy([.optionOnScreenOnly, .excludeDesktopElements]) ?? []
        return windows.compactMap { window in
            guard window[kCGWindowLayer as String] as? Int == 0,
                  let pid = window[kCGWindowOwnerPID as String] as? pid_t,
                  let bundleID = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier else { return nil }
            return (bundleID, window[kCGWindowName as String] as? String)
        }
    }

    static func activePortFile(for browser: Browser, home: URL = FileManager.default.homeDirectoryForCurrentUser) -> URL {
        home.appendingPathComponent(browser.profile, isDirectory: true).appendingPathComponent("DevToolsActivePort")
    }

    static let overrideKey = "PERRY_BROWSER_CDP_URL"

    static func activePort(_ contents: String) -> (port: Int, path: String)? {
        let lines = contents.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
        guard let port = lines.first.flatMap({ Int($0) }), port > 0 else { return nil }
        return (port, lines.count > 1 ? lines[1] : "")
    }

    static func remoteDebuggingSetting(localState: Data) -> Bool? {
        guard let state = try? JSONValue(parsing: localState) else { return nil }
        return state["devtools"]?["remote_debugging"]?["user-enabled"]?.boolValue
    }

    static func discover(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        home: URL = FileManager.default.homeDirectoryForCurrentUser,
        isRunning: (String) -> Bool = { !NSRunningApplication.runningApplications(withBundleIdentifier: $0).isEmpty }
    ) async throws -> URL {
        if let override = environment[overrideKey], let url = URL(string: override) {
            if url.scheme == "ws" || url.scheme == "wss" { return url }
            guard let resolved = try await webSocketURL(base: url) else { throw BrowserError.notRunning }
            return resolved
        }
        var debuggingOff = false
        // macOS asks the user before Perry may read another app's folder, and waits for the answer.
        for directory in browsers.filter({ isRunning($0.bundleID) }).map({ home.appendingPathComponent($0.profile, isDirectory: true) }) {
            if let localState = try? Data(contentsOf: directory.appendingPathComponent("Local State")),
               remoteDebuggingSetting(localState: localState) == false {
                debuggingOff = true
            }
            guard let contents = try? String(contentsOf: directory.appendingPathComponent("DevToolsActivePort"), encoding: .utf8),
                  let active = activePort(contents) else { continue }
            do {
                if let url = try await webSocketURL(base: URL(string: "http://127.0.0.1:\(active.port)")!) { return url }
                if !active.path.isEmpty { return URL(string: "ws://127.0.0.1:\(active.port)\(active.path)")! }
            } catch BrowserError.permissionBlocked {
                throw BrowserError.permissionBlocked
            } catch {
                continue
            }
        }
        throw debuggingOff ? BrowserError.remoteDebuggingOff : BrowserError.notRunning
    }

    private static func webSocketURL(base: URL) async throws -> URL? {
        var request = URLRequest(url: base.appendingPathComponent("json/version"))
        request.timeoutInterval = 2
        let (data, response) = try await URLSession.shared.data(for: request)
        switch (response as? HTTPURLResponse)?.statusCode {
        case 200:
            return (try? JSONValue(parsing: data))?["webSocketDebuggerUrl"]?.stringValue.flatMap(URL.init(string:))
        case 403:
            throw BrowserError.permissionBlocked
        default:
            return nil
        }
    }
}


struct PageSnapshot: Equatable, Sendable {
    let epoch: Int
    let metadata: Int
    let document: Int
}

struct PageExpectation: Sendable {
    let session: String
    let epoch: Int
    var metadata: Int?
    var document: Int?
}

enum PageDrift: Error, Equatable {
    case metadata
    case document
    case gone
}

struct PipelineOutcome: Sendable {
    var submitted = 0
    var acknowledged = 0
    var failure: Error?
}

actor ChromeDevTools {
    static let shared = ChromeDevTools()

    struct Reply: Sendable {
        fileprivate let stream: AsyncThrowingStream<JSONValue, Error>

        func value() async throws -> JSONValue {
            for try await value in stream { return value }
            throw BrowserError.connectionLost
        }
    }

    private struct Pending {
        let method: String
        let complete: @Sendable (Result<JSONValue, Error>) -> Void
    }

    private struct PageState {
        let target: String
        let changes = SurfaceChanges()
        var metadata = 0 { didSet { changes.signal() } }
        var document = 0
        var detached = false { didSet { changes.signal() } }
    }

    private let discover: @Sendable () async throws -> URL
    private var socket: URLSessionWebSocketTask?
    private var nextID = 0
    private var pending: [Int: Pending] = [:]
    private var dialogs: [String: JSONValue] = [:]
    private var dragData: [String: JSONValue] = [:]
    private var pages: [String: PageState] = [:]
    private var knownInfo: [String: (title: String, url: String)] = [:]
    private var epoch = 0
    private var discovering = false

    init(discover: @escaping @Sendable () async throws -> URL = { try await ChromeEndpoint.discover() }) {
        self.discover = discover
    }

    var isConnected: Bool { socket?.state == .running }

    func send(
        _ method: String,
        _ params: [String: JSONValue] = [:],
        session: String? = nil,
        timeout: Duration = .seconds(15),
        expecting: PageExpectation? = nil
    ) async throws -> JSONValue {
        let socket = try await connected()
        return try await submit(method, params, session: session, timeout: timeout, expecting: expecting, on: socket).value()
    }

    func pipeline(
        _ commands: [BrowserCommand],
        session: String,
        expecting: PageExpectation,
        window: Int = 16,
        timeout: Duration = .seconds(15)
    ) async -> PipelineOutcome {
        var outcome = PipelineOutcome()
        let socket: URLSessionWebSocketTask
        do {
            socket = try await connected()
        } catch {
            outcome.failure = error
            return outcome
        }
        var inFlight: [Reply] = []
        for command in commands {
            if inFlight.count >= max(1, window) {
                do {
                    _ = try await inFlight.removeFirst().value()
                    outcome.acknowledged += 1
                } catch {
                    outcome.failure = error
                    return outcome
                }
            }
            do {
                inFlight.append(try submit(command.method, command.params, session: session, timeout: timeout, expecting: expecting, on: socket))
                outcome.submitted += 1
            } catch {
                outcome.failure = error
                for reply in inFlight {
                    do {
                        _ = try await reply.value()
                        outcome.acknowledged += 1
                    } catch {
                        outcome.failure = error
                        break
                    }
                }
                return outcome
            }
        }
        for reply in inFlight {
            do {
                _ = try await reply.value()
                outcome.acknowledged += 1
            } catch {
                outcome.failure = error
                return outcome
            }
        }
        return outcome
    }

    func dialog(session: String) -> JSONValue? {
        dialogs[session]
    }

    func takeDragData(session: String) -> JSONValue? {
        dragData.removeValue(forKey: session)
    }

    func hasDragData(session: String) -> Bool {
        dragData[session] != nil
    }

    func track(session: String, target: String) -> Int {
        pages[session] = PageState(target: target)
        return epoch
    }

    func isLive(session: String, epoch: Int) -> Bool {
        self.epoch == epoch && pages[session].map { !$0.detached } == true
    }

    func pageChanges(session: String, epoch: Int) throws -> SurfaceChanges {
        guard isLive(session: session, epoch: epoch), let page = pages[session] else { throw BrowserError.tabClosed }
        return page.changes
    }

    func snapshot(session: String) -> PageSnapshot? {
        guard discovering, socket?.state == .running, let page = pages[session], !page.detached else { return nil }
        return PageSnapshot(epoch: epoch, metadata: page.metadata, document: page.document)
    }

    private func disconnect() {
        socket?.cancel(with: .goingAway, reason: nil)
        drop()
    }

    private func connected() async throws -> URLSessionWebSocketTask {
        if let socket, socket.state == .running { return socket }
        let url = try await discover()
        let task = URLSession.shared.webSocketTask(with: url)
        task.maximumMessageSize = 64 * 1024 * 1024
        socket = task
        epoch += 1
        discovering = false
        task.resume()
        receive(on: task)
        do {
            _ = try await send("Browser.getVersion", timeout: .seconds(120))
        } catch {
            if socket === task { disconnect() }
            throw error
        }
        if socket === task, (try? await send("Target.setDiscoverTargets", ["discover": .bool(true)], timeout: .seconds(5))) != nil, socket === task {
            discovering = true
        }
        return task
    }

    private func submit(
        _ method: String,
        _ params: [String: JSONValue],
        session: String?,
        timeout: Duration,
        expecting: PageExpectation?,
        on socket: URLSessionWebSocketTask
    ) throws -> Reply {
        if let expecting { try verify(expecting) }
        var message: [String: JSONValue] = ["method": .string(method), "params": .object(params)]
        if let session { message["sessionId"] = .string(session) }
        nextID += 1
        let id = nextID
        message["id"] = .number(Double(id))
        let text = String(decoding: try JSONEncoder().encode(JSONValue.object(message)), as: UTF8.self)
        let release = method == "Input.dispatchMouseEvent" && params["type"]?.stringValue == "mouseReleased"
            || method == "Input.dispatchKeyEvent" && params["type"]?.stringValue == "keyUp"
        if !release { try ToolContext.requireDispatch() }
        let (stream, continuation) = AsyncThrowingStream<JSONValue, Error>.makeStream()
        let timer = Task { [weak self] in
            try await Task.sleep(for: timeout)
            await self?.fail(id, with: BrowserError.timedOut(method))
        }
        pending[id] = Pending(method: method) { result in
            timer.cancel()
            switch result {
            case .success(let value):
                continuation.yield(value)
                continuation.finish()
            case .failure(let error):
                continuation.finish(throwing: error)
            }
        }
        socket.send(.string(text)) { error in
            guard error != nil else { return }
            Task { await self.fail(id, with: BrowserError.connectionLost) }
        }
        return Reply(stream: stream)
    }

    private func verify(_ expectation: PageExpectation) throws {
        guard epoch == expectation.epoch, let page = pages[expectation.session], !page.detached else { throw PageDrift.gone }
        if let document = expectation.document, document != page.document { throw PageDrift.document }
        if let metadata = expectation.metadata, metadata != page.metadata { throw PageDrift.metadata }
    }

    private func receive(on task: URLSessionWebSocketTask) {
        Task { [weak self] in
            do {
                while true {
                    let message = try await task.receive()
                    guard await self?.accept(message, on: task) == true else { return }
                }
            } catch {
                await self?.closed(task)
            }
        }
    }

    private func accept(_ message: URLSessionWebSocketTask.Message, on task: URLSessionWebSocketTask) -> Bool {
        guard socket === task else { return false }
        handle(message)
        return true
    }

    private func handle(_ message: URLSessionWebSocketTask.Message) {
        let data: Data
        switch message {
        case .string(let text): data = Data(text.utf8)
        case .data(let bytes): data = bytes
        @unknown default: return
        }
        guard let value = try? JSONValue(parsing: data) else { return }
        if let id = value["id"]?.doubleValue.map({ Int($0) }), let waiting = pending.removeValue(forKey: id) {
            if let error = value["error"] {
                waiting.complete(.failure(BrowserError.chrome(error["message"]?.stringValue ?? "Chrome refused the request.")))
            } else {
                waiting.complete(.success(value["result"] ?? .object([:])))
            }
            return
        }
        guard let method = value["method"]?.stringValue else { return }
        let session = value["sessionId"]?.stringValue
        let params = value["params"]
        switch method {
        case "Page.javascriptDialogOpening":
            if let session { dialogs[session] = params }
        case "Page.javascriptDialogClosed":
            if let session { dialogs.removeValue(forKey: session) }
        case "Input.dragIntercepted":
            if let session { dragData[session] = params?["data"] }
        case "Page.domContentEventFired", "Page.loadEventFired":
            if let session { pages[session]?.changes.signal() }
        case "Page.frameNavigated":
            if let session, params?["frame"]?["parentId"] == nil {
                pages[session]?.document += 1
                pages[session]?.metadata += 1
            }
        case "Page.navigatedWithinDocument":
            if let session { pages[session]?.metadata += 1 }
        case "Inspector.targetCrashed":
            if let session { pages[session]?.detached = true }
        case "Target.targetCreated":
            if let info = params?["targetInfo"] { noteInfo(info, changed: false) }
        case "Target.targetInfoChanged":
            if let info = params?["targetInfo"] { noteInfo(info, changed: true) }
        case "Target.targetDestroyed", "Target.targetCrashed":
            if let target = params?["targetId"]?.stringValue {
                knownInfo.removeValue(forKey: target)
                for (session, page) in pages where page.target == target { pages[session]?.detached = true }
            }
        case "Target.detachedFromTarget":
            if let detached = params?["sessionId"]?.stringValue {
                dialogs.removeValue(forKey: detached)
                dragData.removeValue(forKey: detached)
                pages[detached]?.detached = true
            }
        default:
            break
        }
    }

    private func noteInfo(_ info: JSONValue, changed: Bool) {
        guard let target = info["targetId"]?.stringValue else { return }
        let title = info["title"]?.stringValue ?? ""
        let url = info["url"]?.stringValue ?? ""
        let previous = knownInfo.updateValue((title, url), forKey: target)
        guard changed, previous?.title != title || previous?.url != url else { return }
        for (session, page) in pages where page.target == target { pages[session]?.metadata += 1 }
    }

    private func fail(_ id: Int, with error: Error) {
        pending.removeValue(forKey: id)?.complete(.failure(error))
    }

    private func closed(_ task: URLSessionWebSocketTask) {
        guard task === socket else { return }
        drop()
    }

    private func drop() {
        socket = nil
        discovering = false
        dialogs.removeAll()
        dragData.removeAll()
        for page in pages.values { page.changes.signal() }
        pages.removeAll()
        knownInfo.removeAll()
        let waiting = pending
        pending.removeAll()
        for entry in waiting.values { entry.complete(.failure(BrowserError.deliveryUnknown(entry.method))) }
    }
}
