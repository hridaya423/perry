import AppKit
import CryptoKit
import os
import XCTest
import PerryBrain
@testable import Perry

private final class TimedObservationProvider: ModelProvider {
    let id: ProviderID = .codex
    let displayName = "Timed observation"
    let capabilities: ModelCapabilities = [.vision, .tools, .streaming]
    private let requests = OSAllocatedUnfairLock(initialState: 0)
    var requestCount: Int { requests.withLock { $0 } }

    func warm() async {}

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        requests.withLock { $0 += 1 }
        let grounded = request.messages.contains { message in
            guard case .toolResult(_, let parts, false) = message else { return false }
            return parts.contains { if case .image = $0 { return true }; return false }
        }
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    try await Task.sleep(for: .milliseconds(150))
                    if grounded {
                        continuation.yield(.textDelta("Observed"))
                        continuation.yield(.done(.endTurn))
                    } else if self.requestCount == 1 {
                        continuation.yield(.toolCall(.init(id: "observe", name: "screen.observe", arguments: .object([:]))))
                        continuation.yield(.done(.toolUse))
                    } else {
                        continuation.yield(.done(.cancelled))
                    }
                    continuation.finish()
                } catch { continuation.finish(throwing: error) }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

private enum RealApp: String {
    case textEdit = "com.apple.TextEdit"
    case finder = "com.apple.finder"

    var name: String { self == .textEdit ? "textedit" : "finder" }
}

private struct BenchmarkFailure: Error, CustomStringConvertible {
    let description: String
}

private struct Disposable {
    let app: NSRunningApplication
    let token: String
    let ownsProcess: Bool

    @MainActor func close() {
        let ax = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(ax, 0.5)
        let exact = AXQuery.elements(ax, kAXWindowsAttribute).filter {
            AXQuery.string($0, kAXTitleAttribute)?.contains(token) == true
        }
        if exact.count == 1, let button = AXQuery.element(exact[0], kAXCloseButtonAttribute) {
            AXUIElementPerformAction(button, kAXPressAction as CFString)
        }
        guard ownsProcess else { return }
        app.terminate()
    }
}

private struct Timings {
    var launchToWindow = [Double]()
    var launchToReady = [Double]()
    var first = [Double]()
    var warm = [Double]()

    static func milliseconds(_ duration: Duration) -> Double {
        Double(duration.components.seconds) * 1000 + Double(duration.components.attoseconds) / 1e15
    }

    static func line(_ app: RealApp, _ metric: String, _ values: [Double]) -> String {
        guard !values.isEmpty else { return "REALPLAN \(app.name) \(metric) n=0" }
        let sorted = values.sorted()
        func percentile(_ p: Double) -> Double {
            let position = Double(sorted.count - 1) * p
            let lower = Int(position)
            let upper = Int(position.rounded(.up))
            return sorted[lower] + (sorted[upper] - sorted[lower]) * (position - Double(lower))
        }
        return String(format: "REALPLAN %@ %@ n=%d p50=%.1f p95=%.1f max=%.1f ms", app.name, metric, sorted.count,
                      percentile(0.5), percentile(0.95), sorted[sorted.count - 1])
    }
}

@MainActor
final class RealPlanLiveTests: XCTestCase {
    private static let placeholder = "{T}"

    private var repeats: Int { max(1, Int(ProcessInfo.processInfo.environment["PERRY_REAL_PLAN_REPEATS"] ?? "") ?? 3) }
    private var warmCount: Int { max(1, Int(ProcessInfo.processInfo.environment["PERRY_REAL_PLAN_WARM"] ?? "") ?? 20) }

    private func imageDifference(_ a: CGImage, _ b: CGImage) throws -> Double {
        func thumbnail(_ image: CGImage) throws -> [UInt8] {
            var pixels = [UInt8](repeating: 0, count: 64 * 64)
            try pixels.withUnsafeMutableBytes { data in
                let context = try XCTUnwrap(CGContext(data: data.baseAddress, width: 64, height: 64,
                    bitsPerComponent: 8, bytesPerRow: 64, space: CGColorSpaceCreateDeviceGray(),
                    bitmapInfo: CGImageAlphaInfo.none.rawValue))
                context.interpolationQuality = .high
                context.draw(image, in: CGRect(x: 0, y: 0, width: 64, height: 64))
            }
            return pixels
        }
        let actual = try thumbnail(a)
        let expected = try thumbnail(b)
        XCTAssertNotEqual(actual.min(), actual.max(), "Blank backing-store frame")
        let difference = zip(actual, expected).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }
        return Double(difference) / (64 * 64 * 255)
    }

    func testColdDriverComparison() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let digest = env["PERRY_COLD_DRIVER_SHA"] else { throw XCTSkip("Requires the pinned lab drivers") }
        let base = try XCTUnwrap(CuaDriverConfiguration.discover())
        var drivers = [("signed", base)]
        for (folder, expected) in [("out", try XCTUnwrap(env["PERRY_CONTROL_DRIVER_SHA"])), ("out-cold", digest)] {
            let url = FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Honey/perry-test/build/cua-experimental/\(folder)/cua-driver")
            let hash = SHA256.hash(data: try Data(contentsOf: url)).map { String(format: "%02x", $0) }.joined()
            guard hash == expected else { return XCTFail("Unexpected driver hash for \(folder)") }
            drivers.append((folder == "out" ? "control" : "candidate", CuaDriverConfiguration(executableURL: url,
                capabilityManifestURL: base.capabilityManifestURL, hostBundleID: base.hostBundleID)))
        }
        #if DEBUG
        if env["PERRY_COMPARE_SAMPLED"] == "1" {
            let candidate = try XCTUnwrap(drivers.last).1
            if env["PERRY_COMPARE_PREVIOUS"] == "1" {
                drivers[1].0 = "previous"
            }
            drivers.append(("sampled", candidate))
            if env["PERRY_COMPARE_BACKING"] == "1" {
                drivers.append(("backing", candidate))
            }
        }
        #endif
        for app in [RealApp.textEdit, .finder] {
            let root = try makeTemporaryDirectory().resolvingSymlinksInPath()
            let (fixture, _) = try await launch(app, token: newToken(), root: root)
            defer { fixture.close() }
            let window = try await observe(fixture, bundleID: app.rawValue)
            var cold = Array(repeating: [Double](), count: drivers.count)
            var warm = cold
            var reference: CGImage?
            for trial in 0..<(repeats * drivers.count) {
                let i = (trial + trial / drivers.count) % drivers.count
                let (label, config) = drivers[i]
                var launchDriver = CuaLiveLauncher.make(driver: config, supportDirectory: root)
                let sampled = ["sampled", "previous", "backing"].contains(label)
                #if DEBUG
                if sampled {
                    launchDriver = { target in
                        try await CuaLiveProcessChannel.launchSampled(
                            configuration: config, target: target, supportDirectory: root,
                            backing: label == "backing", profile: label != "previous")
                    }
                }
                #endif
                let live = CuaLiveController(configuration: CuaLiveConfiguration(), driverURL: config.executableURL,
                                             launcher: launchDriver)
                do {
                    let start = ContinuousClock.now
                    let first = try await live.observe(target: window)
                    let middle = ContinuousClock.now
                    let next = try await live.observe(target: window)
                    let end = ContinuousClock.now
                    cold[i].append(Timings.milliseconds(start.duration(to: middle)))
                    warm[i].append(Timings.milliseconds(middle.duration(to: end)))
                    for frame in [first, next] {
                        XCTAssertEqual(frame.target.windowID, window.windowID)
                        XCTAssertEqual(frame.target.processID, window.processID)
                        let image = try XCTUnwrap(NSBitmapImageRep(data: frame.image)?.cgImage)
                        XCTAssertFalse(frame.outline.isEmpty)
                        if label == "signed" { reference = image }
                        if label == "backing" {
                            let expected = try XCTUnwrap(reference)
                            XCTAssertEqual(image.width, expected.width)
                            XCTAssertEqual(image.height, expected.height)
                            let delta = try imageDifference(image, expected)
                            XCTAssertLessThan(delta, 0.05, "Backing store differs from the signed reference")
                            print("FRAMEDELTA", app.name, delta)
                        }
                        if sampled { XCTAssertEqual(frame.source, "sampled") }
                    }
                    print("COLDPAIR", app.name, label, cold[i].last!, warm[i].last!,
                          first.outline.utf8.count, first.partial, next.outline.utf8.count, next.partial, first.source ?? "nil")
                } catch {
                    await live.stop()
                    throw error
                }
                await live.stop()
            }
            for (i, driver) in drivers.enumerated() {
                print(Timings.line(app, driver.0 + "-cold", cold[i]))
                print(Timings.line(app, driver.0 + "-warm", warm[i]))
            }
        }
    }

    func testColdWindowStages() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PERRY_WINDOW_BENCH"] == "1")
        for app in [RealApp.textEdit, .finder] {
            try await measureColdWindow(app)
        }
    }

    private func measureColdWindow(_ app: RealApp) async throws {
        let root = try makeTemporaryDirectory().resolvingSymlinksInPath()
        let (fixture, _) = try await launch(app, token: newToken(), root: root)
        defer { fixture.close() }
        let window = try await observe(fixture, bundleID: app.rawValue)
        let modes: [(name: String, purpose: WindowCapturePurpose)] = [
            ("listed-driver", .interactive), ("exact-driver", .interactive),
            ("exact-guide", .guide), ("exact-preview", .preview), ("first-evidence", .firstEvidence),
        ]
        struct Sample {
            var resolve = [Double]()
            var capture = [Double]()
            var total = [Double]()
        }
        var timings = Array(repeating: Sample(), count: modes.count)
        for trial in 0..<(modes.count * repeats) {
            let mode = (trial + trial / modes.count) % modes.count
            let hint = ScreenTargetHint(bundleID: app.rawValue, processID: window.processID,
                                        windowID: mode == 0 ? nil : window.windowID, windowTitle: window.title)
            let client = CuaDriverClient()
            let session = UUID().uuidString
            do {
                let start = ContinuousClock.now
                await client.prewarm()
                let ready = ContinuousClock.now
                let target = try await client.resolveTarget(hint, sessionID: session)
                let resolved = ContinuousClock.now
                let capture = try await client.capture(resolvedTarget: target, sessionID: session, purpose: modes[mode].purpose)
                let end = ContinuousClock.now
                XCTAssertEqual(target.windowID, window.windowID)
                XCTAssertEqual(target.processID, window.processID)
                XCTAssertEqual(target.title, window.title)
                let image = try XCTUnwrap(NSBitmapImageRep(data: capture.screenshotData))
                XCTAssertGreaterThan(image.pixelsWide, 0)
                XCTAssertGreaterThan(image.pixelsHigh, 0)
                if modes[mode].purpose != .preview { XCTAssertNotNil(capture.snapshotID) }
                timings[mode].resolve.append(Timings.milliseconds(ready.duration(to: resolved)))
                timings[mode].capture.append(Timings.milliseconds(resolved.duration(to: end)))
                timings[mode].total.append(Timings.milliseconds(start.duration(to: end)))
                print("WINDOWSTAGES", app.name, modes[mode].name, capture.screenshotMIMEType, image.pixelsWide, image.pixelsHigh,
                      "complete", capture.treeComplete, "elements", capture.accessibilitySnapshotModel?.elements.count ?? 0)
            } catch {
                await client.shutdown()
                throw error
            }
            await client.shutdown()
        }
        for (index, mode) in modes.enumerated() {
            let sample = timings[index]
            print(Timings.line(app, mode.name + "-resolve", sample.resolve))
            print(Timings.line(app, mode.name + "-capture", sample.capture))
            print(Timings.line(app, mode.name + "-cold-total", sample.total))
        }
    }

    func testFirstObservationDuringModelDelay() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PERRY_OBSERVE_BENCH"] == "1")
        let root = try makeTemporaryDirectory().resolvingSymlinksInPath()
        let app = RealApp.textEdit
        let (fixture, _) = try await launch(app, token: newToken(), root: root)
        defer { fixture.close() }
        let window = try await observe(fixture, bundleID: app.rawValue)
        let target = ScreenTargetHint(bundleID: app.rawValue, processID: window.processID,
                                      windowID: window.windowID, windowTitle: window.title)
        let workers = ScreenWorkerService()
        let lease = ForegroundWorkerLease()
        let observations = AgentObservationStore()
        let tools = ScreenTools(workers: workers, lease: lease, observations: observations)
        var first = [[Double](), [Double](), [Double]()]
        var total = [[Double](), [Double](), [Double]()]
        var finished = [[Double](), [Double](), [Double]()]
        for trial in 0..<(3 * repeats) {
            let group = (trial + trial / 3) % 3
            let runID = UUID()
            // Bind the same window without a coordinator hint for the on-demand control.
            if group == 0 { observations.setTarget(target, runID: runID) }
            let provider = TimedObservationProvider()
            let coordinator = AgentCoordinator(
                provider: { _ in provider }, host: PerryToolHost(executors: tools.executors),
                threads: ThreadStore(directory: root), consent: ToolConsentStore(directory: nil),
                observations: observations, workers: workers, workerLease: lease
            )
            let start = ContinuousClock.now
            var dispatch: ContinuousClock.Instant?
            let result = await coordinator.runToEnd(threadID: UUID(), goal: group == 2 ? "Continue" : "Observe this window", kind: .doTask, runID: runID, target: group == 0 ? nil : target) { event in
                switch event {
                case .toolCallStarted: dispatch = .now
                case .toolCallFinished(let result):
                    let end = ContinuousClock.now
                    XCTAssertFalse(result.isError)
                    if group == 1 {
                        XCTAssertNil(observations.snapshot(runID: runID), "Preview must not authorize input")
                    }
                    XCTAssertTrue(result.content.contains { if case .image = $0 { true } else { false } })
                    if let dispatch { first[group].append(Timings.milliseconds(dispatch.duration(to: end))) }
                    total[group].append(Timings.milliseconds(start.duration(to: end)))
                default: break
                }
            }
            finished[group].append(Timings.milliseconds(start.duration(to: .now)))
            XCTAssertEqual(provider.requestCount, group == 1 ? 1 : 2)
            XCTAssertEqual(result.finish, .completed)
        }
        for (group, name) in ["on-demand", "grounded", "prewarmed"].enumerated() {
            XCTAssertEqual(first[group].count, repeats)
            print(Timings.line(app, name + "-turn-to-finish-150ms-per-request", finished[group]))
            print(Timings.line(app, name + "-dispatch-to-image", first[group]))
            print(Timings.line(app, name + "-turn-to-image-150ms-provider", total[group]))
        }
    }

    func testTextEditVerifiedWait() async throws { try await benchmark(.textEdit) }
    func testFinderVerifiedWait() async throws { try await benchmark(.finder) }

    private func benchmark(_ app: RealApp) async throws {
        let environment = ProcessInfo.processInfo.environment
        try XCTSkipUnless(environment["PERRY_REAL_PLAN_BENCH"] == "1", "Set PERRY_REAL_PLAN_BENCH=1")
        try XCTSkipUnless(environment["PERRY_PREPARED_ACT"] == "1", "ui.verifiedPlan needs PERRY_PREPARED_ACT=1")
        try XCTSkipUnless(AXIsProcessTrusted(), "Accessibility is not granted to the test host")
        let root = try makeTemporaryDirectory().resolvingSymlinksInPath()
        do {
            let template = try await calibrate(app, root: root)
            var timings = Timings()
            for _ in 0..<repeats { try await measure(app, template: template, root: root, into: &timings) }
            print(Timings.line(app, "launch-to-window", timings.launchToWindow))
            print(Timings.line(app, "launch-to-ready", timings.launchToReady))
            print(Timings.line(app, "first-verified", timings.first))
            print(Timings.line(app, "warm-verified", timings.warm))
        } catch let skip as BenchmarkFailure {
            XCTFail(skip.description)
        }
    }

    private func newToken() -> String {
        String(UUID().uuidString.lowercased().replacingOccurrences(of: "-", with: "").prefix(12))
    }

    private func launch(_ app: RealApp, token: String, root: URL) async throws -> (Disposable, ContinuousClock.Instant) {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        switch app {
        case .textEdit:
            let file = root.appendingPathComponent("perry-plan-\(token).txt")
            try Data("disposable \(token)\n".utf8).write(to: file)
            let url = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: app.rawValue))
            let existing = Set(NSRunningApplication.runningApplications(withBundleIdentifier: app.rawValue).map(\.processIdentifier))
            configuration.createsNewApplicationInstance = true
            configuration.arguments = ["-ApplePersistenceIgnoreState", "YES"]
            let start = ContinuousClock.now
            let running = try await NSWorkspace.shared.open([file], withApplicationAt: url, configuration: configuration)
            guard !existing.contains(running.processIdentifier) else {
                throw BenchmarkFailure(description: "TextEdit did not start a separate instance; refusing to touch a user-owned one")
            }
            return (Disposable(app: running, token: token, ownsProcess: true), start)
        case .finder:
            let folder = root.appendingPathComponent("perry-plan-\(token)", isDirectory: true)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try Data("disposable".utf8).write(to: folder.appendingPathComponent("perry-plan-\(token)-item.txt"))
            let start = ContinuousClock.now
            let running = try await NSWorkspace.shared.open(folder, configuration: configuration)
            return (Disposable(app: running, token: token, ownsProcess: false), start)
        }
    }

    private func observe(_ disposable: Disposable, bundleID: String) async throws -> ScreenWindowTarget {
        let pid = disposable.app.processIdentifier
        let ax = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(ax, 0.5)
        let deadline = ContinuousClock.now.advanced(by: .seconds(20))
        var lastNudge = ContinuousClock.now
        while ContinuousClock.now < deadline {
            let windows = AXQuery.elements(ax, kAXWindowsAttribute).filter {
                AXQuery.string($0, kAXTitleAttribute)?.contains(disposable.token) == true
            }
            if windows.count == 1, let window = windows.first,
               let title = AXQuery.string(window, kAXTitleAttribute), let frame = AXQuery.frame(of: window),
               AXQuery.bool(ax, kAXFrontmostAttribute),
               let focused = AXQuery.element(ax, kAXFocusedWindowAttribute), CFEqual(focused, window),
               let id = Self.windowID(pid: pid, near: frame),
               VerifiedAXSession.isFrontWindow(pid: pid, windowID: id) {
                return ScreenWindowTarget(
                    bundleID: bundleID, processID: pid, windowID: id, connectionGeneration: 1, sessionID: "real-plan",
                    title: title, x: frame.minX, y: frame.minY, width: frame.width, height: frame.height,
                    zIndex: nil, isOnScreen: true, isOnCurrentSpace: true
                )
            }
            if lastNudge.duration(to: .now) > .milliseconds(250) {
                disposable.app.activate(options: [])
                lastNudge = .now
            }
            try await Task.sleep(for: .milliseconds(5))
        }
        throw BenchmarkFailure(description: "The disposable window never became the focused front window")
    }

    fileprivate static func windowID(pid: pid_t, near frame: CGRect) -> Int64? {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        let matches = ((list as? [[String: Any]]) ?? []).compactMap { window -> Int64? in
            guard window[kCGWindowOwnerPID as String] as? pid_t == pid,
                  window[kCGWindowLayer as String] as? Int == 0,
                  let bounds = (window[kCGWindowBounds as String] as? NSDictionary)
                      .flatMap({ CGRect(dictionaryRepresentation: $0 as CFDictionary) }),
                  abs(bounds.minX - frame.minX) <= 2, abs(bounds.minY - frame.minY) <= 2,
                  abs(bounds.width - frame.width) <= 2, abs(bounds.height - frame.height) <= 2 else { return nil }
            return window[kCGWindowNumber as String] as? Int64
        }
        return matches.count == 1 ? matches[0] : nil
    }

    private func calibrate(_ app: RealApp, root: URL) async throws -> String {
        let token = newToken()
        let (disposable, _) = try await launch(app, token: token, root: root)
        defer { disposable.close() }
        let target = try await observe(disposable, bundleID: app.rawValue)
        let session = VerifiedAXSession(target: target)
        let deadline = ContinuousClock.now.advanced(by: .seconds(10))
        var controls = 0
        while ContinuousClock.now < deadline {
            let read = try await session.read(valueLabels: [])
            controls = read.count
            let labels = read.map(\.label).filter { $0.contains(token) }
            let counts = Dictionary(labels.map { ($0, 1) }, uniquingKeysWith: +)
            if let label = counts.filter({ $0.value == 1 }).keys.min(by: { ($0.count, $0) < ($1.count, $1) }) {
                return label.replacingOccurrences(of: token, with: Self.placeholder)
            }
            if app == .finder {
                let buttons = read.filter { $0.role == "AXButton" && $0.enabled }
                if let label = buttons.map(\.label).sorted().first(where: { label in
                    read.filter { $0.label == label }.count == 1
                }) { return label }
            }
            try await Task.sleep(for: .milliseconds(100))
        }
        throw BenchmarkFailure(description: "\(app.name): no unique accessible label carries the disposable token (\(controls) controls read)")
    }

    private func measure(_ app: RealApp, template: String, root: URL, into timings: inout Timings) async throws {
        let token = newToken()
        let label = template.replacingOccurrences(of: Self.placeholder, with: token)
        let (disposable, start) = try await launch(app, token: token, root: root)
        defer { disposable.close() }
        let target = try await observe(disposable, bundleID: app.rawValue)
        let windowReady = ContinuousClock.now
        timings.launchToWindow.append(Timings.milliseconds(start.duration(to: windowReady)))

        let store = AgentObservationStore()
        let dispatches = OSAllocatedUnfairLock(initialState: 0)
        let tool = VerifiedPlanTool(
            worker: ToolWorkerContext(workers: ScreenWorkerService(), lease: nil, observations: store),
            didDispatch: { dispatches.withLock { $0 += 1 } }
        )
        let host = PerryToolHost(executors: [tool])
        let context = ToolContext(surface: .agent)
        let call = ToolCall(id: "wait", name: VerifiedPlanTool.name, arguments: .object([
            "steps": .array([.array([.string("wait"), .string(label)])])
        ]))

        func run() async -> (ToolResult, ContinuousClock.Instant, Duration) {
            store.store(.init(index: ElementIndex(elements: []), window: target), runID: context.runID)
            let begin = ContinuousClock.now
            let result = await host.handle(call, context: context)
            let end = ContinuousClock.now
            return (result, end, begin.duration(to: end))
        }

        let first = await run()
        guard !first.0.isError else { return XCTFail("\(app.name) first verified wait failed: \(first.0)") }
        timings.launchToReady.append(Timings.milliseconds(start.duration(to: first.1)))
        timings.first.append(Timings.milliseconds(first.2))
        for _ in 0..<warmCount {
            let warm = await run()
            guard !warm.0.isError else { return XCTFail("\(app.name) warm verified wait failed: \(warm.0)") }
            timings.warm.append(Timings.milliseconds(warm.2))
        }
        XCTAssertEqual(dispatches.withLock { $0 }, 0, "A read-only wait must dispatch no action")
    }
}

@MainActor
final class RealEditorInputTests: XCTestCase {
    enum Editor { case chrome, richText, textEdit, code }

    func testVisualStudioCode() async throws { try await exercise(.code) }
    func testChromeContentEditable() async throws { try await exercise(.richText) }
    func testChromeHTMLInput() async throws { try await exercise(.chrome) }
    func testTextEditMarkdown() async throws { try await exercise(.textEdit) }

    private func gate() throws {
        let environment = ProcessInfo.processInfo.environment
        try XCTSkipUnless(environment["PERRY_REAL_EDITOR_TESTS"] == "1", "Set PERRY_REAL_EDITOR_TESTS=1")
        try XCTSkipUnless(AXIsProcessTrusted(), "Accessibility is not granted to the test host")
    }

    private static let seed = "Draft"

    private static func page(token: String, rich: Bool) -> String {
        let control = rich
            ? "<div id='ed' contenteditable='true' role='textbox' aria-multiline='true'>\(seed)</div>"
            : "<input id='ed'>"
        return """
        <!doctype html><meta charset="utf-8"><title>perry-editor-\(token)</title>
        \(control)
        <script>
        const editor = document.getElementById('ed');
        const model = {text: '', revisions: 0};
        editor.oninput = e => {
            if (e.isComposing) return;
            model.text = editor.value ?? editor.textContent;
            model.revisions++;
            if (model.text.endsWith('!')) document.title = 'perry-editor-\(token)|' + model.revisions + '|' + model.text;
        };
        editor.focus();
        if (editor.isContentEditable) getSelection().collapse(editor.firstChild, editor.textContent.length);
        </script>
        """
    }

    private func exercise(_ editor: Editor) async throws {
        let rich = editor == .richText
        let browser = rich || editor == .chrome
        let code = editor == .code
        try gate()
        let bundleID = code ? "com.microsoft.VSCode" : browser ? "com.google.Chrome" : "com.apple.TextEdit"
        let ext = code ? "txt" : browser ? "html" : "md"
        let token = String(UUID().uuidString.lowercased().replacingOccurrences(of: "-", with: "").prefix(12))
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-real-editor-\(token)", isDirectory: true).resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let file = root.appendingPathComponent("perry-editor-\(token).\(ext)")
        let editorRepeats = Int(ProcessInfo.processInfo.environment["PERRY_EDITOR_REPEATS"] ?? "") ?? 10
        let repeats = browser ? 20 : code ? min(100, max(1, editorRepeats)) : 1
        defer { PerfMark.flush() }
        let original = code ? "abc" : browser ? Self.page(token: token, rich: rich) : "disposable \(token)\n"
        try Data(original.utf8).write(to: file)
        let label = rich ? "contenteditable" : "\(bundleID)-\(ext)"

        guard let appURL = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) else {
            throw XCTSkip("REALEDITOR \(label) unsupported: Application is not installed")
        }
        let existing = Set(NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).map(\.processIdentifier))
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        configuration.createsNewApplicationInstance = true
        configuration.arguments = ["-ApplePersistenceIgnoreState", "YES"]
        let start = ContinuousClock.now
        let running: NSRunningApplication
        if code {
            let profile = root.appendingPathComponent("profile")
            let user = profile.appendingPathComponent("User")
            try FileManager.default.createDirectory(at: user, withIntermediateDirectories: true)
            let settings = #"{"editor.accessibilitySupport":"on","workbench.startupEditor":"none","telemetry.telemetryLevel":"off","update.mode":"none","window.restoreWindows":"none","files.hotExit":"off"}"#
            try Data(settings.utf8).write(to: user.appendingPathComponent("settings.json"))
            configuration.arguments = ["--user-data-dir=\(profile.path)", "--extensions-dir=\(root.path)/extensions",
                                       "--force-renderer-accessibility", "--disable-extensions", "--skip-welcome",
                                       "--skip-release-notes", "--new-window", file.path]
            running = try await NSWorkspace.shared.openApplication(at: appURL, configuration: configuration)
        } else if browser {
            configuration.arguments = ["--user-data-dir=\(root.path)/profile", "--app=\(file.absoluteString)",
                                       "--no-first-run", "--no-default-browser-check", "--disable-background-networking",
                                       "--force-renderer-accessibility"]
            running = try await NSWorkspace.shared.openApplication(at: appURL, configuration: configuration)
        } else {
            running = try await NSWorkspace.shared.open([file], withApplicationAt: appURL, configuration: configuration)
        }
        guard !existing.contains(running.processIdentifier) else {
            // The pid belongs to a user-owned process: touch nothing, not even to close the window.
            throw XCTSkip("REALEDITOR \(label) unsupported: Application did not start a separate instance (file \(file.path))")
        }
        let disposable = Disposable(app: running, token: token, ownsProcess: true)
        defer {
            if code {
                running.forceTerminate()
                // VS Code can outlive that, so end whatever still runs from this test's own folder.
                let sweep = Process()
                sweep.executableURL = URL(filePath: "/usr/bin/pkill")
                sweep.arguments = ["-KILL", "-f", root.path]
                try? sweep.run()
                sweep.waitUntilExit()
            } else {
                disposable.close()
            }
        }

        let pid = running.processIdentifier
        let ax = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(ax, 0.5)
        let deadline = ContinuousClock.now.advanced(by: .seconds(20))
        var lastNudge = ContinuousClock.now
        var found: (target: ScreenWindowTarget, field: AXUIElement)?
        while found == nil, ContinuousClock.now < deadline {
            let windows = AXQuery.elements(ax, kAXWindowsAttribute).filter {
                AXQuery.string($0, kAXTitleAttribute)?.contains(token) == true
            }
            if windows.count == 1, let window = windows.first, let title = AXQuery.string(window, kAXTitleAttribute),
               let frame = AXQuery.frame(of: window), AXQuery.bool(ax, kAXFrontmostAttribute),
               let focused = AXQuery.element(ax, kAXFocusedWindowAttribute), CFEqual(focused, window),
               let field = AXQuery.element(ax, kAXFocusedUIElementAttribute),
               AXQuery.string(field, kAXRoleAttribute) == (browser && !rich ? kAXTextFieldRole : kAXTextAreaRole),
               !code || AXQuery.string(field, kAXValueAttribute) == original,
               let id = RealPlanLiveTests.windowID(pid: pid, near: frame) {
                found = (ScreenWindowTarget(
                    bundleID: bundleID, processID: pid, windowID: id, connectionGeneration: 1, sessionID: "real-editor",
                    title: title, x: frame.minX, y: frame.minY, width: frame.width, height: frame.height,
                    zIndex: nil, isOnScreen: true, isOnCurrentSpace: true
                ), field)
            } else if lastNudge.duration(to: .now) > .milliseconds(250) {
                running.activate(options: [])
                lastNudge = .now
            }
            if found == nil { try await Task.sleep(for: .milliseconds(5)) }
        }
        let ready = try XCTUnwrap(found, "REALEDITOR \(label) file \(file.path): the new instance never showed a focused text window")
        let session = UUID().uuidString
        let driver: CuaDriverClient?
        if code {
            let config = try XCTUnwrap(CuaDriverConfiguration.discoverWithInstalledApps())
            let client = CuaDriverClient(configuration: config, allowsRestart: true, allowsForegroundInput: true)
            addTeardownBlock { await client.shutdown() }
            let hint = ScreenTargetHint(bundleID: bundleID, processID: pid, windowTitle: ready.target.title)
            let capture = try await client.capture(target: hint, sessionID: session)
            guard capture.target.windowID == ready.target.windowID, capture.target.title.contains(token) else {
                return XCTFail("Lost scratch window")
            }
            driver = client
        } else {
            driver = nil
        }
        let windowMs = Timings.milliseconds(start.duration(to: .now))
        let field = ready.field
        let before = AXQuery.string(field, kAXValueAttribute)
        guard before == (browser ? (rich ? Self.seed : "") : original) else { return XCTFail("Unexpected initial value") }

        let longInput = code && ProcessInfo.processInfo.environment["PERRY_EDITOR_LONG_INPUT"] == "1"
        let insertion = String(repeating: "perry-\(token)", count: longInput ? 5 : 1)
        let lengths = code ? (ProcessInfo.processInfo.environment["PERRY_EDITOR_INPUT_LENGTHS"] ?? "")
            .split(separator: ",").compactMap { Int($0) }.filter { $0 > 0 } : []
        let trials: [Int?] = lengths.isEmpty ? Array(repeating: nil, count: repeats) : lengths.flatMap { Array(repeating: $0, count: repeats) }
        var millisecondsByLength = [Int: [Double]]()
        var nativeByLength = [Int: Int]()
        func clock(_ operation: ComputerAction.Operation) async throws -> (String?, Double) {
            let begin = ContinuousClock.now
            let reply: String?
            if let driver {
                let step = ComputerAction(stepID: UUID().uuidString, operation: operation)
                reply = try await driver.execute(step, sessionID: session).message
            } else {
                reply = try await NativeDocumentInput.perform(operation, target: ready.target)
            }
            return (reply, Timings.milliseconds(begin.duration(to: .now)))
        }

        var expected = rich ? Self.seed : ""
        print("REALEDITOR", label, "window ms", windowMs)
        for (index, length) in trials.enumerated() {
            let i = index + 1
            let chunk = length.map { String(String(repeating: "perry-\(token)-", count: $0 / 18 + 1).prefix($0)) }
                ?? (browser ? (i == repeats ? "end!" : "test\(i)") : insertion)
            let start = ContinuousClock.now
            let text: (String?, Double)
            do {
                text = try await clock(.typeText(text: chunk, target: nil))
            } catch {
                let content = AXQuery.string(field, kAXValueAttribute)
                print("REALEDITOR failed trial", i, "before", expected.utf16.count + original.utf16.count,
                      "actual", content?.utf16.count ?? -1, "sent", chunk.utf16.count)
                throw error
            }
            expected += chunk
            if longInput || length != nil {
                while AXQuery.string(field, kAXValueAttribute)?.utf8.elementsEqual((expected + original).utf8) != true {
                    guard start.duration(to: .now) < .seconds(5) else { return XCTFail("Editor did not receive the exact long text") }
                    try await Task.sleep(for: .milliseconds(2))
                }
                let elapsed = Timings.milliseconds(start.duration(to: .now))
                if let length {
                    let native = text.0 == "Verified the inserted text."
                    millisecondsByLength[length, default: []].append(elapsed)
                    nativeByLength[length, default: 0] += native ? 1 : 0
                    print("REALEDITOR", label, "units", length, "ms", elapsed, native ? "native" : "driver")
                } else {
                    print("REALEDITOR", label, "long ms", elapsed, "characters", chunk.count)
                }
            } else {
                print("REALEDITOR", label, "text ms", text.1, text.0 ?? "declined")
                guard text.0 == "Verified the inserted text." else { return XCTFail("Input declined") }
            }
            if !browser {
                let save = try await clock(.hotkey(keys: ["cmd", "s"], target: nil))
                print("REALEDITOR", label, "save ms", save.1, save.0 ?? "declined")
                guard save.0 == "Verified the saved text." else { return XCTFail("Save declined") }
                XCTAssertEqual(try Data(contentsOf: file), Data((expected + original).utf8))
            }
        }
        for length in lengths {
            let sorted = (millisecondsByLength[length] ?? []).sorted()
            guard !sorted.isEmpty else { continue }
            let p95 = sorted[min(sorted.count - 1, Int((Double(sorted.count) * 0.95).rounded(.up)) - 1)]
            print("REALEDITOR", label, "summary units", length, "n", sorted.count, "native", nativeByLength[length] ?? 0,
                  "p50", sorted[sorted.count / 2], "p95", p95, "max", sorted[sorted.count - 1])
        }
        let afterText = AXQuery.string(field, kAXValueAttribute)
        if browser {
            XCTAssertEqual(afterText, expected)
            let prefix = "perry-editor-\(token)|"
            let end = ContinuousClock.now.advanced(by: .seconds(2))
            while ContinuousClock.now < end {
                if let window = AXQuery.element(ax, kAXFocusedWindowAttribute),
                   let title = AXQuery.string(window, kAXTitleAttribute), title.hasPrefix(prefix) {
                    let parts = title.dropFirst(prefix.count).split(separator: "|")
                    XCTAssertGreaterThanOrEqual(Int(parts.first ?? "") ?? 0, repeats)
                    XCTAssertTrue(title.contains("|" + expected))
                    return
                }
                try await Task.sleep(for: .milliseconds(10))
            }
            XCTFail("Page did not acknowledge input")
        } else {
            XCTAssertEqual(afterText, expected + original)
        }
    }
}
