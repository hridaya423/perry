import Foundation
import Network
import PerryBrain
import XCTest
@testable import Perry

final class BrowserLaneTests: XCTestCase {
    func testConnectOnlyTouchesTheBrowserNamedOrInFront() {
        let running = [
            ChromeEndpoint.RunningApp(bundleID: "com.google.Chrome", name: "Google Chrome"),
            ChromeEndpoint.RunningApp(bundleID: "com.google.chrome.for.testing", name: "Google Chrome for Testing"),
            ChromeEndpoint.RunningApp(bundleID: "com.apple.finder", name: "Finder"),
        ]
        let behindChrome = ["dev.perry.Perry", "com.google.chrome.for.testing", "com.google.Chrome"]
        XCTAssertEqual(ChromeEndpoint.browser(named: "Google Chrome for Testing", running: running, windowOrder: ["com.google.Chrome"])?.bundleID, "com.google.chrome.for.testing")
        XCTAssertEqual(ChromeEndpoint.browser(named: nil, running: running, windowOrder: behindChrome)?.bundleID, "com.google.chrome.for.testing")
        XCTAssertNil(ChromeEndpoint.browser(named: "Brave Browser", running: running, windowOrder: behindChrome), "a named browser that isn't open is never swapped for another")
        XCTAssertNil(ChromeEndpoint.browser(named: "Finder", running: running, windowOrder: behindChrome))
        XCTAssertNil(ChromeEndpoint.browser(named: nil, running: running, windowOrder: ["dev.perry.Perry"]), "with no browser window on screen, nothing is picked")
    }

    func testCommandsGoToTheTabInFrontAndRepliesMatchTheirRequests() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com/docs"), ("T2", "Mail", "https://example.com/mail")])
        defer { chrome.stop() }
        let lane = BrowserLane(devTools: ChromeDevTools(discover: { chrome.url }), front: { nil })
        let run = UUID()
        let value = try await BrowserTools.evaluate("document.title", lane: lane, run: run)
        XCTAssertEqual(value.stringValue, "evaluated document.title in S-T1")
        let tab = try await lane.attach(run: run, to: "T2")
        XCTAssertEqual(tab.title, "Mail")
        let second = try await BrowserTools.evaluate("1+1", lane: lane, run: run)
        XCTAssertEqual(second.stringValue, "evaluated 1+1 in S-T2")
        let tricky = "quote \" slash \\ newline \n tab \t unicode é 😀 separator \u{2028}"
        let third = try await BrowserTools.evaluate("'\(tricky)'", lane: lane, run: run)
        XCTAssertEqual(third.stringValue, "evaluated '\(tricky)' in S-T2")
        XCTAssertTrue(chrome.methods.contains("Target.detachFromTarget"), "the previous tab is released")
    }

    func testSensitivePagesAreRefusedLikeSensitiveWindows() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Acme Checkout", "https://shop.example/checkout")])
        defer { chrome.stop() }
        let lane = BrowserLane(devTools: ChromeDevTools(discover: { chrome.url }), front: { nil })
        do {
            _ = try await BrowserTools.evaluate("document.title", lane: lane, run: UUID())
            XCTFail("a checkout page is protected")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .protectedPage)
        }
        XCTAssertFalse(chrome.methods.contains("Runtime.evaluate"))
    }

    func testAPageThatBecomesSensitiveIsRefusedOnTheNextCall() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Cart", "https://shop.example/cart")])
        defer { chrome.stop() }
        let lane = BrowserLane(devTools: ChromeDevTools(discover: { chrome.url }), front: { nil })
        let run = UUID()
        _ = try await BrowserTools.evaluate("1", lane: lane, run: run)
        chrome.retitle("T1", "Payment details")
        do {
            _ = try await BrowserTools.evaluate("2", lane: lane, run: run)
            XCTFail("the page turned into a payment page")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .protectedPage)
        }
    }

    // MARK: Message cost and mutation boundaries

    private func attached(_ chrome: FakeChrome) async throws -> (lane: BrowserLane, devTools: ChromeDevTools, run: UUID) {
        let devTools = ChromeDevTools(discover: { chrome.url })
        let lane = BrowserLane(devTools: devTools, front: { nil })
        let run = UUID()
        _ = try await BrowserTools.evaluate("1", lane: lane, run: run)
        return (lane, devTools, run)
    }

    func testTypingStopsWhenThePageNavigatesIntoAProtectedPageMidCommand() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.onNth("Input.dispatchKeyEvent", 20) { $0.navigateLocked("T1", title: "Payment details", url: "https://shop.example/pay") }
        do {
            _ = try await BrowserTools.typeText(String(repeating: "a", count: 100), keys: true, lane: lane, run: run)
            XCTFail("the page navigated away")
        } catch let error as BrowserError {
            guard case .interrupted(let sent, let total) = error else { return XCTFail("\(error)") }
            XCTAssertEqual(total, 300)
            XCTAssertGreaterThanOrEqual(sent, 20)
            XCTAssertLessThan(sent, 120)
        }
        XCTAssertLessThan(chrome.count("Input.dispatchKeyEvent"), 150, "events stopped going out soon after the navigation")
        do {
            _ = try await BrowserTools.evaluate("document.body.innerText", lane: lane, run: run)
            XCTFail("the new page is protected")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .protectedPage)
        }
    }

    func testAPinnedPathStopsWhenHistoryChangesWithinTheSamePage() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        let gate = try await lane.begin(run: run, pinMetadata: true)
        chrome.onNth("Runtime.evaluate", 2) {
            $0.pushLocked("Page.navigatedWithinDocument", ["url": .string("https://example.com")], session: "S-T1")
        }
        _ = try await lane.command("Runtime.evaluate", ["expression": .string("document.title")], run: run, within: gate)
        do {
            _ = try await lane.command("Input.dispatchMouseEvent", run: run, within: gate)
            XCTFail("the next press went to a different history entry")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .interrupted(sent: 0, of: 1))
        }
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 0)
    }

    func testAPageThatBecameProtectedIsNotClicked() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, devTools, run) = try await attached(chrome)
        let session = try await lane.session(run: run)
        let before = await devTools.snapshot(session: session)
        chrome.retitle("T1", "Checkout")
        try await pollUntilAsync { await devTools.snapshot(session: session) != before }
        do {
            _ = try await BrowserTools.click(.object(["x": .number(1), "y": .number(1)]), lane: lane, run: run)
            XCTFail("protected page")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .protectedPage)
        }
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 0)
    }

    // MARK: Session loss

    func testACommandThatMayHaveRunIsNeverRetried() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.dropOn("Input.dispatchMouseEvent")
        do {
            _ = try await lane.command("Input.dispatchMouseEvent", ["type": .string("mousePressed"), "x": .number(1), "y": .number(1)], run: run)
            XCTFail("the connection closed after the send")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .deliveryUnknown("Input.dispatchMouseEvent"))
            XCTAssertTrue(error.mayHaveApplied)
        }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 1)
        XCTAssertEqual(chrome.count("Target.attachToTarget"), 1)
    }

    func testAClosedTabIsReportedInsteadOfSwappedForAnotherTab() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com/docs"), ("T2", "Mail", "https://example.com/mail")])
        defer { chrome.stop() }
        let devTools = ChromeDevTools(discover: { chrome.url })
        let lane = BrowserLane(devTools: devTools, front: { nil })
        let run = UUID()
        try await lane.attach(run: run, to: "T2")
        chrome.closePage("T2")
        do {
            _ = try await BrowserTools.click(.object(["x": .number(1), "y": .number(1)]), lane: lane, run: run)
            XCTFail("the attached tab is gone")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .tabClosed)
        }
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 0)
    }

    // MARK: Waiting

    // MARK: Scrolling

    // MARK: Drag

    private func pollUntilAsync(_ condition: () async throws -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(2))
        while ContinuousClock.now < deadline {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("condition never held")
    }
}

private final class FakeChrome: @unchecked Sendable {
    struct Request {
        let method: String
        let params: JSONValue?
        let session: String?
    }

    private let listener: NWListener
    private let queue = DispatchQueue(label: "fake-chrome")
    private var connections: [NWConnection] = []
    private var pages: [(id: String, title: String, url: String)]
    private var log: [Request] = []
    private var held: Set<String> = []
    private var heldReplies: [(JSONValue, NWConnection)] = []
    private var dropMethods: Set<String> = []
    private var failures: [String: [String]] = [:]
    private var hooks: [(method: String, nth: Int, run: (FakeChrome) -> Void)] = []
    private var counts: [String: Int] = [:]
    private var evaluator: ((String) -> JSONValue?)?
    var requests: [Request] { queue.sync { log } }
    var methods: [String] { queue.sync { log.map(\.method) } }
    let url: URL

    init(pages: [(String, String, String)]) throws {
        self.pages = pages.map { (id: $0.0, title: $0.1, url: $0.2) }
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        let options = NWProtocolWebSocket.Options()
        options.autoReplyPing = true
        parameters.defaultProtocolStack.applicationProtocols.insert(options, at: 0)
        listener = try NWListener(using: parameters, on: .any)
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        var accept: ((NWConnection) -> Void)?
        listener.newConnectionHandler = { accept?($0) }
        listener.start(queue: queue)
        _ = ready.wait(timeout: .now() + 5)
        url = URL(string: "ws://127.0.0.1:\(listener.port!.rawValue)/devtools/browser/fake")!
        accept = { [weak self] connection in self?.accept(connection) }
    }

    func stop() {
        listener.cancel()
        dropConnections()
    }

    func count(_ method: String) -> Int {
        queue.sync { counts[method] ?? 0 }
    }

    func dropConnections() {
        queue.sync { dropLocked() }
    }

    func retitle(_ id: String, _ title: String) {
        queue.sync { retitleLocked(id, title) }
    }

    func closePage(_ id: String) {
        queue.sync {
            pages.removeAll { $0.id == id }
            pushLocked("Target.targetDestroyed", ["targetId": .string(id)], session: nil)
        }
    }

    func push(method: String, params: [String: JSONValue], session: String) {
        queue.sync { pushLocked(method, params, session: session) }
    }

    func hold(_ method: String) {
        queue.sync { _ = held.insert(method) }
    }

    func release() {
        queue.sync {
            held.removeAll()
            let waiting = heldReplies
            heldReplies.removeAll()
            for (request, connection) in waiting { respond(to: request, on: connection) }
        }
    }

    func dropOn(_ method: String) {
        queue.sync { _ = dropMethods.insert(method) }
    }

    func onNth(_ method: String, _ nth: Int, _ run: @escaping (FakeChrome) -> Void) {
        queue.sync { hooks.append((method, nth, run)) }
    }

    func retitleLocked(_ id: String, _ title: String) {
        guard let index = pages.firstIndex(where: { $0.id == id }) else { return }
        pages[index].title = title
        pushInfoChangedLocked(id)
    }

    func navigateLocked(_ id: String, title: String, url: String) {
        guard let index = pages.firstIndex(where: { $0.id == id }) else { return }
        pages[index].title = title
        pages[index].url = url
        pushLocked("Page.frameNavigated", ["frame": .object(["id": .string("main-\(id)"), "url": .string(url)])], session: "S-\(id)")
        pushInfoChangedLocked(id)
    }

    func pushLocked(_ method: String, _ params: [String: JSONValue], session: String?) {
        var message: [String: JSONValue] = ["method": .string(method), "params": .object(params)]
        if let session { message["sessionId"] = .string(session) }
        connections.forEach { send(.object(message), on: $0) }
    }

    private func pushInfoChangedLocked(_ id: String) {
        guard let page = pages.first(where: { $0.id == id }) else { return }
        pushLocked("Target.targetInfoChanged", ["targetInfo": .object(["targetId": .string(id), "type": .string("page"), "title": .string(page.title), "url": .string(page.url)])], session: nil)
    }

    private func dropLocked() {
        connections.forEach { $0.cancel() }
        connections.removeAll()
    }

    private func accept(_ connection: NWConnection) {
        connections.append(connection)
        connection.start(queue: queue)
        receive(on: connection)
    }

    private func receive(on connection: NWConnection) {
        connection.receiveMessage { [weak self] data, _, _, error in
            guard let self, error == nil, let data, let request = try? JSONValue(parsing: data) else { return }
            self.reply(to: request, on: connection)
            self.receive(on: connection)
        }
    }

    private func reply(to request: JSONValue, on connection: NWConnection) {
        let method = request["method"]?.stringValue ?? ""
        log.append(Request(method: method, params: request["params"], session: request["sessionId"]?.stringValue))
        counts[method, default: 0] += 1
        for hook in hooks where hook.method == method && hook.nth == counts[method] { hook.run(self) }
        if dropMethods.contains(method) {
            dropLocked()
            return
        }
        if let message = failures[method]?.first {
            failures[method]?.removeFirst()
            send(.object(["id": request["id"] ?? .null, "error": .object(["code": .number(-32000), "message": .string(message)])]), on: connection)
            return
        }
        if held.contains(method) {
            heldReplies.append((request, connection))
            return
        }
        respond(to: request, on: connection)
    }

    private func respond(to request: JSONValue, on connection: NWConnection) {
        let method = request["method"]?.stringValue ?? ""
        let params = request["params"]
        let session = request["sessionId"]?.stringValue
        let id = request["id"] ?? .null
        let result: JSONValue
        switch method {
        case "Never.answer":
            return
        case "Broken.method":
            send(.object(["id": id, "error": .object(["code": .number(-32601), "message": .string("'Broken.method' wasn't found")])]), on: connection)
            return
        case "Browser.getVersion":
            result = .object(["product": .string("Fake/1")])
        case "Target.getTargets":
            result = .object(["targetInfos": .array(pages.map { .object(["targetId": .string($0.id), "type": .string("page"), "title": .string($0.title), "url": .string($0.url)]) })])
        case "Target.getTargetInfo":
            guard let page = pages.first(where: { $0.id == params?["targetId"]?.stringValue }) else {
                send(.object(["id": id, "error": .object(["code": .number(-32602), "message": .string("No target with given id found")])]), on: connection)
                return
            }
            result = .object(["targetInfo": .object(["targetId": .string(page.id), "title": .string(page.title), "url": .string(page.url)])])
        case "Target.attachToTarget":
            result = .object(["sessionId": .string("S-" + (params?["targetId"]?.stringValue ?? ""))])
        case "Runtime.evaluate":
            let expression = params?["expression"]?.stringValue ?? ""
            if let custom = evaluator?(expression) {
                result = .object(["result": custom])
            } else if expression.hasPrefix("return") {
                result = .object(["result": .object(["type": .string("object"), "subtype": .string("error")]),
                                  "exceptionDetails": .object(["text": .string("Uncaught"), "exception": .object(["description": .string("SyntaxError: Illegal return statement")])])])
            } else {
                result = .object(["result": .object(["type": .string("string"), "value": .string("evaluated \(expression) in \(session ?? "browser")")])])
            }
        default:
            result = .object([:])
        }
        send(.object(["id": id, "result": result]), on: connection)
    }

    private func send(_ message: JSONValue, on connection: NWConnection) {
        let metadata = NWProtocolWebSocket.Metadata(opcode: .text)
        let context = NWConnection.ContentContext(identifier: "message", metadata: [metadata])
        connection.send(content: try? JSONEncoder().encode(message), contentContext: context, isComplete: true, completion: .idempotent)
    }
}
