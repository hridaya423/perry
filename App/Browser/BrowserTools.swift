import AppKit
import Foundation
import PerryBrain
import PerryCore
import PerryRuntimes

struct BrowserTools {
    let lane: BrowserLane
    let worker: ToolWorkerContext

    static let connectName = "browser.connect"
    private static let textLimit = 20_000

    private static func clippedText(_ text: String) -> String {
        guard text.utf8.count > textLimit,
              let end = text.index(text.startIndex, offsetBy: textLimit, limitedBy: text.endIndex),
              end != text.endIndex else { return text }
        return String(text[..<end]) + "\n…truncated"
    }

    // A long page is cut before it leaves Chrome only if the cut holds more than textLimit printable ASCII
    // characters. Swift never puts two of those in one Character, so clippedText sees the same first
    // textLimit Characters as in the whole text. Otherwise the whole text is sent.
    private static let prefixIfEnough = """
    (function (t) {
      if (typeof t !== 'string' || t.length <= 65536) return t;
      var c = t.charCodeAt(65535), p = t.slice(0, c >= 0xD800 && c <= 0xDBFF ? 65535 : 65536), n = 0;
      for (var i = 0; i < p.length; i++) { var u = p.charCodeAt(i); if (u >= 32 && u <= 126) n++; }
      return n > \(textLimit) ? p : t;
    })
    """

    var executors: [any ToolExecutor] {
        let lane = lane
        let worker = worker
        return [
            BrowserPath(lane: lane, worker: worker),
            BrowserTool(
                name: Self.connectName,
                description: "Only when the user asks to connect their Chrome, Edge, Brave or Arc, so that Perry can work in its pages in the background. ui.do needs none of this. With the user's approval it opens chrome://inspect/#remote-debugging in that browser and ticks “Allow remote debugging for this browser instance”, then waits while the user clicks Allow on the browser's own prompt. name: the browser app's name, e.g. Google Chrome; omit it to use the browser whose window is in front.",
                properties: ["name": Self.string("Browser app name, e.g. Google Chrome")], tier: .orange
            ) { arguments, run in
                [.text(try await Self.connect(name: arguments["name"]?.stringValue, lane: lane, worker: worker, run: run))]
            },
            BrowserTool(
                name: "browser.page",
                description: "For web pages in Chrome, Edge, Brave or Arc, use the browser.* tools instead of screen.observe and ui.*: they read the page itself and act in the background. browser.page returns the attached tab's URL, title, viewport size, scroll position and page size, or the open JavaScript dialog if one blocks the page. The first browser call attaches to the tab in front.",
                properties: [:], readOnly: true
            ) { _, run in
                if let dialog = try await lane.dialog(run: run) {
                    return [.text("dialog open: \(Self.json(dialog)). Answer it with browser.dialog.")]
                }
                let tab = try await lane.currentTab(run: run)
                let info = try await Self.evaluate(
                    "JSON.stringify({url:location.href,title:document.title,width:innerWidth,height:innerHeight,scrollX:scrollX,scrollY:scrollY,pageWidth:document.documentElement.scrollWidth,pageHeight:document.documentElement.scrollHeight})",
                    lane: lane, run: run, verification: .stamped
                )
                return [.text("tab \(tab.id): \(info.stringValue ?? Self.json(info))")]
            },
            BrowserTool(
                name: "browser.screenshot",
                description: "Screenshot the attached tab's viewport. Image pixels are page CSS pixels, the same x, y that browser.click, browser.hover, browser.drag and browser.scroll take.",
                properties: [:], readOnly: true, vision: true
            ) { _, run in
                let metrics = try await lane.command("Page.getLayoutMetrics", run: run)
                let viewport = metrics["cssVisualViewport"]
                let ratio = try await Self.evaluate("window.devicePixelRatio", lane: lane, run: run, verification: .stamped).doubleValue ?? 1
                let width = viewport?["clientWidth"]?.doubleValue ?? 1280
                let height = viewport?["clientHeight"]?.doubleValue ?? 800
                let shot = try await lane.command("Page.captureScreenshot", [
                    "format": .string("jpeg"), "quality": .number(80),
                    "clip": .object([
                        "x": viewport?["pageX"] ?? .number(0), "y": viewport?["pageY"] ?? .number(0),
                        "width": .number(width), "height": .number(height), "scale": .number(1 / max(ratio, 0.1)),
                    ]),
                ], run: run, timeout: .seconds(30), verification: .stamped)
                guard let encoded = shot["data"]?.stringValue, let data = Data(base64Encoded: encoded) else {
                    throw BrowserError.chrome("Chrome returned no screenshot.")
                }
                let tab = try await lane.currentTab(run: run)
                return [.text("\(tab.title) — \(tab.url) (\(Int(width))×\(Int(height)) CSS px)"), .image(data: data, mimeType: "image/jpeg")]
            },
            BrowserTool(
                name: "browser.text",
                description: "Read the visible text of the attached tab, or of the first element matching a CSS selector. Up to 20,000 characters.",
                properties: ["selector": Self.string("CSS selector; omit for the whole page")], readOnly: true
            ) { arguments, run in
                let selector = arguments["selector"]?.stringValue
                let target = selector.map { "document.querySelector(\(Self.literal($0)))" } ?? "document.body"
                let text = try await Self.evaluate("\(Self.prefixIfEnough)((\(target)||{innerText:''}).innerText)", lane: lane, run: run).stringValue ?? ""
                return [.text(Self.clippedText(text))]
            },
            BrowserTool(
                name: "browser.tabs",
                description: "List the browser's open tabs with their ids, titles and URLs, and which one Perry is attached to.",
                properties: [:], readOnly: true
            ) { _, run in
                let current = try? await lane.currentTab(run: run).id
                let lines = try await lane.tabs().filter { !BrowserLane.isInternal($0.url) || $0.id == current }.map {
                    BrowserLane.isProtected($0) ? "  \($0.id)  (protected page)" : "\($0.id == current ? "* " : "  ")\($0.id)  \($0.title)  \($0.url)"
                }
                return [.text(lines.isEmpty ? "no tabs" : lines.joined(separator: "\n"))]
            },
            BrowserTool(
                name: "browser.open",
                description: "Open a URL in a new background tab and attach to it, without changing the tab the user sees.",
                properties: ["url": Self.string("Absolute URL")], required: ["url"], tier: .yellow
            ) { arguments, run in
                let url = arguments["url"]?.stringValue ?? "about:blank"
                let created = try await lane.devTools.send("Target.createTarget", ["url": .string("about:blank"), "background": .bool(true)])
                guard let target = created["targetId"]?.stringValue else { throw BrowserError.chrome("Chrome didn’t open a tab.") }
                try await lane.attach(run: run, to: target)
                return [.text(try await Self.navigate(url, lane: lane, run: run))]
            },
            BrowserTool(
                name: "browser.switch",
                description: "Attach to another tab by id, URL fragment or title. show: true also brings it to the front for the user.",
                properties: ["tab": Self.string("Tab id, URL fragment or title"), "show": .object(["type": .string("boolean")])],
                required: ["tab"], tier: .yellow
            ) { arguments, run in
                let tab = try await lane.resolve(arguments["tab"]?.stringValue ?? "")
                try await lane.attach(run: run, to: tab.id)
                if arguments["show"]?.boolValue == true {
                    _ = try await lane.devTools.send("Target.activateTarget", ["targetId": .string(tab.id)])
                }
                return [.text("attached to \(tab.id): \(tab.title) — \(tab.url)")]
            },
            BrowserTool(
                name: "browser.close",
                description: "Close a tab by id, URL fragment or title. Close only tabs you opened.",
                properties: ["tab": Self.string("Tab id, URL fragment or title")], required: ["tab"], tier: .yellow
            ) { arguments, run in
                let tab = try await lane.resolve(arguments["tab"]?.stringValue ?? "")
                if (try? await lane.currentTab(run: run).id) == tab.id { await lane.release(run: run) }
                _ = try await lane.devTools.send("Target.closeTarget", ["targetId": .string(tab.id)])
                return [.text("closed \(tab.title)")]
            },
            BrowserTool(
                name: "browser.goto",
                description: "Load a URL in the attached tab and wait for it to finish loading.",
                properties: ["url": Self.string("Absolute URL")], required: ["url"], tier: .yellow
            ) { arguments, run in
                [.text(try await Self.navigate(arguments["url"]?.stringValue ?? "", lane: lane, run: run))]
            },
            BrowserTool(
                name: "browser.click",
                description: "Click at x, y in page CSS pixels (as in browser.screenshot). Real mouse events: hover, press, release. count 2 double-clicks; button right opens a context menu.",
                properties: [
                    "x": Self.number, "y": Self.number,
                    "button": .object(["type": .string("string"), "enum": .array(["left", "right", "middle"].map(JSONValue.string))]),
                    "count": .object(["type": .string("integer")]),
                ],
                required: ["x", "y"], tier: .yellow
            ) { arguments, run in
                [.text(try await Self.click(arguments, lane: lane, run: run))]
            },
            BrowserTool(
                name: "browser.hover",
                description: "Move the mouse to x, y in page CSS pixels without clicking, for hover menus and tooltips.",
                properties: ["x": Self.number, "y": Self.number], required: ["x", "y"], tier: .yellow
            ) { arguments, run in
                _ = try await lane.command("Input.dispatchMouseEvent", ["type": .string("mouseMoved"), "x": arguments["x"] ?? .number(0), "y": arguments["y"] ?? .number(0)], run: run)
                return [.text("hovering")]
            },
            BrowserTool(
                name: "browser.drag",
                description: "Drag from one point to another in page CSS pixels with the mouse held down. Works for sliders, canvases and HTML drag and drop.",
                properties: ["fromX": Self.number, "fromY": Self.number, "toX": Self.number, "toY": Self.number],
                required: ["fromX", "fromY", "toX", "toY"], tier: .yellow
            ) { arguments, run in
                [.text(try await Self.drag(arguments, lane: lane, run: run))]
            },
            BrowserTool(
                name: "browser.type",
                description: "Type text into the focused element (click it first). keys: true sends one key event per character, for fields that format or validate on each keystroke.",
                properties: ["text": Self.string("Text to type"), "keys": .object(["type": .string("boolean")])],
                required: ["text"], tier: .yellow
            ) { arguments, run in
                [.text(try await Self.typeText(arguments["text"]?.stringValue ?? "", keys: arguments["keys"]?.boolValue == true, lane: lane, run: run))]
            },
            BrowserTool(
                name: "browser.key",
                description: "Press a key in the attached tab: Enter, Tab, Escape, Backspace, Delete, arrows, Home, End, PageUp, PageDown, Space or one character, with optional modifiers (cmd, ctrl, alt, shift).",
                properties: ["key": Self.string("Key name or character"), "modifiers": .object(["type": .string("array"), "items": .object(["type": .string("string")])])],
                required: ["key"], tier: .yellow
            ) { arguments, run in
                let modifiers = BrowserKeys.modifiers(arguments["modifiers"]?.arrayValue?.compactMap(\.stringValue) ?? [])
                try await Self.press(BrowserKeys.stroke(arguments["key"]?.stringValue ?? "", modifiers: modifiers), lane: lane, run: run)
                return [.text("pressed")]
            },
            BrowserTool(
                name: "browser.scroll",
                description: "Scroll with the mouse wheel at x, y in page CSS pixels (default: viewport centre). amount is in CSS pixels (default 600). With until, keep scrolling by amount until that selector is on screen, without overshooting or taking screenshots; it also stops when scrolling no longer moves anything, including inside nested scroll areas.",
                properties: [
                    "direction": .object(["type": .string("string"), "enum": .array(["up", "down", "left", "right"].map(JSONValue.string))]),
                    "amount": Self.number, "x": Self.number, "y": Self.number,
                    "until": Self.string("CSS selector. Scroll in steps of amount and stop at the first step where a match is on screen, at the end of the page, or after maxSteps."),
                    "maxSteps": Self.number,
                ],
                required: ["direction"], tier: .yellow
            ) { arguments, run in
                [.text(try await Self.scroll(arguments, lane: lane, run: run))]
            },
            BrowserTool(
                name: "browser.js",
                description: "Run JavaScript in the attached tab and return its JSON value (promises are awaited; a top-level return works). frame: a URL fragment of an iframe to run inside it. Use it to read the DOM, find element positions, or act when the mouse can’t.",
                properties: ["expression": Self.string("JavaScript"), "frame": Self.string("URL fragment of an iframe")],
                required: ["expression"], tier: .orange
            ) { arguments, run in
                let value = try await Self.evaluate(arguments["expression"]?.stringValue ?? "", frame: arguments["frame"]?.stringValue, lane: lane, run: run)
                let text = value.stringValue ?? Self.json(value)
                return [.text(Self.clippedText(text))]
            },
            BrowserTool(
                name: "browser.wait",
                description: "Wait up to 30 seconds for page load and all supplied conditions. Use anyText for alternative outcomes such as success or failure. It returns the first listed match. Set pageLoaded to false to act as soon as the conditions match.",
                properties: [
                    "selector": Self.string("CSS selector"), "text": Self.string("Text to wait for"), "seconds": Self.number,
                    "anyText": .object([
                        "type": .string("array"), "items": .object(["type": .string("string")]),
                        "description": .string("One or more case-sensitive substrings to look for instead of text."),
                    ]),
                    "pageLoaded": .object(["type": .string("boolean"), "description": .string("Defaults to true. Turning it off requires selector, text or anyText.")]),
                ],
                readOnly: true
            ) { arguments, run in
                let seconds = max(0, min(30, arguments["seconds"]?.doubleValue ?? 10))
                let found = try await Self.waitUntil(
                    selector: arguments["selector"]?.stringValue, text: arguments["text"]?.stringValue, anyText: try Self.anyText(arguments),
                    requireLoad: arguments["pageLoaded"]?.boolValue ?? true, seconds: seconds, lane: lane, run: run
                )
                if let label = found.stringValue { return [.text("ready: \(label)")] }
                return [.text(found.boolValue == true ? "ready" : "still waiting after \(Int(seconds)) s")]
            },
            BrowserTool(
                name: "browser.dialog",
                description: "Answer the page's open alert, confirm or prompt. accept: true clicks OK; text fills a prompt.",
                properties: ["accept": .object(["type": .string("boolean")]), "text": Self.string("Prompt answer")],
                required: ["accept"], tier: .yellow
            ) { arguments, run in
                var params: [String: JSONValue] = ["accept": .bool(arguments["accept"]?.boolValue ?? true)]
                if let text = arguments["text"]?.stringValue { params["promptText"] = .string(text) }
                _ = try await lane.command("Page.handleJavaScriptDialog", params, run: run)
                return [.text("answered")]
            },
        ]
    }

    private static let inspectURL = URL(string: "chrome://inspect/#remote-debugging")!

    private static func connect(name: String?, lane: BrowserLane, worker: ToolWorkerContext, run: UUID) async throws -> String {
        if name == nil { try lane.checkBrowser() }
        do {
            _ = try await lane.devTools.send("Browser.getVersion", timeout: .seconds(120))
            PerryPreferences.browserIsConnected = true
            return "Perry can already use the browser."
        } catch BrowserError.remoteDebuggingOff, BrowserError.notRunning {
        }
        let found = await MainActor.run { () -> (ChromeEndpoint.Browser, URL)? in
            let apps = NSWorkspace.shared.runningApplications
            let running = apps.compactMap { app in app.bundleIdentifier.map { ChromeEndpoint.RunningApp(bundleID: $0, name: app.localizedName ?? "") } }
            let order = ChromeEndpoint.onScreenWindows().map(\.bundleID)
            guard let browser = ChromeEndpoint.browser(named: name, running: running, windowOrder: order),
                  let url = apps.first(where: { $0.bundleIdentifier == browser.bundleID })?.bundleURL else { return nil }
            return (browser, url)
        }
        guard let found else {
            throw BrowserError.chrome(name.map { "\($0) isn’t open, or isn’t a Chrome-family browser." } ?? "Open Chrome, Edge, Brave or Arc and bring it to the front, or name the browser.")
        }
        let (browser, appURL) = found
        let portFile = ChromeEndpoint.activePortFile(for: browser)
        let started = Date()
        func portIsFresh() -> Bool {
            let modified = (try? FileManager.default.attributesOfItem(atPath: portFile.path))?[.modificationDate] as? Date
            return modified.map { $0 >= started.addingTimeInterval(-1) } ?? false
        }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        try ToolContext.requireDispatch()
        _ = try await NSWorkspace.shared.open([inspectURL], withApplicationAt: appURL, configuration: configuration)
        try await worker.withWorker(runID: run, resources: [.application(browser.bundleID.lowercased())]) { handle in
            let hint = ScreenTargetHint(bundleID: browser.bundleID)
            let deadline = ContinuousClock.now.advanced(by: .seconds(5))
            var page: ScreenCapturedWindow?
            while page == nil, ContinuousClock.now < deadline {
                let captured = try? await handle.capture(target: hint, .controls)
                if captured?.mentions("Allow remote debugging for this browser instance") == true { page = captured }
                else { try await Task.sleep(for: .milliseconds(300)) }
            }
            guard page != nil else { throw BrowserError.chrome("The browser didn’t show its remote debugging page.") }
            try? await handle.perform(.click(.label("Remote debugging")))
            _ = try await handle.capture(target: hint, .controls)
            try await handle.perform(.click(.label("Allow remote debugging for this browser instance")))
        }
        let deadline = ContinuousClock.now.advanced(by: .seconds(5))
        while !portIsFresh(), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(200))
        }
        guard portIsFresh() else {
            throw BrowserError.chrome("I opened chrome://inspect/#remote-debugging but couldn’t confirm the switch turned on. Ask the user to tick “Allow remote debugging for this browser instance” there.")
        }
        do {
            _ = try await lane.devTools.send("Browser.getVersion", timeout: .seconds(120))
        } catch BrowserError.timedOut {
            throw BrowserError.chrome("Remote debugging is on. The browser is asking the user to click Allow; ask them to click it, then try again.")
        }
        let inspectTabs = try await lane.tabs().filter { $0.url.hasPrefix("chrome://inspect") }
        for tab in inspectTabs {
            _ = try? await lane.devTools.send("Target.closeTarget", ["targetId": .string(tab.id)])
        }
        PerryPreferences.browserIsConnected = true
        return "Remote debugging is on and the user allowed Perry in. The browser.* tools work now."
    }

    private static let number: JSONValue = .object(["type": .string("number")])

    private static func string(_ description: String) -> JSONValue {
        .object(["type": .string("string"), "description": .string(description)])
    }

    fileprivate static func literal(_ text: String) -> String {
        String(decoding: (try? JSONEncoder().encode(text)) ?? Data("\"\"".utf8), as: UTF8.self)
    }

    private static func json(_ value: JSONValue) -> String {
        String(decoding: (try? JSONEncoder().encode(value)) ?? Data(), as: UTF8.self)
    }

    private static func anyText(_ arguments: JSONValue) throws -> [String]? {
        guard let value = arguments["anyText"], value != .null else { return nil }
        let items = value.arrayValue ?? []
        let labels = items.compactMap(\.stringValue)
        guard !labels.isEmpty, labels.count == items.count, !labels.contains("") else {
            throw BrowserError.chrome("anyText must be a list of one or more non-empty strings.")
        }
        guard (arguments["text"] ?? .null) == .null else { throw BrowserError.chrome("Give text or anyText, not both.") }
        return labels
    }

    private static func navigate(_ url: String, lane: BrowserLane, run: UUID) async throws -> String {
        let result = try await lane.command("Page.navigate", ["url": .string(url)], run: run, timeout: .seconds(30))
        if let failure = result["errorText"]?.stringValue { throw BrowserError.chrome("The page didn’t load: \(failure)") }
        _ = try? await waitUntil(selector: nil, text: nil, requireLoad: true, seconds: 15, lane: lane, run: run, verification: .stamped)
        let tab = try await lane.currentTab(run: run)
        try await BrowserLane.ensureAllowed(tab)
        return "loaded \(tab.title) — \(tab.url)"
    }

    private static func isLostContext(_ message: String) -> Bool {
        ["context was destroyed", "navigated or closed", "cannot find context"].contains { message.localizedCaseInsensitiveContains($0) }
    }

    /// Resolves as soon as the page satisfies the predicate: true, or the first of anyText on the page. False on
    /// timeout. The first read is immediate; after that a MutationObserver plus the page's own readystatechange
    /// and load events re-test it, so there is no polling interval. If a navigation destroys the page the observer
    /// lives in, it is installed again in the new document.
    static func waitUntil(
        selector: String?,
        text: String?,
        anyText: [String]? = nil,
        requireLoad: Bool,
        seconds: Double,
        lane: BrowserLane,
        run: UUID,
        verification: BrowserLane.Verification = .fresh
    ) async throws -> JSONValue {
        let hasTarget = selector != nil || text != nil || anyText != nil
        let deadline = ContinuousClock.now.advanced(by: .seconds(seconds))
        var mode = verification
        while true {
            let remaining = max(0, ContinuousClock.now.duration(to: deadline) / .milliseconds(1))
            let script = waitScript(selector: selector, text: text, anyText: anyText, requireLoad: requireLoad || !hasTarget, milliseconds: Int(remaining))
            do {
                let result = try await evaluate(script, lane: lane, run: run, verification: mode, timeout: .milliseconds(Int(remaining)) + .seconds(5))
                if let anyText {
                    guard let label = result.stringValue, anyText.contains(label) else { return .bool(false) }
                } else if result.boolValue != true {
                    return .bool(false)
                }
                if hasTarget { _ = try await lane.currentTab(run: run) }
                return result
            } catch BrowserError.chrome(let message) where isLostContext(message) {
                if remaining <= 0 { return .bool(false) }
                mode = .fresh
                try await Task.sleep(for: .milliseconds(20))
            }
        }
    }

    static func waitScript(selector: String?, text: String?, anyText: [String]? = nil, requireLoad: Bool, milliseconds: Int) -> String {
        """
        new Promise(function (resolve) {
          var requireLoad = \(requireLoad), selector = \(selector.map(literal) ?? "null"), text = \(text.map(literal) ?? "null");
          var anyText = \(anyText.map { "[" + $0.map(literal).joined(separator: ",") + "]" } ?? "null");
          function ready() {
            if (requireLoad && document.readyState !== 'complete') return false;
            if (selector !== null && !document.querySelector(selector)) return false;
            if (text !== null && !(document.body && document.body.innerText.includes(text))) return false;
            if (anyText !== null) {
              var shown = document.body ? document.body.innerText : '';
              return anyText.find(function (label) { return shown.includes(label); }) || false;
            }
            return true;
          }
          var found = ready();
          if (found) { resolve(found); return; }
          var finished = false, due = 0, trailing = null, clock = null;
          // Chrome holds setTimeout to about once a second in a hidden tab; the Atomics.waitAsync timeout is exempt.
          function later(milliseconds, then) {
            var timer;
            new Promise(function (wake) {
              timer = setTimeout(wake, milliseconds);
              try {
                if (typeof Atomics.waitAsync !== 'function' || typeof Atomics.notify !== 'function') return;
                clock = clock || new Int32Array(new WebAssembly.Memory({initial: 1, maximum: 1, shared: true}).buffer);
                Promise.resolve(Atomics.waitAsync(clock, 0, 0, milliseconds).value).then(wake);
              } catch (unavailable) {}
            }).then(function () {
              clearTimeout(timer);
              if (!finished) then();
            });
            return timer;
          }
          function finish(value) {
            if (finished) return;
            finished = true;
            observer.disconnect();
            clearTimeout(deadline);
            clearTimeout(trailing);
            if (clock) Atomics.notify(clock, 0);
            document.removeEventListener('readystatechange', check);
            window.removeEventListener('load', check);
            resolve(value);
          }
          function check() {
            if (finished) return;
            var now = performance.now();
            // One text check per 30 ms on average, two back to back: a hidden tab's timers are late even when exempt.
            if ((text !== null || anyText !== null) && due - now > 30) {
              if (trailing === null) trailing = later(due - now - 30, function () { trailing = null; check(); });
              return;
            }
            due = Math.max(due, now) + 30;
            var found = ready();
            if (found) finish(found);
          }
          var observer = new MutationObserver(check);
          observer.observe(document, {subtree: true, childList: true, characterData: true, attributes: true});
          document.addEventListener('readystatechange', check);
          window.addEventListener('load', check);
          var deadline = later(\(milliseconds), function () { finish(ready()); });
        })
        """
    }

    static func evaluate(
        _ expression: String,
        frame: String? = nil,
        lane: BrowserLane,
        run: UUID,
        verification: BrowserLane.Verification = .fresh,
        timeout: Duration = .seconds(30)
    ) async throws -> JSONValue {
        guard let frame else {
            return try await runtimeEvaluate(expression) { params in
                try await lane.command("Runtime.evaluate", params, run: run, timeout: timeout, verification: verification)
            }
        }
        _ = try await lane.session(run: run)
        let targets = try await lane.devTools.send("Target.getTargets")["targetInfos"]?.arrayValue ?? []
        if let target = targets.first(where: { $0["type"]?.stringValue == "iframe" && ($0["url"]?.stringValue ?? "").contains(frame) })?["targetId"] {
            let session = try await lane.devTools.send("Target.attachToTarget", ["targetId": target, "flatten": .bool(true)])["sessionId"]?.stringValue
            defer { if let session { Task { _ = try? await lane.devTools.send("Target.detachFromTarget", ["sessionId": .string(session)]) } } }
            return try await runtimeEvaluate(expression) { params in try await lane.devTools.send("Runtime.evaluate", params, session: session, timeout: .seconds(30)) }
        }
        let tree = try await lane.command("Page.getFrameTree", run: run)
        guard let frameID = frameID(in: tree["frameTree"], matching: frame) else { throw BrowserError.chrome("No frame’s URL contains “\(frame)”.") }
        let world = try await lane.command("Page.createIsolatedWorld", ["frameId": .string(frameID), "worldName": .string("perry"), "grantUniveralAccess": .bool(true)], run: run)
        guard let context = world["executionContextId"] else { throw BrowserError.chrome("Chrome couldn’t open that frame.") }
        return try await runtimeEvaluate(expression) { params in
            var params = params
            params["contextId"] = context
            return try await lane.command("Runtime.evaluate", params, run: run, timeout: .seconds(30))
        }
    }

    private static func frameID(in node: JSONValue?, matching fragment: String) -> String? {
        guard let node else { return nil }
        if let url = node["frame"]?["url"]?.stringValue, url.contains(fragment), node["frame"]?["parentId"] != nil {
            return node["frame"]?["id"]?.stringValue
        }
        for child in node["childFrames"]?.arrayValue ?? [] {
            if let found = frameID(in: child, matching: fragment) { return found }
        }
        return nil
    }

    private static func runtimeEvaluate(_ expression: String, send: ([String: JSONValue]) async throws -> JSONValue) async throws -> JSONValue {
        let options: [String: JSONValue] = ["returnByValue": .bool(true), "awaitPromise": .bool(true)]
        var response = try await send(options.merging(["expression": .string(expression)]) { $1 })
        if exceptionText(response)?.contains("Illegal return statement") == true {
            response = try await send(options.merging(["expression": .string("(async function(){\(expression)\n})()")]) { $1 })
        }
        if let failure = exceptionText(response) { throw BrowserError.chrome("JavaScript failed: \(failure)") }
        let result = response["result"]
        if let value = result?["value"] { return value }
        if let unserializable = result?["unserializableValue"]?.stringValue { return .string(unserializable) }
        return .null
    }

    private static func exceptionText(_ response: JSONValue) -> String? {
        guard let details = response["exceptionDetails"] else {
            return response["result"]?["subtype"]?.stringValue == "error" ? response["result"]?["description"]?.stringValue ?? "error" : nil
        }
        return details["exception"]?["description"]?.stringValue ?? details["text"]?.stringValue ?? "error"
    }

    private static func mouseCommand(_ type: String, _ point: (Double, Double), button: String, buttons: Int, clickCount: Int = 1) -> BrowserCommand {
        BrowserCommand(method: "Input.dispatchMouseEvent", params: [
            "type": .string(type), "x": .number(point.0), "y": .number(point.1),
            "button": .string(button), "buttons": .number(Double(buttons)), "clickCount": .number(Double(clickCount)),
        ])
    }

    static func click(_ arguments: JSONValue, lane: BrowserLane, run: UUID) async throws -> String {
        let x = arguments["x"] ?? .number(0), y = arguments["y"] ?? .number(0)
        let button = arguments["button"]?.stringValue ?? "left"
        let count = max(1, min(3, Int(arguments["count"]?.doubleValue ?? 1)))
        func command(_ type: String, _ clickCount: Int?) -> BrowserCommand {
            var params: [String: JSONValue] = ["type": .string(type), "x": x, "y": y]
            if let clickCount {
                params["button"] = .string(button)
                params["clickCount"] = .number(Double(clickCount))
            }
            return BrowserCommand(method: "Input.dispatchMouseEvent", params: params)
        }
        var commands = [command("mouseMoved", nil)]
        for click in 1...count {
            commands.append(command("mousePressed", click))
            commands.append(command("mouseReleased", click))
        }
        try await lane.pipeline(commands, run: run, window: 8)
        return "clicked \(json(x)), \(json(y))"
    }

    static func typeText(_ text: String, keys: Bool, lane: BrowserLane, run: UUID) async throws -> String {
        if keys {
            try await lane.pipeline(keyCommands(for: text), run: run)
        } else {
            _ = try await lane.command("Input.insertText", ["text": .string(text)], run: run)
        }
        return "typed \(text.count) characters"
    }

    static func keyCommands(for text: String) -> [BrowserCommand] {
        text.flatMap { character -> [BrowserCommand] in
            let key = character == "\n" ? "Enter" : String(character)
            return BrowserKeys.events(for: BrowserKeys.stroke(key)).map { BrowserCommand(method: "Input.dispatchKeyEvent", params: $0) }
        }
    }

    private static func press(_ stroke: BrowserKeys.Stroke, lane: BrowserLane, run: UUID) async throws {
        try await lane.pipeline(BrowserKeys.events(for: stroke).map { BrowserCommand(method: "Input.dispatchKeyEvent", params: $0) }, run: run)
    }

    private static func scrollProbe(x: String, y: String, selector: String?) -> String {
        """
        (function (x, y, selector) {
          var scrolled = [scrollX, scrollY];
          for (var element = document.elementFromPoint(x, y); element; element = element.parentElement) {
            scrolled.push(element.scrollLeft, element.scrollTop);
          }
          var found = false;
          if (selector) {
            var target = document.querySelector(selector);
            if (target) {
              var box = target.getBoundingClientRect();
              found = box.width * box.height > 0 && box.bottom > 0 && box.right > 0 && box.top < innerHeight && box.left < innerWidth;
            }
          }
          return JSON.stringify({point: [x, y], scrolled: scrolled, found: found, window: [scrollX, scrollY]});
        })(\(x), \(y), \(selector.map(literal) ?? "null"))
        """
    }

    private struct ScrollProbe {
        let point: (Double, Double)
        let scrolled: [Double]
        let found: Bool
        let window: String

        init(_ value: JSONValue) throws {
            guard let text = value.stringValue, let parsed = try? JSONValue(parsing: Data(text.utf8)),
                  let point = parsed["point"]?.arrayValue?.compactMap(\.doubleValue), point.count == 2 else {
                throw BrowserError.chrome("The page didn’t report its scroll position.")
            }
            self.point = (point[0], point[1])
            scrolled = parsed["scrolled"]?.arrayValue?.compactMap(\.doubleValue) ?? []
            found = parsed["found"]?.boolValue == true
            window = BrowserTools.json(parsed["window"] ?? .null)
        }
    }

    static func scroll(_ arguments: JSONValue, lane: BrowserLane, run: UUID) async throws -> String {
        let amount = arguments["amount"]?.doubleValue ?? 600
        let direction = arguments["direction"]?.stringValue ?? "down"
        let selector = arguments["until"]?.stringValue
        let steps = selector == nil ? 1 : max(1, min(40, Int(arguments["maxSteps"]?.doubleValue ?? 12)))
        let x = arguments["x"].map(json) ?? "innerWidth/2", y = arguments["y"].map(json) ?? "innerHeight/2"
        func read(_ x: String, _ y: String, _ verification: BrowserLane.Verification, _ gate: BrowserLane.Gate?) async throws -> ScrollProbe {
            let expression = scrollProbe(x: x, y: y, selector: selector)
            let value = try await runtimeEvaluate(expression) { params in
                try await lane.command("Runtime.evaluate", params, run: run, timeout: .seconds(30), verification: verification, within: gate)
            }
            return try ScrollProbe(value)
        }
        let gate = try await lane.begin(run: run)
        var probe = try await read(x, y, .stamped, gate)
        let (px, py) = (json(.number(probe.point.0)), json(.number(probe.point.1)))
        var scrolls = 0
        while scrolls < steps {
            if selector != nil, probe.found { return "target is on screen after \(scrolls) scrolls; window scroll is \(probe.window)" }
            _ = try await lane.command("Input.dispatchMouseEvent", [
                "type": .string("mouseWheel"), "x": .number(probe.point.0), "y": .number(probe.point.1),
                "deltaX": .number(direction == "right" ? amount : direction == "left" ? -amount : 0),
                "deltaY": .number(direction == "down" ? amount : direction == "up" ? -amount : 0),
            ], run: run, verification: .stamped, within: gate)
            scrolls += 1
            var after = try await read(px, py, .stamped, gate)
            if selector != nil, after.scrolled == probe.scrolled, !after.found {
                after = try await read(px, py, .stamped, gate)
                if after.scrolled == probe.scrolled {
                    return "scrolled \(scrolls) times and nothing moved further, so the target wasn’t found; window scroll is \(after.window)"
                }
            }
            probe = after
        }
        if selector == nil { return "scrolled; window scroll is now \(probe.window)" }
        return probe.found
            ? "target is on screen after \(scrolls) scrolls; window scroll is \(probe.window)"
            : "gave up after \(scrolls) scrolls without finding the target; window scroll is \(probe.window)"
    }

    static let dragThreshold = 8.0
    static let dragSpacing = 48.0
    static let dragMaxMoves = 12

    /// The smallest set of mouse moves that still crosses the page's drag threshold first, then travels in
    /// proportion to distance. A drag shorter than the threshold is one move.
    static func dragPoints(from: (Double, Double), to: (Double, Double)) -> [(Double, Double)] {
        let dx = to.0 - from.0, dy = to.1 - from.1
        let distance = (dx * dx + dy * dy).squareRoot()
        guard distance > dragThreshold else { return [to] }
        func point(_ travelled: Double) -> (Double, Double) {
            let t = travelled / distance
            return (from.0 + dx * t, from.1 + dy * t)
        }
        let rest = distance - dragThreshold
        let between = max(0, min(dragMaxMoves - 2, Int(rest / dragSpacing)))
        var points = [point(dragThreshold)]
        if between > 0 {
            for index in 1...between { points.append(point(dragThreshold + rest * Double(index) / Double(between + 1))) }
        }
        points.append(to)
        return points
    }

    static func drag(_ arguments: JSONValue, lane: BrowserLane, run: UUID) async throws -> String {
        let from = (arguments["fromX"]?.doubleValue ?? 0, arguments["fromY"]?.doubleValue ?? 0)
        let to = (arguments["toX"]?.doubleValue ?? 0, arguments["toY"]?.doubleValue ?? 0)
        let gate = try await lane.begin(run: run)
        var intercepting = false
        do {
            intercepting = true
            try await lane.pipeline([
                BrowserCommand(method: "Input.setInterceptDrags", params: ["enabled": .bool(true)]),
                mouseCommand("mouseMoved", from, button: "none", buttons: 0),
                mouseCommand("mousePressed", from, button: "left", buttons: 1),
            ], run: run, within: gate)
            for point in dragPoints(from: from, to: to) {
                _ = try await lane.command(
                    "Input.dispatchMouseEvent", mouseCommand("mouseMoved", point, button: "left", buttons: 1).params,
                    run: run, verification: .stamped, within: gate
                )
                if await lane.devTools.hasDragData(session: gate.session) { break }
            }
            var finish: [BrowserCommand] = []
            if let data = await lane.devTools.takeDragData(session: gate.session) {
                for type in ["dragEnter", "dragOver", "drop"] {
                    finish.append(BrowserCommand(method: "Input.dispatchDragEvent", params: ["type": .string(type), "x": .number(to.0), "y": .number(to.1), "data": data]))
                }
            }
            finish.append(mouseCommand("mouseReleased", to, button: "left", buttons: 0))
            finish.append(BrowserCommand(method: "Input.setInterceptDrags", params: ["enabled": .bool(false)]))
            try await lane.pipeline(finish, run: run, within: gate)
            intercepting = false
        } catch {
            if intercepting { await lane.cleanup("Input.setInterceptDrags", ["enabled": .bool(false)], run: run) }
            throw error
        }
        return "dragged"
    }
}

private struct BrowserTool: ToolExecutor {
    private let full: ToolSpec
    let body: @Sendable (JSONValue, UUID) async throws -> [ModelContentPart]

    init(
        name: String,
        description: String,
        properties: [String: JSONValue],
        required: [String] = [],
        tier: TrustTier = .green,
        readOnly: Bool = false,
        vision: Bool = false,
        body: @escaping @Sendable (JSONValue, UUID) async throws -> [ModelContentPart]
    ) {
        var schema: [String: JSONValue] = ["type": .string("object"), "properties": .object(properties)]
        if !required.isEmpty { schema["required"] = .array(required.map(JSONValue.string)) }
        full = ToolSpec(
            name: name, description: description, inputSchema: .object(schema), tier: tier,
            surfaces: [.agent], readOnly: readOnly, requiredCapabilities: vision ? [.tools, .vision] : [.tools]
        )
        self.body = body
    }

    var spec: ToolSpec {
        // With no such browser in front the model takes this for the way to open a page.
        let isUsable = PerryPreferences.browserIsConnected || full.name == BrowserTools.connectName && NSWorkspace.shared.frontmostApplication?.bundleIdentifier.map(ChromeEndpoint.isBrowser) == true
        guard !isUsable else { return full }
        return ToolSpec(name: full.name, description: full.description, inputSchema: full.inputSchema, tier: full.tier, surfaces: [])
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        ToolResult(callID: call.id, content: try await body(call.arguments, context.runID))
    }
}

/// An explicit path through the links, tabs and expandable sections of one site.
struct BrowserPath: ToolExecutor {
    static let name = "browser.follow"
    let lane: BrowserLane
    let worker: ToolWorkerContext
    private var observations: AgentObservationStore { worker.observations }

    var spec: ToolSpec {
        ToolSpec(name: Self.name, description: "Reserved for a path Perry has already prepared. Use browser.page for other requests.",
                 inputSchema: .object(["type": .string("object"), "properties": .object([:]), "additionalProperties": .bool(false)]),
                 tier: .yellow, surfaces: PerryPreferences.browserIsConnected ? [.agent] : [])
    }

    private static func labels(_ goal: String) -> [String]? {
        guard goal.utf8.count <= 256, !goal.contains(where: \.isNewline),
              !SpokenSteps.isConsequential(goal), !SpokenSteps.takesBack(goal) else { return nil }
        let words = goal.trimmingCharacters(in: .whitespaces).replacing(#/\.$/#, with: "")
        let verb = #/(?i)^(?:please )?(?:in (?:the |my )?browser,? )?(?:open|go to|navigate to|switch to|select|choose|expand|show me|click|tap) /#
        guard words.firstMatch(of: verb) != nil else { return nil }
        let parts = words.split(separator: #/(?i)\s*(?:>|→|,?\s+(?:and )?then\s+)\s*/#, omittingEmptySubsequences: false)
        guard (2...6).contains(parts.count) else { return nil }
        let labels = parts.map { String($0).replacing(verb, with: "").trimmingCharacters(in: .whitespaces) }
        guard Set(labels.map { $0.lowercased() }).count == labels.count, labels.allSatisfy({
            $0.utf8.count <= 64 && $0.wholeMatch(of: #/[\p{L}\p{N}][\p{L}\p{N} '&’_-]*/#) != nil
        }) else { return nil }
        return labels
    }

    static func choice(_ goal: String, target: ScreenTargetHint?) -> QuickPick.Choice? {
        guard PerryPreferences.browserIsConnected, target?.bundleID.map(ChromeEndpoint.isBrowser) == true,
              target?.processID != nil, target?.windowID != nil, target?.windowTitle?.isEmpty == false,
              OnePlan.firstApp(goal) == nil, let labels = labels(goal), let last = labels.last else { return nil }
        return .init(call: ToolCall(id: UUID().uuidString, name: name, arguments: .object([:])), receipt: "Opened \(last).", preparation: nil)
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard let target = observations.target(runID: context.runID), let bundle = target.bundleID, ChromeEndpoint.isBrowser(bundleID: bundle) else {
            return .text(call.id, "No browser window is selected.", isError: true)
        }
        return try await worker.withWorker(runID: context.runID, resources: targetResources(bundle)) { _ in
            try await context.checkContinuation()
            return await follow(call, context: context, target: target)
        }
    }

    private func follow(_ call: ToolCall, context: ToolContext, target: ScreenTargetHint) async -> ToolResult {
        let id = context.runID, errand = observations.errand(runID: id)
        guard !context.unattended, let prepared = observations.takeBrowserPath(call, runID: id), errand.done.isEmpty,
              target == observations.target(runID: id), PerryPreferences.browserIsConnected,
              let steps = prepared.plan?.steps ?? Self.labels(errand.request)?.map({ BrowserPlan.Step(state: .open, label: $0) }),
              let last = steps.last else {
            return .text(call.id, "There is no explicit path in this browser window.", isError: true)
        }
        var verified = 0, mayHaveClicked = false
        func stop(_ why: String, canInspect: Bool = false) -> ToolResult {
            PerfMark.write("browser.unresolved", runID: id)
            let message = "Verified \(verified) of \(steps.count) steps. \(steps.prefix(verified).map(\.receipt).joined(separator: " ")) \(why) Don't repeat a click."
            if mayHaveClicked { return .unresolved(call.id, message) }
            var result = ToolResult.text(call.id, message, isError: true)
            result.isOver = !canInspect
            return result
        }
        do {
            try await context.checkContinuation()
            let processes = try await lane.devTools.send("SystemInfo.getProcessInfo", timeout: .seconds(2))
            guard let pid = target.processID, let bundle = target.bundleID,
                  processes["processInfo"]?.arrayValue?.contains(where: { $0["type"]?.stringValue == "browser" && $0["id"]?.doubleValue == Double(pid) }) == true
            else { return stop("This isn't the same browser.") }
            var (gate, page) = try await lane.beginWithTab(run: id)
            guard gate.metadata != nil, !page.title.isEmpty, let title = target.windowTitle,
                  title == page.title || [" - ", " – ", " — "].contains(where: { title == page.title + $0 + QuickPick.appName(bundle) }),
                  try await lane.tabs().count(where: { $0.title == page.title }) == 1 else { return stop("The browser tab is unclear.") }
            func command(_ method: String, _ params: [String: JSONValue]) async throws -> JSONValue {
                try await context.checkContinuation()
                guard PerryPreferences.browserIsConnected, observations.errand(runID: id).request == errand.request else { throw CancellationError() }
                return try await lane.command(method, params, run: id, timeout: .seconds(2), within: gate)
            }
            func isolatedWorld() async throws -> JSONValue {
                let tree = try await command("Page.getFrameTree", [:])
                guard let frame = tree["frameTree"]?["frame"]?["id"] else { throw BrowserError.tabClosed }
                let world = try await command("Page.createIsolatedWorld", ["frameId": frame, "worldName": .string("perry.navigation")])
                guard let worldID = world["executionContextId"] else { throw BrowserError.tabClosed }
                return worldID
            }
            let changes = try await lane.devTools.pageChanges(session: gate.session, epoch: gate.epoch)
            var worldID = try await isolatedWorld()
            var nextReady = false
            for (index, step) in steps.enumerated() {
                let next = steps.dropFirst(index + 1).first
                let deadline = ContinuousClock.now + .seconds(1)
                var ready = nextReady, pressed = false, wait = false, destination: String?
                nextReady = false
                while true {
                    guard let document = gate.document else { return stop("The page changed.") }
                    let expression = Self.step(step, next: next, page: page, document: document, runID: id, press: ready, pressed: pressed, wait: wait)
                    let priorClick = mayHaveClicked
                    if ready {
                        try await context.checkContinuation()
                        mayHaveClicked = true
                        PerfMark.write("browser.dispatch", runID: id)
                    }
                    let reply = try await command("Runtime.evaluate", ["expression": .string(expression), "contextId": worldID, "returnByValue": .bool(true), "awaitPromise": .bool(true)])
                    guard let state = reply["result"]?["value"]?.stringValue else { return stop("The page changed.") }
                    if ready, ["blocked", "missing", "waiting"].contains(state) { mayHaveClicked = priorClick }
                    if state == "active" || state == "prepared" {
                        nextReady = state == "prepared"
                        if nextReady { PerfMark.write("browser.next_ready", runID: id) }
                        break
                    }
                    if state == "unconfirmed" { return stop("The page changed while I checked the click.") }
                    if state == "pending" { pressed = true }
                    guard ContinuousClock.now < deadline else { return stop("The page didn't reach the requested state.", canInspect: !pressed && state == "missing") }
                    if state == "missing", verified == 0, !pressed, !ready {
                        return .text(call.id, "No matching control on the page. Nothing was clicked. Inspect it first.", isError: true)
                    }
                    if state.hasPrefix("link:"), !ready, !pressed {
                        let url = String(state.dropFirst(5))
                        guard Self.permitsLink(url, from: page.url) else { return stop("The link needs a closer look.") }
                        destination = url
                        ready = true
                        continue
                    }
                    if state == "navigating", let destination, ready {
                        let until = ContinuousClock.now + .seconds(5)
                        while true {
                            try await context.checkContinuation()
                            let mark = changes.revision
                            guard ContinuousClock.now < until else { return stop("The linked page didn't arrive.") }
                            let (next, current) = try await lane.beginWithTab(run: id)
                            guard next.session == gate.session, next.epoch == gate.epoch, next.metadata != nil else {
                                return stop("The browser session changed.")
                            }
                            guard current.id == page.id, current.url == page.url || current.url == destination else {
                                return stop("The link went somewhere unexpected.")
                            }
                            if current.url == destination, !current.title.isEmpty {
                                guard changes.revision == mark else { continue }
                                let replaced = gate.document != next.document
                                gate = next
                                if replaced { worldID = try await isolatedWorld() }
                                let loaded = """
                                location.href === \(BrowserTools.literal(destination)) && document.title === \(BrowserTools.literal(current.title))
                                && document.readyState !== 'loading' && document.visibilityState === 'visible'
                                && !document.querySelector('dialog[open],[aria-modal=true]')
                                """
                                let check = try await command("Runtime.evaluate", ["expression": .string(loaded), "contextId": worldID, "returnByValue": .bool(true)])
                                if check["result"]?["value"]?.boolValue == true, changes.revision == mark { page = current; break }
                            }
                            await changes.wait(after: mark, within: min(.milliseconds(25), until - .now))
                        }
                        break
                    }
                    if state == "ready", !pressed {
                        ready = true
                        continue
                    }
                    if state != "pending", ready || !["waiting", "missing"].contains(state) {
                        return stop("The control isn't unique, visible and safe to open.")
                    }
                    ready = false
                    wait = true
                }
                try await context.checkContinuation()
                guard PerryPreferences.browserIsConnected, observations.errand(runID: id).request == errand.request else { throw CancellationError() }
                PerfMark.write("browser.verified", runID: id)
                verified += 1
                observations.did(step.receipt, runID: id)
            }
            try await context.checkContinuation()
            let receipt = prepared.plan?.receipt ?? last.receipt
            guard observations.markFinished(callID: call.id, text: receipt, afterActing: true, runID: id) == nil else { return stop("Part of the request remains.") }
            return .text(call.id, receipt)
        } catch {
            return stop("Navigation was interrupted.")
        }
    }

    static func permitsLink(_ value: String, from source: String) -> Bool {
        guard let origin = URL(string: source), let link = URL(string: value), link != origin,
              ["http", "https"].contains(link.scheme), link.scheme == origin.scheme,
              let host = link.host, host == origin.host, link.port == origin.port,
              link.user == nil, link.password == nil,
              let route = value.removingPercentEncoding, !route.contains("%"),
              !SpokenSteps.isConsequential(route), !PreparedText.isSecret(route) else { return false }
        return true
    }

    // Only the immediate invocation may click. Observer callbacks can only inspect the outcome.
    private static func step(_ step: BrowserPlan.Step, next: BrowserPlan.Step?, page: BrowserLane.Tab, document: Int, runID: UUID, press: Bool, pressed: Bool, wait: Bool) -> String {
        """
        (() => {
          const scope = \(BrowserTools.literal("\(runID.uuidString)/\(page.id)/\(document)"));
          const selector = 'button,summary,[role=tab],a[href],[role=button],[role=checkbox],[role=switch]';
          function authorized() {
            return location.href === \(BrowserTools.literal(page.url)) && document.title === \(BrowserTools.literal(page.title))
              && document.visibilityState === 'visible' && !document.querySelector('dialog[open],[aria-modal=true]');
          }
          if (!authorized()) return 'blocked';
          let path = globalThis.perryPath;
          if (path && (path.scope !== scope || path.root !== document.documentElement || path.url !== location.href)) {
            path.dispose();
            path = null;
          }
          if (!path) {
            if (\(press) || \(pressed)) return 'blocked';
            const controls = new Set(document.querySelectorAll(selector));
            function update(records) {
              for (const change of records) {
                if (change.type === 'attributes') {
                  const el = change.target;
                  if (el.matches(selector)) controls.add(el); else controls.delete(el);
                }
                for (const node of change.removedNodes) {
                  if (node.nodeType !== 1) continue;
                  controls.delete(node);
                  for (const child of node.querySelectorAll(selector)) controls.delete(child);
                }
                for (const node of change.addedNodes) {
                  if (node.nodeType !== 1) continue;
                  if (node.matches(selector)) controls.add(node);
                  for (const child of node.querySelectorAll(selector)) controls.add(child);
                }
              }
            }
            const observer = new MutationObserver(records => { update(records); path.changed?.(records); });
            observer.observe(document,{subtree:true,childList:true,attributes:true,characterData:true});
            let expiry;
            function dispose() {
              observer.disconnect();
              clearTimeout(expiry);
              controls.clear();
              if (globalThis.perryPath === path) delete globalThis.perryPath;
            }
            path = globalThis.perryPath = {scope,root:document.documentElement,url:location.href,controls,dispose,
              renew() { clearTimeout(expiry); expiry = setTimeout(dispose, 1500); },
              sync:() => update(observer.takeRecords())};
          }
          path.renew();
          const nextName = \(BrowserTools.literal(next?.label.lowercased() ?? "")), nextState = '\(next?.state.rawValue ?? "")';
          function inspect(commit, checking, name = \(BrowserTools.literal(step.label.lowercased())), wanted = '\(step.state.rawValue)') {
            if (!authorized() || path !== globalThis.perryPath || path.root !== document.documentElement) return 'blocked';
            path.sync();
            let el = null;
            // Re-evaluate names and visibility on every commit. An ancestor's CSS can change both.
            for (const control of path.controls) {
              if (control.innerText?.trim().toLowerCase() !== name || control.getRootNode() !== document || !control.matches(selector) ||
                  !control.checkVisibility({opacityProperty:true,visibilityProperty:true})) continue;
              if (el) return 'blocked';
              el = control;
            }
            if (!el) return 'missing';
            const r = el.getBoundingClientRect();
            if (!el.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)) ||
                el.closest('form,[inert],[aria-hidden=true],[aria-disabled=true],:disabled') ||
                !el.matches('a,button,summary,div,span,li') || el.parentElement?.closest('a') || el.isContentEditable || el.hasAttribute('aria-labelledby') || el.hasAttribute('form') ||
                el.querySelector('a,button,input,select,textarea,[role=button]') ||
                el.hasAttribute('aria-label') && el.getAttribute('aria-label').trim().toLowerCase() !== name) return 'blocked';
            const row = el.closest('tr,[role=row],li,[role=listitem]');
            const key = row && JSON.stringify([row.id,row.dataset.id,row.dataset.key,row.getAttribute('aria-rowindex'),row.innerText]);
            const panelID = el.getAttribute('aria-controls'), panel = panelID ? document.getElementById(panelID) : null;
            const owner = el.closest('[role=tablist],details');
            if (commit || checking) {
              const found = path.candidate;
              if (!found || found.name !== name || found.wanted !== wanted || found.element !== el || found.key !== key ||
                  found.row !== row || found.owner !== owner || found.panelID !== panelID || found.panel !== panel ||
                  found.role !== el.getAttribute('role') || checking !== found.sent) return 'blocked';
            }
            const link = el.matches('a[href]') ? el.href : null;
            if (link) {
              if (wanted !== 'open' || el.origin !== location.origin || el.hasAttribute('download') ||
                  el.hasAttribute('ping') || el.hasAttribute('role') || document.querySelector('base[target]') ||
                  (el.target && el.target !== '_self')) return 'blocked';
            } else if (wanted !== 'open') {
              if (el.hasAttribute('aria-expanded')) return 'blocked';
              const checked = el.matches('[role=switch],[role=checkbox]');
              if (!checked && !el.matches('button[aria-pressed]:not([role])')) return 'blocked';
              const state = el.getAttribute(checked ? 'aria-checked' : 'aria-pressed');
              if (!['true','false'].includes(state)) return 'blocked';
              if ((state === 'true') === (wanted === 'on')) return 'active';
            } else if (el.matches('details > summary')) {
              if (el.parentElement.querySelector(':scope > summary') !== el) return 'blocked';
              if (el.parentElement.open) return 'active';
            } else {
              const tab = el.matches('[role=tab]') && el.closest('[role=tablist]');
              if (!tab && !el.matches('button[aria-expanded]')) return 'blocked';
              const state = el.getAttribute(tab ? 'aria-selected' : 'aria-expanded');
              if (!['true','false'].includes(state) || !panel || panel === el) return 'blocked';
              if (state === 'true') {
                return !panel.closest('[aria-hidden=true]') && panel.checkVisibility({opacityProperty:true,visibilityProperty:true})
                    && panel.getBoundingClientRect().height > 0 ? 'active' : 'waiting';
              }
            }
            if (checking) return 'pending';
            if (!commit) {
              path.candidate = {name, wanted, link, element:el, row, key, panelID, panel, owner,
                                role:el.getAttribute('role'), sent:false, time:performance.now()};
              return link ? 'link:' + link : 'ready';
            }
            const found = path.candidate;
            if (found.link !== link || found.sent || performance.now() - found.time > 50) return 'blocked';
            found.sent = true;
            el.click();
            return link ? 'navigating' : 'pending';
          }
          function outcome(value) {
            if (value !== 'active') return value;
            delete path.candidate;
            if (!nextName) { path.dispose(); return 'active'; }
            return inspect(false, false, nextName, nextState) === 'ready' ? 'prepared' : 'active';
          }
          if (!\(press) && !\(wait) && !\(pressed)) return outcome(inspect(false, false));
          return new Promise((resolve, reject) => {
            let checking = \(pressed), timer;
            function finish(value) {
              delete path.changed;
              clearTimeout(timer);
              resolve(checking && value === 'blocked' ? 'unconfirmed' : outcome(value));
            }
            function read(expired) {
              try {
                const value = inspect(false, checking);
                if (!['waiting','missing','pending'].includes(value)) finish(value);
                else if (expired) finish(checking ? 'pending' : value);
              } catch (error) { path.dispose(); clearTimeout(timer); reject(error); }
            }
            path.changed = records => {
              const candidate = path.candidate;
              if (checking && candidate && records.every(({target}) =>
                  !candidate.element.contains(target) && !target.contains(candidate.element) &&
                  !candidate.panel?.contains(target) && !candidate.row?.contains(target))) return;
              read(false);
            };
            timer = setTimeout(() => read(true), 25);
            if (\(press)) {
              const result = inspect(true, false);
              if (result !== 'pending') return finish(result);
              checking = true;
            }
            read(false);
          });
        })()
        """
    }
}
