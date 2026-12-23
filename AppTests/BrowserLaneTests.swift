import Foundation
import Network
import PerryBrain
import XCTest
@testable import Perry

final class BrowserLaneTests: XCTestCase {
    func testActivePortFileGivesPortAndPath() {
        XCTAssertEqual(ChromeEndpoint.activePort("9222\n/devtools/browser/abc\n")?.port, 9222)
        XCTAssertEqual(ChromeEndpoint.activePort("9222\n/devtools/browser/abc\n")?.path, "/devtools/browser/abc")
        XCTAssertNil(ChromeEndpoint.activePort(""))
        XCTAssertNil(ChromeEndpoint.activePort("nope\n/x"))
    }

    func testRemoteDebuggingToggleIsReadFromLocalState() {
        XCTAssertEqual(ChromeEndpoint.remoteDebuggingSetting(localState: Data(#"{"devtools":{"remote_debugging":{"user-enabled":false}}}"#.utf8)), false)
        XCTAssertEqual(ChromeEndpoint.remoteDebuggingSetting(localState: Data(#"{"devtools":{"remote_debugging":{"user-enabled":true}}}"#.utf8)), true)
        XCTAssertNil(ChromeEndpoint.remoteDebuggingSetting(localState: Data("{}".utf8)))
    }

    func testDiscoveryExplainsHowToTurnOnRemoteDebugging() async throws {
        let home = FileManager.default.temporaryDirectory.appendingPathComponent("perry-browser-\(UUID().uuidString)")
        let profile = home.appendingPathComponent("Library/Application Support/Google/Chrome")
        try FileManager.default.createDirectory(at: profile, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: home) }
        try Data(#"{"devtools":{"remote_debugging":{"user-enabled":false}}}"#.utf8).write(to: profile.appendingPathComponent("Local State"))
        do {
            _ = try await ChromeEndpoint.discover(environment: [:], home: home, isRunning: { _ in true })
            XCTFail("no browser is listening")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .remoteDebuggingOff)
            XCTAssertTrue(error.localizedDescription.contains("browser.connect"))
        }
        let direct = try await ChromeEndpoint.discover(environment: [ChromeEndpoint.overrideKey: "ws://127.0.0.1:1/devtools/browser/x"], home: home)
        XCTAssertEqual(direct.absoluteString, "ws://127.0.0.1:1/devtools/browser/x")
    }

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

    func testKeysCarryTheCodesARealKeyboardSends() {
        let shifted = BrowserKeys.stroke("!")
        XCTAssertEqual(shifted.code, "Digit1")
        XCTAssertEqual(shifted.virtualKey, 49)
        XCTAssertEqual(shifted.modifiers, 8)
        let enter = BrowserKeys.events(for: BrowserKeys.stroke("Enter"))
        XCTAssertEqual(enter.map { $0["type"]?.stringValue }, ["keyDown", "keyUp"])
        XCTAssertEqual(enter.first?["text"]?.stringValue, "\r")
        let letter = BrowserKeys.events(for: BrowserKeys.stroke("a"))
        XCTAssertEqual(letter.map { $0["type"]?.stringValue }, ["keyDown", "char", "keyUp"])
        let selectAll = BrowserKeys.events(for: BrowserKeys.stroke("a", modifiers: BrowserKeys.modifiers(["cmd"])))
        XCTAssertEqual(selectAll.map { $0["type"]?.stringValue }, ["rawKeyDown", "keyUp"])
        XCTAssertEqual(selectAll.first?["commands"], .array([.string("SelectAll")]))
        XCTAssertNil(selectAll.first?["text"], "a shortcut must not type its letter")
        XCTAssertEqual(BrowserKeys.stroke("é").code, "")
        XCTAssertEqual(BrowserKeys.events(for: BrowserKeys.stroke("é"))[1]["text"]?.stringValue, "é")
    }

    func testCommandsGoToTheTabInFrontAndRepliesMatchTheirRequests() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com/docs"), ("T2", "Mail", "https://example.com/mail")])
        defer { chrome.stop() }
        let lane = BrowserLane(devTools: ChromeDevTools(discover: { chrome.url }))
        let run = UUID()
        let value = try await BrowserTools.evaluate("document.title", lane: lane, run: run)
        XCTAssertEqual(value.stringValue, "evaluated document.title in S-T1")
        let tab = try await lane.attach(run: run, to: "T2")
        XCTAssertEqual(tab.title, "Mail")
        let second = try await BrowserTools.evaluate("1+1", lane: lane, run: run)
        XCTAssertEqual(second.stringValue, "evaluated 1+1 in S-T2")
        XCTAssertTrue(chrome.methods.contains("Target.detachFromTarget"), "the previous tab is released")
    }

    func testIllegalReturnIsRetriedInsideAFunction() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let lane = BrowserLane(devTools: ChromeDevTools(discover: { chrome.url }))
        let value = try await BrowserTools.evaluate("return 5", lane: lane, run: UUID())
        XCTAssertEqual(value.stringValue, "evaluated (async function(){return 5\n})() in S-T1")
    }

    func testSensitivePagesAreRefusedLikeSensitiveWindows() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Acme Checkout", "https://shop.example/checkout")])
        defer { chrome.stop() }
        let lane = BrowserLane(devTools: ChromeDevTools(discover: { chrome.url }))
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
        let lane = BrowserLane(devTools: ChromeDevTools(discover: { chrome.url }))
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

    func testAnOpenDialogIsReportedAndChromeErrorsSurface() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let devTools = ChromeDevTools(discover: { chrome.url })
        let lane = BrowserLane(devTools: devTools)
        let run = UUID()
        let session = try await lane.session(run: run)
        chrome.push(method: "Page.javascriptDialogOpening", params: ["type": .string("confirm"), "message": .string("Leave?")], session: session)
        try await pollUntilAsync { try await lane.dialog(run: run) != nil }
        let dialog = try await lane.dialog(run: run)
        XCTAssertEqual(dialog?["message"]?.stringValue, "Leave?")
        do {
            _ = try await lane.command("Broken.method", run: run)
            XCTFail("Chrome refused")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .chrome("'Broken.method' wasn't found"))
        }
    }

    func testAnUnansweredCommandTimesOutAndALostConnectionFailsWaitingCalls() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let devTools = ChromeDevTools(discover: { chrome.url })
        do {
            _ = try await devTools.send("Never.answer", timeout: .milliseconds(200))
            XCTFail("no reply")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .timedOut("Never.answer"))
        }
        async let waiting = devTools.send("Never.answer", timeout: .seconds(10))
        try await Task.sleep(for: .milliseconds(100))
        chrome.dropConnections()
        do {
            _ = try await waiting
            XCTFail("the connection closed")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .deliveryUnknown("Never.answer"))
            XCTAssertTrue(error.mayHaveApplied)
        }
        let reconnected = try await devTools.send("Target.getTargets")
        XCTAssertEqual(reconnected["targetInfos"]?.arrayValue?.count, 1)
    }

    // MARK: Message cost and mutation boundaries

    private func attached(_ chrome: FakeChrome) async throws -> (lane: BrowserLane, devTools: ChromeDevTools, run: UUID) {
        let devTools = ChromeDevTools(discover: { chrome.url })
        let lane = BrowserLane(devTools: devTools)
        let run = UUID()
        _ = try await BrowserTools.evaluate("1", lane: lane, run: run)
        return (lane, devTools, run)
    }

    func testSteadyStateCommandsSkipTheTargetInfoReadUntilTheBrowserReportsAChange() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        let infoReads = chrome.count("Target.getTargetInfo")
        for _ in 0..<5 {
            _ = try await BrowserTools.evaluate("2", lane: lane, run: run, verification: .stamped)
        }
        XCTAssertEqual(chrome.count("Target.getTargetInfo"), infoReads, "no title or URL change was reported, so the earlier check still holds")
        _ = try await BrowserTools.evaluate("3", lane: lane, run: run)
        XCTAssertEqual(chrome.count("Target.getTargetInfo"), infoReads + 1, "a fresh command still reads the tab first")
    }

    func testAReportedTitleChangeForcesTheProtectedCheckBeforeTheNextCommand() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, devTools, run) = try await attached(chrome)
        let session = try await lane.session(run: run)
        let before = await devTools.snapshot(session: session)
        chrome.retitle("T1", "Payment details")
        try await pollUntilAsync { await devTools.snapshot(session: session) != before }
        let evaluations = chrome.count("Runtime.evaluate")
        do {
            _ = try await BrowserTools.evaluate("secret()", lane: lane, run: run, verification: .stamped)
            XCTFail("the page turned into a payment page")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .protectedPage)
        }
        XCTAssertEqual(chrome.count("Runtime.evaluate"), evaluations)
    }

    func testWithoutTargetDiscoveryEveryCommandStillReadsTheTab() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        chrome.failNext("Target.setDiscoverTargets", message: "Not allowed")
        let (lane, _, run) = try await attached(chrome)
        let infoReads = chrome.count("Target.getTargetInfo")
        _ = try await BrowserTools.evaluate("2", lane: lane, run: run, verification: .stamped)
        _ = try await BrowserTools.evaluate("3", lane: lane, run: run, verification: .stamped)
        XCTAssertEqual(chrome.count("Target.getTargetInfo"), infoReads + 2)
    }

    func testPerCharacterTypingSendsThreeMessagesPerCharacterInKeyboardOrder() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        let infoReads = chrome.count("Target.getTargetInfo")
        let before = chrome.requests.count
        let text = "Ab, 12\nz"
        _ = try await BrowserTools.typeText(text, keys: true, lane: lane, run: run)
        let sent = chrome.requests.dropFirst(before)
        let keys = sent.filter { $0.method == "Input.dispatchKeyEvent" }
        XCTAssertEqual(keys.count, text.count * 3 - 1, "three events per printable character, two for Enter")
        XCTAssertEqual(sent.count, keys.count + 1, "one tab check up front, nothing else per character")
        XCTAssertEqual(chrome.count("Target.getTargetInfo"), infoReads + 1)
        XCTAssertEqual(keys.prefix(3).map { $0.params?["type"]?.stringValue }, ["keyDown", "char", "keyUp"])
        XCTAssertEqual(keys.prefix(3).map { $0.params?["key"]?.stringValue }, ["A", "A", "A"])
        XCTAssertEqual(keys.prefix(3).first?.params?["modifiers"]?.doubleValue, 8, "an uppercase letter carries shift")
        XCTAssertTrue(keys.contains { $0.params?["key"]?.stringValue == "Enter" })
    }

    func testBulkTypingStaysOneInsertTextCommand() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        _ = try await BrowserTools.typeText("hello world", keys: false, lane: lane, run: run)
        XCTAssertEqual(chrome.count("Input.insertText"), 1)
        XCTAssertEqual(chrome.count("Input.dispatchKeyEvent"), 0)
    }

    func testRequestsInFlightAreBounded() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.hold("Input.dispatchKeyEvent")
        let text = String(repeating: "a", count: 40)
        let typing = Task { try await BrowserTools.typeText(text, keys: true, lane: lane, run: run) }
        try await pollUntilAsync { chrome.count("Input.dispatchKeyEvent") == 16 }
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(chrome.count("Input.dispatchKeyEvent"), 16, "no more than the window is ever unanswered")
        chrome.release()
        _ = try await typing.value
        XCTAssertEqual(chrome.count("Input.dispatchKeyEvent"), 120)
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

    func testClickSendsOrderedMouseEventsAfterOneCheck() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        let infoReads = chrome.count("Target.getTargetInfo")
        _ = try await BrowserTools.click(.object(["x": .number(5), "y": .number(6), "count": .number(2)]), lane: lane, run: run)
        XCTAssertEqual(chrome.count("Target.getTargetInfo"), infoReads + 1)
        let mouse = chrome.requests.filter { $0.method == "Input.dispatchMouseEvent" }
        XCTAssertEqual(mouse.map { $0.params?["type"]?.stringValue }, ["mouseMoved", "mousePressed", "mouseReleased", "mousePressed", "mouseReleased"])
        XCTAssertEqual(mouse.map { $0.params?["clickCount"]?.doubleValue }, [nil, 1, 1, 2, 2])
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

    func testLostConnectionBeforeASendReattachesToTheOriginalTabNotTheFrontOne() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com/docs"), ("T2", "Mail", "https://example.com/mail")])
        defer { chrome.stop() }
        let devTools = ChromeDevTools(discover: { chrome.url })
        let lane = BrowserLane(devTools: devTools)
        let run = UUID()
        try await lane.attach(run: run, to: "T2")
        chrome.dropConnections()
        try await pollUntilAsync { await !devTools.isConnected }
        let value = try await BrowserTools.evaluate("again", lane: lane, run: run)
        XCTAssertEqual(value.stringValue, "evaluated again in S-T2")
        XCTAssertEqual(chrome.count("Target.attachToTarget"), 2)
    }

    func testAStaleSessionErrorMeansNeverSentSoItRetriesOnTheSameTab() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com/docs"), ("T2", "Mail", "https://example.com/mail")])
        defer { chrome.stop() }
        let devTools = ChromeDevTools(discover: { chrome.url })
        let lane = BrowserLane(devTools: devTools)
        let run = UUID()
        try await lane.attach(run: run, to: "T2")
        chrome.failNext("Runtime.evaluate", message: "Session with given id not found.")
        let value = try await BrowserTools.evaluate("again", lane: lane, run: run)
        XCTAssertEqual(value.stringValue, "evaluated again in S-T2")
        XCTAssertEqual(chrome.count("Runtime.evaluate"), 2)
    }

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
        let lane = BrowserLane(devTools: devTools)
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

    func testWaitScriptKeepsTheLoadRequirementUnlessTargetReadyIsAsked() {
        let strict = BrowserTools.waitScript(selector: "a[title=\"x\"]", text: nil, requireLoad: true, milliseconds: 500)
        XCTAssertTrue(strict.contains("var requireLoad = true"))
        XCTAssertTrue(strict.contains(#"selector = "a[title=\"x\"]""#))
        XCTAssertTrue(strict.contains("MutationObserver"))
        XCTAssertTrue(strict.contains("setTimeout(function () { finish(ready()); }, 500)"))
        let early = BrowserTools.waitScript(selector: nil, text: "Done", requireLoad: false, milliseconds: 500)
        XCTAssertTrue(early.contains("var requireLoad = false"))
        XCTAssertTrue(early.contains(#"text = "Done""#))
    }

    func testWaitReadsOnceAndReturnsWithoutAnyPollingSleep() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.setEvaluator { $0.contains("MutationObserver") ? boolResult(true) : nil }
        let started = ContinuousClock.now
        let ready = try await BrowserTools.waitUntil(selector: "#go", text: nil, requireLoad: false, seconds: 10, lane: lane, run: run)
        XCTAssertTrue(ready)
        XCTAssertLessThan(started.duration(to: .now), .milliseconds(240), "no 250 ms sleep after a miss")
        let scripts = chrome.requests.compactMap { $0.params?["expression"]?.stringValue }.filter { $0.contains("MutationObserver") }
        XCTAssertEqual(scripts.count, 1)
        XCTAssertTrue(scripts[0].contains("var requireLoad = false"))
    }

    func testWaitReinstallsItsObserverAfterANavigationDestroysThePage() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.setEvaluator { $0.contains("MutationObserver") ? boolResult(true) : nil }
        chrome.failNext("Runtime.evaluate", message: "Execution context was destroyed.")
        let ready = try await BrowserTools.waitUntil(selector: "#go", text: nil, requireLoad: true, seconds: 10, lane: lane, run: run)
        XCTAssertTrue(ready)
        XCTAssertEqual(chrome.requests.compactMap { $0.params?["expression"]?.stringValue }.filter { $0.contains("MutationObserver") }.count, 2)
    }

    func testWaitReportsAMissWhenThePageNeverSatisfiesIt() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.setEvaluator { $0.contains("MutationObserver") ? boolResult(false) : nil }
        let ready = try await BrowserTools.waitUntil(selector: "#never", text: nil, requireLoad: true, seconds: 0.2, lane: lane, run: run)
        XCTAssertFalse(ready)
    }

    func testWaitRefusesAPageThatBecameProtectedWhileWaiting() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.setEvaluator { $0.contains("MutationObserver") ? boolResult(true) : nil }
        chrome.onNth("Runtime.evaluate", 2) { $0.retitleLocked("T1", "Payment details") }
        do {
            _ = try await BrowserTools.waitUntil(selector: "#x", text: nil, requireLoad: false, seconds: 1, lane: lane, run: run)
            XCTFail("the page is protected now")
        } catch let error as BrowserError {
            XCTAssertEqual(error, .protectedPage)
        }
    }

    // MARK: Scrolling

    private func probe(_ scrolled: [Double], found: Bool = false) -> JSONValue {
        let text = #"{"point":[400,300],"scrolled":\#(scrolled),"found":\#(found),"window":[0,\#(scrolled[1])]}"#
        return .object(["type": .string("string"), "value": .string(text)])
    }

    func testScrollUntilStopsAtTheFirstVerifiedTarget() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        var results = [probe([0, 0]), probe([0, 600]), probe([0, 1200], found: true)]
        chrome.setEvaluator { expression in expression.contains("elementFromPoint") && !results.isEmpty ? results.removeFirst() : nil }
        let text = try await BrowserTools.scroll(.object(["direction": .string("down"), "until": .string("#target")]), lane: lane, run: run)
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 2, "no wheel event after the target was seen")
        XCTAssertTrue(text.contains("after 2 scrolls"), text)
    }

    func testScrollUntilDoesNotScrollWhenTheTargetIsAlreadyOnScreen() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.setEvaluator { $0.contains("elementFromPoint") ? self.probe([0, 0], found: true) : nil }
        _ = try await BrowserTools.scroll(.object(["direction": .string("down"), "until": .string("#target")]), lane: lane, run: run)
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 0)
    }

    func testScrollUntilFollowsANestedScrollerAndStopsWhenNothingMovesAnymore() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        var results = [probe([0, 0, 0, 0]), probe([0, 0, 0, 300]), probe([0, 0, 0, 300]), probe([0, 0, 0, 300])]
        chrome.setEvaluator { expression in expression.contains("elementFromPoint") && !results.isEmpty ? results.removeFirst() : nil }
        let text = try await BrowserTools.scroll(.object(["direction": .string("down"), "until": .string("#target"), "maxSteps": .number(30)]), lane: lane, run: run)
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 2, "the nested scroller moved once, then nothing moved")
        XCTAssertTrue(text.contains("nothing moved"), text)
    }

    func testPlainScrollIsOneWheelEventAndKeepsItsReport() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        var results = [probe([0, 0]), probe([0, 600])]
        chrome.setEvaluator { expression in expression.contains("elementFromPoint") && !results.isEmpty ? results.removeFirst() : nil }
        let infoReads = chrome.count("Target.getTargetInfo")
        let text = try await BrowserTools.scroll(.object(["direction": .string("down")]), lane: lane, run: run)
        XCTAssertEqual(text, "scrolled; window scroll is now [0,600]")
        XCTAssertEqual(chrome.count("Input.dispatchMouseEvent"), 1)
        XCTAssertEqual(chrome.count("Target.getTargetInfo"), infoReads + 1)
    }

    // MARK: Drag

    func testDragPointsCrossTheThresholdFirstAndScaleWithDistance() {
        XCTAssertEqual(BrowserTools.dragPoints(from: (0, 0), to: (0, 0)).count, 1)
        let short = BrowserTools.dragPoints(from: (0, 0), to: (6, 0))
        XCTAssertEqual(short.count, 1, "a drag shorter than the threshold is a single move")
        XCTAssertEqual(short[0].0, 6)
        let slider = BrowserTools.dragPoints(from: (10, 10), to: (200, 10))
        XCTAssertEqual(slider.first?.0 ?? 0, 10 + BrowserTools.dragThreshold, accuracy: 0.001)
        XCTAssertEqual(slider.last?.0, 200)
        XCTAssertEqual(slider.last?.1, 10)
        XCTAssertLessThan(slider.count, BrowserTools.dragMaxMoves)
        XCTAssertEqual(slider.map { $0.0 }, slider.map { $0.0 }.sorted(), "moves advance monotonically toward the target")
        let long = BrowserTools.dragPoints(from: (0, 0), to: (5000, 3000))
        XCTAssertEqual(long.count, BrowserTools.dragMaxMoves)
        XCTAssertEqual(long.last?.0, 5000)
    }

    private func dragSummary(_ chrome: FakeChrome) -> [String] {
        chrome.requests.compactMap { request -> String? in
            switch request.method {
            case "Input.dispatchMouseEvent":
                let buttons = Int(request.params?["buttons"]?.doubleValue ?? 0)
                return "mouse:\(request.params?["type"]?.stringValue ?? ""):\(buttons)"
            case "Input.dispatchDragEvent": return "drag:\(request.params?["type"]?.stringValue ?? "")"
            case "Input.setInterceptDrags": return "intercept:\(request.params?["enabled"]?.boolValue == true)"
            default: return nil
            }
        }
    }

    func testHTMLDragKeepsEnterOverDropAndReleaseWithoutFixedPacing() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.onNth("Input.dispatchMouseEvent", 3) {
            $0.pushLocked("Input.dragIntercepted", ["data": .object(["items": .array([]), "dragOperationsMask": .number(1)])], session: "S-T1")
        }
        let started = ContinuousClock.now
        _ = try await BrowserTools.drag(.object(["fromX": .number(10), "fromY": .number(10), "toX": .number(300), "toY": .number(10)]), lane: lane, run: run)
        XCTAssertEqual(dragSummary(chrome), [
            "intercept:true", "mouse:mouseMoved:0", "mouse:mousePressed:1", "mouse:mouseMoved:1",
            "drag:dragEnter", "drag:dragOver", "drag:drop", "mouse:mouseReleased:0", "intercept:false",
        ])
        XCTAssertLessThan(started.duration(to: .now), .milliseconds(150))
    }

    func testPointerDragSendsOnlyTheMovesItNeedsAndReleases() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        _ = try await BrowserTools.drag(.object(["fromX": .number(0), "fromY": .number(0), "toX": .number(200), "toY": .number(0)]), lane: lane, run: run)
        let summary = dragSummary(chrome)
        let expectedMoves = BrowserTools.dragPoints(from: (0, 0), to: (200, 0)).count
        XCTAssertEqual(summary.filter { $0 == "mouse:mouseMoved:1" }.count, expectedMoves)
        XCTAssertLessThan(expectedMoves, 12)
        XCTAssertEqual(summary.first, "intercept:true")
        XCTAssertEqual(Array(summary.suffix(2)), ["mouse:mouseReleased:0", "intercept:false"])
        XCTAssertFalse(summary.contains { $0.hasPrefix("drag:") })
    }

    func testNavigationMidDragStopsAndTurnsInterceptionBackOff() async throws {
        let chrome = try FakeChrome(pages: [("T1", "Docs", "https://example.com")])
        defer { chrome.stop() }
        let (lane, _, run) = try await attached(chrome)
        chrome.onNth("Input.dispatchMouseEvent", 4) { $0.navigateLocked("T1", title: "Elsewhere", url: "https://example.com/next") }
        do {
            _ = try await BrowserTools.drag(.object(["fromX": .number(0), "fromY": .number(0), "toX": .number(400), "toY": .number(0)]), lane: lane, run: run)
            XCTFail("the page navigated mid-drag")
        } catch let error as BrowserError {
            guard case .interrupted = error else { return XCTFail("\(error)") }
        }
        let summary = dragSummary(chrome)
        XCTAssertEqual(summary.last, "intercept:false")
        XCTAssertFalse(summary.contains("mouse:mouseReleased:0"), "no release lands on the new page")
    }

    private func pollUntilAsync(_ condition: () async throws -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(2))
        while ContinuousClock.now < deadline {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("condition never held")
    }
}

private func boolResult(_ value: Bool) -> JSONValue {
    .object(["type": .string("boolean"), "value": .bool(value)])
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

    func failNext(_ method: String, message: String) {
        queue.sync { failures[method, default: []].append(message) }
    }

    func onNth(_ method: String, _ nth: Int, _ run: @escaping (FakeChrome) -> Void) {
        queue.sync { hooks.append((method, nth, run)) }
    }

    func setEvaluator(_ evaluator: @escaping (String) -> JSONValue?) {
        queue.sync { self.evaluator = evaluator }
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
