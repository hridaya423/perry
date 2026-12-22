import AppKit
import AVFoundation
import PerryOverlay
import os
import CryptoKit
import XCTest
import PerryBrain
import PerryCore
import PerryGuide
import PerryRuntimes
@testable import Perry

private protocol TortureDriver: Actor {
    func capture(target hint: ScreenTargetHint?, sessionID: String) async throws -> ScreenCapturedWindow
    func execute(_ action: ComputerAction, sessionID: String) async throws -> StepResult
    func insertText(_ text: String, target hint: ScreenTargetHint, sessionID: String) async throws -> ScreenWindowTarget
    func shutdown() async
}

extension CuaDriverClient: TortureDriver {}

private struct TortureFailure: Error, CustomStringConvertible {
    let description: String
}

private struct TortureEnvironment {
    let fixture: URL
    let output: URL
    let repeats: Int

    static func load() throws -> TortureEnvironment {
        let environment = ProcessInfo.processInfo.environment
        guard environment["PERRY_TORTURE"] == "1" else {
            throw XCTSkip("Set PERRY_TORTURE=1 and build scripts/lab/torture-fixture")
        }
        return TortureEnvironment(
            fixture: URL(fileURLWithPath: environment["PERRY_TORTURE_FIXTURE"] ?? "/tmp/PerryTortureFixture.app"),
            output: URL(fileURLWithPath: environment["PERRY_TORTURE_OUT"] ?? "/tmp/perry-torture.jsonl"),
            repeats: Int(environment["PERRY_TORTURE_REPEATS"] ?? "") ?? 5
        )
    }
}

final class Fixture {
    let app: NSRunningApplication
    let logURL: URL
    let hint: ScreenTargetHint

    init(app: NSRunningApplication, logURL: URL, hint: ScreenTargetHint) {
        self.app = app
        self.logURL = logURL
        self.hint = hint
    }

    static func launch(_ url: URL, title: String = "Perry Torture Fixture", activate: Bool = false, settle: Duration = .milliseconds(700)) async throws -> Fixture {
        let logURL = FileManager.default.temporaryDirectory.appendingPathComponent("perry-torture-\(UUID().uuidString).log")
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = activate
        configuration.createsNewApplicationInstance = true
        configuration.arguments = ["-FixtureLog", logURL.path, "-FixtureTitle", title, "-ApplePersistenceIgnoreState", "YES"]
        let app = try await NSWorkspace.shared.openApplication(at: url, configuration: configuration)
        let deadline = Date().addingTimeInterval(10)
        while Date() < deadline {
            if let ready = Self.read(logURL).first(where: { $0.hasPrefix("ready ") })?.split(separator: " "), ready.count == 3 {
                if settle > .zero { try await Task.sleep(for: settle) }
                return Fixture(app: app, logURL: logURL, hint: ScreenTargetHint(
                    bundleID: "dev.perry.torture-fixture",
                    processID: pid_t(ready[1])!,
                    windowID: Int64(ready[2])!
                ))
            }
            try await Task.sleep(for: .milliseconds(50))
        }
        app.forceTerminate()
        throw TortureFailure(description: "fixture never became ready")
    }

    static func read(_ url: URL) -> [String] {
        ((try? String(contentsOf: url, encoding: .utf8)) ?? "").split(separator: "\n").map(String.init)
    }

    var lines: [String] { Self.read(logURL).filter { !$0.hasPrefix("ready ") } }

    func lines(_ prefix: String) -> [String] { lines.filter { $0.hasPrefix(prefix + " ") || $0 == prefix } }

    func last(_ prefix: String) -> String? {
        lines(prefix).last.map { String($0.dropFirst(prefix.count + 1)) }
    }

    func decodedLast(_ prefix: String) -> String? {
        last(prefix).flatMap { Data(base64Encoded: $0) }.flatMap { String(data: $0, encoding: .utf8) }
    }

    func wait(for prefix: String, timeout: TimeInterval = 4) async -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if !lines(prefix).isEmpty { return true }
            try? await Task.sleep(for: .milliseconds(50))
        }
        return false
    }

    func settle(_ seconds: Double = 0.8) async {
        try? await Task.sleep(for: .seconds(seconds))
    }

    func quit() {
        app.forceTerminate()
        try? FileManager.default.removeItem(at: logURL)
    }
}

private struct Outcome {
    var pass: Bool
    var detail: String
}

private final class TortureRun {
    let driver: any TortureDriver
    let fixture: Fixture
    let session = "torture-\(UUID().uuidString.prefix(8))"
    var capture: ScreenCapturedWindow?
    var actionMilliseconds: [Double] = []
    var captureMilliseconds: [Double] = []

    init(driver: any TortureDriver, fixture: Fixture) {
        self.driver = driver
        self.fixture = fixture
    }

    @discardableResult
    func read() async throws -> ScreenCapturedWindow {
        let started = Date()
        let window = try await driver.capture(target: fixture.hint, sessionID: session)
        captureMilliseconds.append(Date().timeIntervalSince(started) * 1000)
        capture = window
        return window
    }

    var elements: [AXElement] { capture?.accessibilitySnapshotModel?.elements ?? [] }

    func element(_ label: String, role: AXElement.Role? = nil, index: Int = 0) throws -> AXElement {
        if role == nil, index == 0, !elements.contains(where: { $0.label == label }),
           let ref = capture?.elementDetails.first(where: { $0.value.value == label })?.key,
           let element = elements.first(where: { $0.stableID == ref }) {
            return element
        }
        let matches = elements
            .filter { ($0.label == label || $0.value == label) && (role == nil || $0.role == role) }
            .sorted { $0.frame.y == $1.frame.y ? $0.frame.x < $1.frame.x : $0.frame.y < $1.frame.y }
        guard matches.indices.contains(index) else {
            let seen = elements.map { "\($0.role.rawValue):\($0.label ?? $0.value ?? "-")" }.joined(separator: ", ")
            throw TortureFailure(description: "no \(label) #\(index) in snapshot: \(seen)")
        }
        return matches[index]
    }

    func target(_ element: AXElement) -> ComputerTarget {
        .element(id: element.stableID, label: nil, point: nil)
    }

    func act(_ operation: ComputerAction.Operation) async throws {
        let started = Date()
        defer { actionMilliseconds.append(Date().timeIntervalSince(started) * 1000) }
        _ = try await driver.execute(ComputerAction(stepID: "torture", operation: operation), sessionID: session)
    }

    func click(_ label: String, role: AXElement.Role? = nil, index: Int = 0) async throws {
        try await act(.click(target(try element(label, role: role, index: index))))
    }

    func type(_ text: String, into label: String) async throws {
        try await act(.typeText(text: text, target: target(try element(label))))
    }

    func scale() throws -> Double {
        guard let capture, let source = CGImageSourceCreateWithData(capture.screenshotData as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            throw TortureFailure(description: "capture had no screenshot")
        }
        return Double(image.width) / 900
    }

    func titleBar() throws -> Double {
        guard let capture, let source = CGImageSourceCreateWithData(capture.screenshotData as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            throw TortureFailure(description: "capture had no screenshot")
        }
        return Double(image.height) / (try scale()) - 720
    }

    func pixels(_ x: Double, _ y: Double) throws -> ComputerCoordinates {
        let scale = try scale()
        return ComputerCoordinates(x: x * scale, y: (y + (try titleBar())) * scale)
    }
}

final class DriverTortureLiveTests: XCTestCase {
    private var environment: TortureEnvironment!

    override func setUp() async throws {
        environment = try TortureEnvironment.load()
    }

    private func makeDriver(foreground: Bool = false) throws -> any TortureDriver {
        let cuaConfiguration = try XCTUnwrap(CuaDriverConfiguration.discoverWithInstalledApps(), "the bundled cua-driver is missing")
        return CuaDriverClient(configuration: cuaConfiguration, allowsRestart: true, allowsForegroundInput: foreground)
    }

    private static func observeUser() -> String {
        let cursor = CGEvent(source: nil)?.location ?? .zero
        let front = NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "none"
        return "\(Int(cursor.x)),\(Int(cursor.y)) \(front)"
    }

    private func record(_ scenario: String, rep: Int, outcome: Outcome, run: TortureRun?, error: Error?, userDisturbed: Bool, total: Double) {
        let row: [String: Any] = [
            "driver": "cua",
            "scenario": scenario,
            "rep": rep,
            "pass": outcome.pass,
            "detail": outcome.detail,
            "error": error.map { String(describing: $0) } ?? NSNull(),
            "user_disturbed": userDisturbed,
            "action_ms": run?.actionMilliseconds ?? [],
            "capture_ms": run?.captureMilliseconds ?? [],
            "total_ms": total,
            "log": run?.fixture.lines ?? [],
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: row), let line = String(data: data, encoding: .utf8) else { return }
        let url = environment.output
        if let handle = try? FileHandle(forWritingTo: url) {
            handle.seekToEndOfFile()
            handle.write(Data((line + "\n").utf8))
            try? handle.close()
        } else {
            try? Data((line + "\n").utf8).write(to: url)
        }
    }

    private func scenario(
        _ name: String,
        repeats: Int? = nil,
        foreground: Bool = false,
        _ body: (TortureRun) async throws -> Outcome
    ) async throws {
        var failures: [String] = []
        for rep in 0..<(repeats ?? environment.repeats) {
            let fixture = try await Fixture.launch(environment.fixture)
            let driver = try makeDriver(foreground: foreground)
            let run = TortureRun(driver: driver, fixture: fixture)
            let before = Self.observeUser()
            let started = Date()
            var outcome = Outcome(pass: false, detail: "")
            var thrown: Error?
            do {
                outcome = try await body(run)
            } catch {
                thrown = error
                outcome = Outcome(pass: false, detail: "threw")
            }
            let total = Date().timeIntervalSince(started) * 1000
            let disturbed = !foreground && Self.observeUser() != before
            if disturbed {
                outcome.pass = false
                outcome.detail += " user disturbed: \(before) -> \(Self.observeUser())"
            }
            record(name, rep: rep, outcome: outcome, run: run, error: thrown, userDisturbed: disturbed, total: total)
            if !outcome.pass {
                failures.append("rep \(rep): \(outcome.detail) \(thrown.map { String(describing: $0) } ?? "") log=\(fixture.lines)")
            }
            await driver.shutdown()
            fixture.quit()
        }
        XCTAssertTrue(failures.isEmpty, "cua \(name):\n" + failures.joined(separator: "\n"))
    }

    private func realApp(_ name: String, _ body: (any TortureDriver, String) async throws -> Outcome) async throws {
        var failures: [String] = []
        for rep in 0..<max(1, environment.repeats) {
            let driver = try makeDriver()
            let session = "torture-real-\(UUID().uuidString.prefix(8))"
            let before = Self.observeUser()
            let started = Date()
            var outcome = Outcome(pass: false, detail: "")
            var thrown: Error?
            do {
                outcome = try await body(driver, session)
            } catch {
                thrown = error
                outcome = Outcome(pass: false, detail: "threw")
            }
            let disturbed = Self.observeUser() != before
            if disturbed { outcome.pass = false }
            record(name, rep: rep, outcome: outcome, run: nil, error: thrown, userDisturbed: disturbed, total: Date().timeIntervalSince(started) * 1000)
            if !outcome.pass { failures.append("rep \(rep): \(outcome.detail) \(thrown.map { String(describing: $0) } ?? "")") }
            await driver.shutdown()
        }
        XCTAssertTrue(failures.isEmpty, "cua \(name):\n" + failures.joined(separator: "\n"))
    }

    private static func element(in window: ScreenCapturedWindow, matching labels: [String]) -> AXElement? {
        let elements = window.accessibilitySnapshotModel?.elements ?? []
        for wanted in labels {
            if let match = elements.first(where: { $0.role == .button && ($0.label ?? "").caseInsensitiveCompare(wanted) == .orderedSame }) {
                return match
            }
        }
        return nil
    }

    func testCalculatorComputesWithoutDoubledPresses() async throws {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = false
        let calculatorURL = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.calculator"))
        let calculator = try await NSWorkspace.shared.openApplication(at: calculatorURL, configuration: configuration)
        try await Task.sleep(for: .seconds(1.5))
        defer { calculator.terminate() }
        try await realApp("calculator") { driver, session in
            let hint = ScreenTargetHint(bundleID: "com.apple.calculator")
            var window = try await driver.capture(target: hint, sessionID: session)
            let keys: [[String]] = [["All Clear", "Clear", "AC"], ["1"], ["2"], ["Multiply", "×", "multiply"], ["3"], ["4"], ["Equals", "=", "equals"]]
            var timings: [Int] = []
            for labels in keys {
                guard let button = Self.element(in: window, matching: labels) else {
                    if labels.first == "All Clear" { continue }
                    let seen = (window.accessibilitySnapshotModel?.elements ?? []).compactMap(\.label).joined(separator: ",")
                    return Outcome(pass: false, detail: "no \(labels) in \(seen)")
                }
                let started = Date()
                _ = try await driver.execute(ComputerAction(stepID: "calc", operation: .click(.element(id: button.stableID, label: nil, point: nil))), sessionID: session)
                timings.append(Int(Date().timeIntervalSince(started) * 1000))
                try await Task.sleep(for: .milliseconds(250))
                window = try await driver.capture(target: hint, sessionID: session)
            }
            let shown = window.accessibilitySnapshot ?? ""
            let lines = shown.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }
            let numbers = { (line: String) in line.split { !$0.isNumber }.map(String.init) }
            let display = lines.filter { numbers($0).contains("408") || $0.contains("×") }
            let pass = lines.contains { numbers($0).contains("408") } && !lines.contains { numbers($0).contains("1122") }
            return Outcome(pass: pass, detail: "display=\(display.prefix(4)) click_ms=\(timings)")
        }
    }

    func testTextEditDocumentGetsTheExactTextAndSaves() async throws {
        let text = "Perry wrote this: ünïcødé ✓ 👋\nSecond line\twith a tab"
        try await realApp("textedit") { driver, session in
            let file = FileManager.default.temporaryDirectory.appendingPathComponent("perry-torture-\(UUID().uuidString.prefix(8)).txt")
            try Data().write(to: file)
            defer { try? FileManager.default.removeItem(at: file) }
            let configuration = NSWorkspace.OpenConfiguration()
            configuration.activates = false
            let textEdit = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.TextEdit"))
            configuration.createsNewApplicationInstance = true
            configuration.arguments = ["-ApplePersistenceIgnoreState", "YES"]
            let existing = Set(NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.TextEdit").map(\.processIdentifier))
            let launch = ContinuousClock.now
            let running = try await NSWorkspace.shared.open([file], withApplicationAt: textEdit, configuration: configuration)
            guard !existing.contains(running.processIdentifier) else { throw TortureFailure(description: "TextEdit instance not isolated") }
            defer { running.terminate() }
            let app = AXUIElementCreateApplication(running.processIdentifier)
            let deadline = launch.advanced(by: .seconds(8))
            while !AXQuery.elements(app, kAXWindowsAttribute).contains(where: {
                AXQuery.string($0, kAXTitleAttribute) == file.lastPathComponent
            }) {
                guard ContinuousClock.now < deadline else { throw TortureFailure(description: "Missing disposable TextEdit window") }
                try await Task.sleep(for: .milliseconds(10))
            }
            let ready = ContinuousClock.now
            let hint = ScreenTargetHint(bundleID: "com.apple.TextEdit", processID: running.processIdentifier, windowTitle: file.lastPathComponent)
            let capture = try await driver.capture(target: hint, sessionID: session)
            guard capture.target.title == file.lastPathComponent, capture.target.processID == running.processIdentifier else {
                throw TortureFailure(description: "Refusing to type outside disposable document")
            }
            let started = ContinuousClock.now
            let delivery = try await driver.execute(ComputerAction(stepID: "type", operation: .typeText(text: text, target: nil)), sessionID: session)
            let typed = started.duration(to: .now)
            let save = try await driver.execute(ComputerAction(stepID: "save", operation: .hotkey(keys: ["cmd", "s"], target: nil)), sessionID: session)
            if NativeDocumentInput.enabled {
                XCTAssertEqual(delivery.message, "Verified the inserted text.")
                XCTAssertEqual(save.message, "Verified the saved text.")
            }
            var saved = Data()
            let saveDeadline = ContinuousClock.now.advanced(by: .seconds(4))
            while ContinuousClock.now < saveDeadline {
                saved = (try? Data(contentsOf: file)) ?? Data()
                if saved == Data(text.utf8) { break }
                try await Task.sleep(for: .milliseconds(5))
            }
            print("TEXTEDIT", launch.duration(to: ready), ready.duration(to: started), typed, started.duration(to: .now))
            _ = try? await driver.execute(ComputerAction(stepID: "close", operation: .hotkey(keys: ["cmd", "w"], target: nil)), sessionID: session)
            return Outcome(pass: saved == Data(text.utf8), detail: "type=\(typed) saved_bytes=\(saved.count)")
        }
    }

    func testTextEditRepeatedSavesPreserveSibling() async throws {
        try await repeatedSaves(foreground: true)
    }

    func testTextEditRepeatedBackgroundSavesPreserveSibling() async throws {
        try await repeatedSaves(foreground: false)
    }

    private func repeatedSaves(foreground: Bool) async throws {
        try XCTSkipUnless(NativeDocumentInput.enabled)
        let previous = Self.observeUser()
        let directory = try makeTemporaryDirectory()
        let files = (0..<2).map { _ in directory.appendingPathComponent("perry-\(UUID().uuidString.prefix(8)).txt") }
        for file in files { try Data().write(to: file) }
        let bundle = "com.apple.TextEdit"
        let url = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle))
        let existing = Set(NSRunningApplication.runningApplications(withBundleIdentifier: bundle).map(\.processIdentifier))
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = foreground
        configuration.createsNewApplicationInstance = true
        configuration.arguments = ["-ApplePersistenceIgnoreState", "YES"]
        let process = try await NSWorkspace.shared.open(files, withApplicationAt: url, configuration: configuration)
        guard !existing.contains(process.processIdentifier) else { return XCTFail("TextEdit instance not isolated") }
        defer { process.terminate() }
        let app = AXUIElementCreateApplication(process.processIdentifier)
        let deadline = ContinuousClock.now.advanced(by: .seconds(5))
        while AXQuery.elements(app, kAXWindowsAttribute).count != 2 || AXQuery.bool(app, kAXFrontmostAttribute) != foreground {
            guard ContinuousClock.now < deadline else { return XCTFail("Expected two disposable windows") }
            try await Task.sleep(for: .milliseconds(10))
        }
        let window = try XCTUnwrap(AXQuery.element(app, kAXFocusedWindowAttribute))
        let title = try XCTUnwrap(AXQuery.string(window, kAXTitleAttribute))
        let file = try XCTUnwrap(files.first { $0.lastPathComponent == title })
        let sibling = try XCTUnwrap(files.first { $0 != file })
        let session = UUID().uuidString
        let driver = try makeDriver(foreground: foreground)
        addTeardownBlock { await driver.shutdown() }
        let hint = ScreenTargetHint(bundleID: bundle, processID: process.processIdentifier, windowTitle: title)
        let capture = try await driver.capture(target: hint, sessionID: session)
        XCTAssertEqual(capture.target.title, title)
        let siblingCapture = try await driver.capture(target: ScreenTargetHint(bundleID: bundle, processID: process.processIdentifier,
                                                                             windowTitle: sibling.lastPathComponent), sessionID: UUID().uuidString)
        let refused = try await NativeDocumentInput.perform(.typeText(text: "wrong", target: nil), target: siblingCapture.target)
        XCTAssertNil(refused)
        let cancelled = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await NativeDocumentInput.perform(.typeText(text: "cancelled", target: nil), target: capture.target)
        }
        do {
            _ = try await cancelled.value
            XCTFail("Cancelled input should stop before posting")
        } catch is CancellationError {}
        var expected = ""
        for index in 0..<environment.repeats {
            let text = "Round \(index): ünïcødé ✓ 👋\nSecond line\twith a tab"
            expected += text
            let start = ContinuousClock.now
            let type = try await driver.execute(ComputerAction(stepID: "type", operation: .typeText(text: text, target: nil)), sessionID: session)
            let typed = ContinuousClock.now
            let save = try await driver.execute(ComputerAction(stepID: "save", operation: .hotkey(keys: ["cmd", "s"], target: nil)), sessionID: session)
            let end = ContinuousClock.now
            XCTAssertEqual(type.message, "Verified the inserted text.")
            XCTAssertEqual(save.message, "Verified the saved text.")
            print(foreground ? "REUSED" : "BACKGROUND", index, start.duration(to: typed),
                  typed.duration(to: end), start.duration(to: end))
            XCTAssertEqual(try Data(contentsOf: file), Data(expected.utf8))
            XCTAssertEqual(try Data(contentsOf: sibling), Data())
            if !foreground { XCTAssertEqual(Self.observeUser(), previous) }
        }
    }

    func testPressableButtonLandsOnce() async throws {
        try await scenario("press-works") { run in
            try await run.read()
            try await run.click("Works", role: .button)
            await run.fixture.settle()
            let lines = run.fixture.lines("works")
            return Outcome(pass: lines.count == 1, detail: "\(lines)")
        }
    }

    func testButtonThatIgnoresTheAccessibilityPressLandsOnce() async throws {
        try await scenario("lying-button") { run in
            try await run.read()
            try await run.click("Inert", role: .button)
            await run.fixture.settle(1.2)
            let lines = run.fixture.lines("inert")
            return Outcome(pass: lines.count == 1, detail: "\(lines)")
        }
    }

    func testConsequentialButtonThatIgnoresThePressIsNeverDoubled() async throws {
        try await scenario("lying-send") { run in
            try await run.read()
            try await run.click("Send", role: .button)
            await run.fixture.settle(1.2)
            let lines = run.fixture.lines("send")
            return Outcome(pass: lines.count <= 1, detail: lines.isEmpty ? "not landed" : "\(lines)")
        }
    }

    func testUnlabelledIconButtonIsNeverDoubled() async throws {
        try await scenario("lying-icon") { run in
            try await run.read()
            let icon = try XCTUnwrap(run.elements.first { $0.role == .button && ($0.label ?? "").isEmpty && $0.frame.width < 60 }, "no icon button")
            try await run.act(.click(run.target(icon)))
            await run.fixture.settle(1.2)
            let lines = run.fixture.lines("icon")
            return Outcome(pass: lines.count <= 1, detail: lines.isEmpty ? "not landed" : "\(lines)")
        }
    }

    func testIdenticalTwinButtonsHitTheChosenRow() async throws {
        try await scenario("twin-delete") { run in
            try await run.read()
            try await run.click("Delete", role: .button, index: 2)
            await run.fixture.settle()
            let lines = run.fixture.lines("delete")
            return Outcome(pass: lines.count == 1 && lines[0].hasPrefix("delete 3 "), detail: "\(lines)")
        }
    }

    func testRefFromBeforeTheListChangedNeverHitsAnotherRow() async throws {
        try await scenario("stale-twin") { run in
            try await run.read()
            let third = try run.element("Delete", role: .button, index: 2)
            try await run.click("Delete", role: .button, index: 0)
            await run.fixture.settle()
            var refused = false
            do {
                try await run.act(.click(run.target(third)))
            } catch {
                refused = true
            }
            await run.fixture.settle()
            let lines = run.fixture.lines("delete").map { $0.split(separator: " ").prefix(2).joined(separator: " ") }
            let pass = lines == ["delete 1", "delete 3"] || (refused && lines == ["delete 1"])
            return Outcome(pass: pass, detail: "\(lines) refused=\(refused)")
        }
    }

    func testUnicodeTextLandsExactly() async throws {
        let text = "Héllo wörld — 日本語 👩‍👩‍👧 e\u{301} ñ"
        try await scenario("type-unicode") { run in
            try await run.read()
            try await run.type(text, into: "Name")
            await run.fixture.settle()
            let value = run.fixture.decodedLast("name")
            return Outcome(pass: value == text, detail: "got \(value.map { String($0.prefix(80)) } ?? "nil")")
        }
    }

    func testLongTextLandsExactly() async throws {
        let text = (0..<40).map { "Line \($0): the quick brown fox jumps over the lazy dog, ünïcödé ✓." }.joined(separator: " ")
        try await scenario("type-long") { run in
            try await run.read()
            try await run.type(text, into: "Name")
            await run.fixture.settle(1.5)
            let value = run.fixture.decodedLast("name") ?? ""
            return Outcome(pass: value == text, detail: "len \(value.count)/\(text.count)")
        }
    }

    func testTextThatLooksLikeFlagsIsTypedLiterally() async throws {
        let text = "--session evil -- --headed -i"
        try await scenario("type-flags") { run in
            try await run.read()
            try await run.type(text, into: "Name")
            await run.fixture.settle()
            let value = run.fixture.decodedLast("name")
            return Outcome(pass: value == text, detail: "got \(value ?? "nil")")
        }
    }

    func testPasswordLandsWithoutTheCommandLine() async throws {
        let secret = "hunter2-Ünï-\(UUID().uuidString.prefix(6))"
        try await scenario("type-password") { run in
            try await run.read()
            let field = try run.element("Password")
            let watcher = Task.detached { () -> Bool in
                let deadline = Date().addingTimeInterval(6)
                while Date() < deadline, !Task.isCancelled {
                    let listing = Process()
                    let pipe = Pipe()
                    listing.executableURL = URL(fileURLWithPath: "/bin/ps")
                    listing.arguments = ["-axww", "-o", "command="]
                    listing.standardOutput = pipe
                    try? listing.run()
                    let output = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
                    listing.waitUntilExit()
                    if output.contains(secret) { return true }
                }
                return false
            }
            try await run.act(.typeText(text: secret, target: run.target(field)))
            await run.fixture.settle()
            watcher.cancel()
            let leaked = await watcher.value
            let expected = SHA256.hash(data: Data(secret.utf8)).map { String(format: "%02x", $0) }.joined()
            let landed = run.fixture.last("password")?.hasPrefix(expected) == true
            return Outcome(pass: landed && !leaked, detail: "landed=\(landed) leakedOnArgv=\(leaked)")
        }
    }

    func testMultilineTextLandsExactly() async throws {
        let text = "line one\nline two\n\tindented 👋"
        try await scenario("type-multiline") { run in
            try await run.read()
            try await run.type(text, into: "Notes")
            await run.fixture.settle()
            let value = run.fixture.decodedLast("notes")
            return Outcome(pass: value == text, detail: "got \(value.map { $0.debugDescription } ?? "nil")")
        }
    }

    func testDictationInsertGoesIntoTheFocusedField() async throws {
        try await scenario("insert-focused") { run in
            try await run.read()
            try await run.type("a", into: "Name")
            await run.fixture.settle(0.4)
            _ = try await run.driver.insertText(" dictated", target: run.fixture.hint, sessionID: run.session)
            await run.fixture.settle()
            let value = run.fixture.decodedLast("name")
            return Outcome(pass: value == "a dictated", detail: "got \(value ?? "nil")")
        }
    }

    func testCheckboxTogglesExactlyOnce() async throws {
        try await scenario("checkbox") { run in
            try await run.read()
            try await run.click("Dark Mode")
            await run.fixture.settle(1.2)
            let lines = run.fixture.lines("checkbox")
            return Outcome(pass: lines.count == 1 && lines[0].hasPrefix("checkbox on"), detail: "\(lines)")
        }
    }

    func testPopupValueIsChosenWithoutAMenuLeftOpen() async throws {
        try await scenario("popup-set") { run in
            try await run.read()
            let popup = try XCTUnwrap(run.elements.first { $0.label == "Size" || $0.value == "Small" }, "no popup")
            try await run.act(.setValue(value: "Large", target: run.target(popup)))
            await run.fixture.settle()
            let lines = run.fixture.lines("popup")
            return Outcome(pass: lines.last?.hasPrefix("popup Large") == true, detail: "\(lines)")
        }
    }

    func testPopupChosenByClickingTheMenuItem() async throws {
        try await scenario("popup-click") { run in
            try await run.read()
            let popup = try XCTUnwrap(run.elements.first { $0.label == "Size" || $0.value == "Small" }, "no popup")
            try await run.act(.click(run.target(popup)))
            await run.fixture.settle(0.6)
            try await run.read()
            try await run.click("Large")
            await run.fixture.settle()
            let lines = run.fixture.lines("popup")
            return Outcome(pass: lines.last?.hasPrefix("popup Large") == true, detail: "\(lines)")
        }
    }

    func testCanvasPointClickLandsInTheBackground() async throws {
        try await scenario("canvas-click") { run in
            try await run.read()
            try await run.act(.click(.point(try run.pixels(220, 400))))
            _ = await run.fixture.wait(for: "canvas-click")
            let parts = (run.fixture.lines("canvas-click").first ?? "").split(separator: " ").compactMap { Double($0) }
            let pass = parts.count == 3 && abs(parts[0] - 200) <= 6 && abs(parts[1] - 100) <= 6 && run.fixture.lines("canvas-click").count == 1
            return Outcome(pass: pass, detail: "\(run.fixture.lines("canvas-click"))")
        }
    }

    func testCanvasPointClickLandsInTheForegroundScope() async throws {
        try await scenario("canvas-click-fg", foreground: true) { run in
            try await run.read()
            try await run.act(.click(.point(try run.pixels(220, 400))))
            _ = await run.fixture.wait(for: "canvas-click")
            let lines = run.fixture.lines("canvas-click")
            let parts = (lines.first ?? "").split(separator: " ").compactMap { Double($0) }
            let pass = lines.count == 1 && parts.count == 3 && abs(parts[0] - 200) <= 6 && abs(parts[1] - 100) <= 6
            return Outcome(pass: pass, detail: "\(lines)")
        }
    }

    func testCanvasDragLandsInTheForegroundScope() async throws {
        try await scenario("canvas-drag-fg", foreground: true) { run in
            try await run.read()
            try await run.act(.drag(from: try run.pixels(60, 330), to: try run.pixels(360, 470), durationMilliseconds: 300, steps: 12))
            _ = await run.fixture.wait(for: "canvas-drag")
            let parts = (run.fixture.lines("canvas-drag").first ?? "").split(separator: " ").compactMap { Double($0) }
            let pass = parts.count == 4 && abs(parts[0] - 40) <= 6 && abs(parts[1] - 30) <= 6 && abs(parts[2] - 340) <= 6 && abs(parts[3] - 170) <= 6
            return Outcome(pass: pass, detail: "\(run.fixture.lines("canvas"))")
        }
    }

    func testCanvasDoubleClickLandsAsOneDoubleClick() async throws {
        try await scenario("canvas-double") { run in
            try await run.read()
            try await run.act(.doubleClick(.point(try run.pixels(120, 350))))
            await run.fixture.settle()
            let lines = run.fixture.lines("canvas-click")
            return Outcome(pass: lines.last?.hasSuffix(" 2") == true, detail: "\(lines)")
        }
    }

    func testCanvasDragLandsInTheBackground() async throws {
        try await scenario("canvas-drag") { run in
            try await run.read()
            try await run.act(.drag(from: try run.pixels(60, 330), to: try run.pixels(360, 470), durationMilliseconds: 300, steps: 12))
            _ = await run.fixture.wait(for: "canvas-drag")
            let parts = (run.fixture.lines("canvas-drag").first ?? "").split(separator: " ").compactMap { Double($0) }
            let pass = parts.count == 4 && abs(parts[0] - 40) <= 6 && abs(parts[1] - 30) <= 6 && abs(parts[2] - 340) <= 6 && abs(parts[3] - 170) <= 6
            return Outcome(pass: pass, detail: "\(run.fixture.lines("canvas"))")
        }
    }

    func testBusyAppIsNotClickedTwiceAndRecovers() async throws {
        try await scenario("busy-app") { run in
            try await run.read()
            var slowError: Error?
            do {
                try await run.click("Slow", role: .button)
            } catch {
                slowError = error
            }
            _ = await run.fixture.wait(for: "slow done", timeout: 8)
            try await run.read()
            try await run.click("Works", role: .button)
            await run.fixture.settle(1.5)
            let slow = run.fixture.lines("slow begin").count
            let works = run.fixture.lines("works").count
            return Outcome(pass: slow == 1 && works == 1, detail: "slow=\(slow) works=\(works) slowError=\(slowError.map { String(describing: $0) } ?? "none")")
        }
    }

    func testDelayedRelabelIsNotTreatedAsNoEffect() async throws {
        try await scenario("delayed-relabel") { run in
            try await run.read()
            try await run.click("Later", role: .button)
            await run.fixture.settle(2)
            let lines = run.fixture.lines("later")
            return Outcome(pass: lines.count == 1, detail: "\(lines)")
        }
    }

    func testSheetButtonIsReachedAfterItOpens() async throws {
        try await scenario("sheet") { run in
            try await run.read()
            try await run.click("Open Sheet", role: .button)
            await run.fixture.settle(0.8)
            try await run.read()
            try await run.click("Continue", role: .button)
            await run.fixture.settle()
            let opened = run.fixture.lines("sheet open").count
            let closed = run.fixture.lines("sheet continue").count
            return Outcome(pass: opened == 1 && closed == 1, detail: "\(run.fixture.lines("sheet"))")
        }
    }

    func testTableRowIsSelected() async throws {
        try await scenario("table-select") { run in
            try await run.read()
            try await run.click("Item 3")
            await run.fixture.settle()
            let lines = run.fixture.lines("select")
            return Outcome(pass: lines.last?.hasPrefix("select 3") == true, detail: "\(lines)")
        }
    }

    func testTableRowOffScreenIsReachedAfterScrolling() async throws {
        try await scenario("table-scroll") { run in
            try await run.read()
            let anchor = try run.element("Item 2")
            try await run.act(.scroll(direction: .down, amount: 15, by: nil, target: run.target(anchor)))
            await run.fixture.settle(0.6)
            try await run.read()
            let visible = run.elements.compactMap { element -> Int? in
                guard let text = element.label ?? element.value ?? run.capture?.elementDetails[element.stableID]?.value, text.hasPrefix("Item ") else { return nil }
                return Int(text.dropFirst(5))
            }
            let deepest = visible.max() ?? 0
            guard deepest >= 20 else { return Outcome(pass: false, detail: "scroll did not move: max visible Item \(deepest)") }
            try await run.click("Item \(deepest - 1)")
            await run.fixture.settle()
            let lines = run.fixture.lines("select")
            return Outcome(pass: lines.last?.hasPrefix("select \(deepest - 1)") == true, detail: "target Item \(deepest - 1) \(lines)")
        }
    }

    func testWebInputTakesText() async throws {
        let text = "héllo web ✓"
        try await scenario("web-type") { run in
            let deadline = ContinuousClock.now.advanced(by: .seconds(4))
            repeat {
                try await run.read()
                if (try? run.element("Search", role: .textField)) != nil { break }
                try await Task.sleep(for: .milliseconds(50))
            } while ContinuousClock.now < deadline
            let search = try run.element("Search", role: .textField)
            try await run.act(.typeText(text: text, target: run.target(search)))
            await run.fixture.settle()
            let value = run.fixture.decodedLast("web-input")
            return Outcome(pass: value == text, detail: "got \(value ?? "nil")")
        }
    }

    func testWebButtonAndLinkLandOnce() async throws {
        try await scenario("web-click") { run in
            try await run.read()
            try await run.click("Go", role: .button)
            await run.fixture.settle(0.6)
            try await run.click("More results")
            await run.fixture.settle()
            let go = run.fixture.lines("web-go").count
            let link = run.fixture.lines("web-link").count
            return Outcome(pass: go == 1 && link == 1, detail: "go=\(go) link=\(link)")
        }
    }

    func testSelectAllThenTypeReplacesTheText() async throws {
        try await scenario("hotkey-replace") { run in
            try await run.read()
            try await run.type("old text", into: "Name")
            await run.fixture.settle(0.4)
            try await run.act(.hotkey(keys: ["cmd", "a"], target: run.target(try run.element("Name"))))
            await run.fixture.settle(0.3)
            try await run.act(.typeText(text: "new", target: nil))
            await run.fixture.settle()
            let value = run.fixture.decodedLast("name")
            return Outcome(pass: value == "new", detail: "got \(value ?? "nil")")
        }
    }

    func testRepeatedClicksAreCountedExactly() async throws {
        try await scenario("burst-20", repeats: max(1, environment.repeats / 2)) { run in
            try await run.read()
            for _ in 0..<20 {
                try await run.click("Works", role: .button)
            }
            await run.fixture.settle()
            let count = run.fixture.lines("works").count
            return Outcome(pass: count == 20, detail: "works=\(count)")
        }
    }

    func testRepeatedCaptures() async throws {
        try await scenario("capture-20", repeats: max(1, environment.repeats / 2)) { run in
            for _ in 0..<20 {
                try await run.read()
            }
            let count = run.elements.count
            return Outcome(pass: count > 10, detail: "elements=\(count)")
        }
    }

    func testTargetAppQuittingFailsFast() async throws {
        try await scenario("app-quit") { run in
            try await run.read()
            run.fixture.app.forceTerminate()
            try await Task.sleep(for: .milliseconds(500))
            let started = Date()
            var failure: Error?
            do {
                try await run.click("Works", role: .button)
            } catch {
                failure = error
            }
            let seconds = Date().timeIntervalSince(started)
            return Outcome(pass: failure != nil && seconds < 4, detail: "\(String(format: "%.2f", seconds)) s \(failure.map { String(describing: $0) } ?? "no error")")
        }
    }

    func testParallelWorkersEachLandExactly() async throws {
        let fixtures = try await withThrowingTaskGroup(of: Fixture.self) { group in
            for index in 0..<3 {
                group.addTask { try await Fixture.launch(self.environment.fixture, title: "Perry Torture Fixture \(index)") }
            }
            return try await group.reduce(into: []) { $0.append($1) }
        }
        defer { fixtures.forEach { $0.quit() } }
        let before = Self.observeUser()
        let started = Date()
        let results = try await withThrowingTaskGroup(of: (Int, String?).self) { group in
            for fixture in fixtures {
                let driver = try makeDriver()
                group.addTask {
                    let run = TortureRun(driver: driver, fixture: fixture)
                    var problem: String?
                    do {
                        try await run.read()
                        for _ in 0..<10 {
                            try await run.click("Works", role: .button)
                        }
                        try await run.type("parallel", into: "Name")
                    } catch {
                        problem = String(describing: error)
                    }
                    await fixture.settle()
                    await driver.shutdown()
                    return (fixture.lines("works").count, problem ?? (fixture.decodedLast("name") == "parallel" ? nil : "name=\(fixture.decodedLast("name") ?? "nil")"))
                }
            }
            return try await group.reduce(into: []) { $0.append($1) }
        }
        let total = Date().timeIntervalSince(started) * 1000
        let pass = results.allSatisfy { $0.0 == 10 && $0.1 == nil } && Self.observeUser() == before
        record("parallel-3", rep: 0, outcome: Outcome(pass: pass, detail: "\(results)"), run: nil, error: nil, userDisturbed: Self.observeUser() != before, total: total)
        XCTAssertTrue(pass, "cua parallel: \(results)")
    }
}

@MainActor
final class VerifiedPlanLiveTests: XCTestCase {
    private func focusedTarget(_ fixture: Fixture, title: String) async throws -> ScreenWindowTarget {
        let pid = fixture.app.processIdentifier
        let app = AXUIElementCreateApplication(pid)
        let id = try XCTUnwrap(fixture.hint.windowID)
        let deadline = ContinuousClock.now.advanced(by: .seconds(2))
        while !fixture.app.isFinishedLaunching || !fixture.app.isActive || !AXQuery.bool(app, kAXFrontmostAttribute)
                || !VerifiedAXSession.isFrontWindow(pid: pid, windowID: id) {
            guard ContinuousClock.now < deadline else { throw TortureFailure(description: "Fixture never came to front") }
            try await Task.sleep(for: .milliseconds(2))
        }
        let window = try XCTUnwrap(AXQuery.element(app, kAXFocusedWindowAttribute))
        let bounds = try XCTUnwrap(AXQuery.frame(of: window))
        return ScreenWindowTarget(
            bundleID: "dev.perry.torture-fixture", processID: pid, windowID: id,
            connectionGeneration: 1, sessionID: "plan", title: title, x: bounds.minX, y: bounds.minY,
            width: bounds.width, height: bounds.height, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
        )
    }

    /// The title of the one toggling button in the plan fixture's focused window, read straight from its process.
    private func fixtureButtonTitle(_ pid: pid_t) -> String? {
        let app = AXUIElementCreateApplication(pid)
        guard let window = AXQuery.element(app, kAXFocusedWindowAttribute) else { return nil }
        var level = [window]
        var depth = 0
        while !level.isEmpty, depth < 8 {
            var next: [AXUIElement] = []
            for element in level {
                if AXQuery.string(element, kAXRoleAttribute) == "AXButton",
                   let title = AXQuery.string(element, kAXTitleAttribute) {
                    return title
                }
                next += AXQuery.elements(element, kAXChildrenAttribute)
            }
            level = next
            depth += 1
        }
        return nil
    }

    func testFormAndChangingControls() async throws {
        guard let path = ProcessInfo.processInfo.environment["PERRY_PLAN_FIXTURE"] else {
            throw XCTSkip("Run scripts/lab/verified-plan-bench.sh on the mini")
        }
        let env = ProcessInfo.processInfo.environment
        if let count = env["PERRY_COLD_TRIALS"].flatMap(Int.init) {
            guard (1...100).contains(count) else { return XCTFail("Invalid cold trial count") }
            for trial in 0..<count {
                try await benchmarkForm(path: path, coldTrial: trial)
            }
        } else {
            try await benchmarkForm(path: path, coldTrial: nil)
        }
    }

    private func benchmarkForm(path: String, coldTrial: Int?) async throws {
        let env = ProcessInfo.processInfo.environment
        let liveModel = env["PERRY_LIVE_CHATGPT_TESTS"] == "1"
        let phases = OSAllocatedUnfairLock(initialState: [(String, ContinuousClock.Instant)]())
        let provider = liveModel ? CodexAppServerProvider(
            process: try liveChatGPTProcess(root: directory()), models: { BrainModelCatalog.codex },
            mark: { name in phases.withLock { $0.append((name, .now)) } }
        ) : nil
        if let provider, env["PERRY_PLAN_BASELINE"] != "1" {
            let start = ContinuousClock.now
            Task.detached(priority: .userInitiated) {
                await provider.warm()
                print("PLAN connection prewarm", start.duration(to: .now))
            }
        }
        let launch = ContinuousClock.now
        let title = "Perry Plan Fixture"
        let fixture = try await Fixture.launch(URL(fileURLWithPath: path), title: title, activate: true,
                                               settle: coldTrial == nil ? .milliseconds(700) : .zero)
        defer { fixture.quit() }
        let ready = ContinuousClock.now
        let target = try await focusedTarget(fixture, title: title)
        let store = AgentObservationStore()
        let workers = ScreenWorkerService()
        let dispatches = OSAllocatedUnfairLock(initialState: [ContinuousClock.Instant]())
        let tool = VerifiedPlanTool(worker: ToolWorkerContext(workers: workers, lease: nil, observations: store), didDispatch: {
            dispatches.withLock { $0.append(.now) }
        })
        let host = PerryToolHost(executors: [tool])
        let context = ToolContext(surface: .agent)
        func observe() {
            store.store(.init(index: ElementIndex(elements: []), window: target), runID: context.runID)
        }
        let labels = ["City", "Region", "Country", "Color", "Season"]
        var previous = Array(repeating: "", count: labels.count)
        let voiceOnly = env["PERRY_VOICE_ONLY"] == "1" && coldTrial == nil && !liveModel
        let formTrials = coldTrial != nil ? 1 : (liveModel ? 12 : (voiceOnly ? 0 : 60))
        for trial in 0..<formTrials {
            let even = trial.isMultiple(of: 2)
            let next = even ? ["Lyon", "Rhone", "France", "Blue", "Winter"] : ["Milan", "Lombardy", "Italy", "Green", "Summer"]
            var steps = labels.indices.map { i in JSONValue.array([
                .string("set"), .string(labels[i]), .string(previous[i]), .string(next[i])
            ]) }
            steps.append(.array([.string("click"), .string(even ? "Overview" : "Details"), .string(even ? "Details" : "Overview")]))
            dispatches.withLock { $0.removeAll(keepingCapacity: true) }
            let call = ToolCall(id: String(trial), name: VerifiedPlanTool.name, arguments: .object(["steps": .array(steps)]))
            if trial == 0, coldTrial == nil {
                let missing = await host.handle(call, context: context)
                XCTAssertTrue(missing.isError)
                observe()
                var unattended = context
                unattended.unattended = true
                let blocked = await host.handle(call, context: unattended)
                XCTAssertTrue(blocked.isError)
                XCTAssertTrue(dispatches.withLock { $0.isEmpty })
            }
            observe()
            let start = ContinuousClock.now
            let result = await host.handle(call, context: context)
            let elapsed = start.duration(to: .now)
            guard !result.isError else { return XCTFail("\(result)") }
            XCTAssertEqual(fixture.last("form"), next.joined(separator: "|"))
            XCTAssertEqual(fixture.lines("form").count, trial + 1)
            XCTAssertNil(store.snapshot(runID: context.runID))
            let times = dispatches.withLock { $0 }
            guard times.count == 6 else { return XCTFail("Unexpected dispatch count") }
            if let coldTrial {
                print("COLD", coldTrial, launch.duration(to: ready), ready.duration(to: start),
                      start.duration(to: times[0]), start.duration(to: times[4]), elapsed, launch.duration(to: start) + elapsed)
                return
            }
            print("PLAN first", trial, start.duration(to: times[0]))
            print("PLAN fifth", trial, start.duration(to: times[4]))
            print("PLAN press", trial, times[4].duration(to: times[5]))
            print("PLAN verified", trial, elapsed)
            if trial == 0 {
                observe()
                let replay = await host.handle(call, context: context)
                XCTAssertTrue(replay.isError)
                XCTAssertEqual(fixture.lines("form").count, 1)
            }
            previous = next
        }
        if !liveModel {
            for trial in 0..<(voiceOnly ? 0 : 60) {
                let even = trial.isMultiple(of: 2)
                let step = ["click", even ? "Overview" : "Details", even ? "Details" : "Overview"]
                let call = ToolCall(id: "button-\(trial)", name: VerifiedPlanTool.name,
                                    arguments: .object(["steps": .array([.array(step.map(JSONValue.string))])]))
                observe()
                let start = DispatchTime.now().uptimeNanoseconds
                let result = await host.handle(call, context: context)
                let end = DispatchTime.now().uptimeNanoseconds
                guard !result.isError else { return XCTFail("\(result)") }
                let accepted = try XCTUnwrap(fixture.last("accepted").flatMap(UInt64.init))
                XCTAssertEqual(fixture.lines("form").count, formTrials + 1 + trial)
                guard accepted >= start && accepted <= end else { return XCTFail("Unexpected activation timestamp") }
                print("BUTTON", trial, Double(accepted - start) / 1e6, Double(end - start) / 1e6)
            }
            let provider = GroundingTestProvider()
            let lease = ForegroundWorkerLease()
            let screen = ScreenTools(workers: workers, lease: lease, observations: store)
            let plan = VerifiedPlanTool(worker: ToolWorkerContext(workers: workers, lease: lease, observations: store))
            let coordinator = AgentCoordinator(
                provider: { _ in provider }, host: PerryToolHost(executors: screen.executors + [plan]),
                threads: ThreadStore(directory: try directory()), consent: ToolConsentStore(directory: nil),
                observations: store, workers: workers, workerLease: lease
            )
            for trial in 0..<(voiceOnly ? 0 : 30) {
                let goal = trial.isMultiple(of: 2) ? "Click Overview and wait for Details" : "Click Details and wait for Overview"
                let start = DispatchTime.now().uptimeNanoseconds
                var prepared: UInt64?
                let result = await coordinator.runToEnd(threadID: UUID(), goal: goal, kind: .doTask, target: fixture.hint) { event in
                    if case .toolCallFinished(let result) = event {
                        XCTAssertFalse(result.isError, "\(result)")
                    }
                    if case .toolCallStarted(let call) = event, call.name == VerifiedPlanTool.name {
                        prepared = DispatchTime.now().uptimeNanoseconds
                    }
                }
                let end = DispatchTime.now().uptimeNanoseconds
                XCTAssertEqual(result.finish, .completed)
                guard provider.requests.isEmpty, result.receipt != nil, let prepared,
                      let accepted = fixture.last("accepted").flatMap(UInt64.init), accepted >= start, accepted <= end
                else { return XCTFail("Expected one verified foreground press without inference, got \(result.finish) and \(provider.requests.count) model requests") }
                XCTAssertEqual(fixture.lines("form").count, formTrials + 61 + trial)
                print("COMMANDPRESS", trial, Double(prepared - start) / 1e6,
                      Double(accepted - start) / 1e6, Double(end - start) / 1e6)
            }
            let talkTrials = Int(ProcessInfo.processInfo.environment["PERRY_TALK_TRIALS"] ?? "") ?? 0
            guard (0...300).contains(talkTrials) else { return XCTFail("Expected 0 to 300 talk trials") }
            let audioTrials = Int(env["PERRY_TALK_AUDIO_TRIALS"] ?? "0") ?? 0
            guard (0...30).contains(audioTrials) else { return XCTFail("Expected 0 to 30 audio trials") }
            if talkTrials + audioTrials > 0 {
                let presses = OSAllocatedUnfairLock(initialState: [ContinuousClock.Instant]())
                let talkPlan = VerifiedPlanTool(
                    worker: ToolWorkerContext(workers: workers, lease: lease, observations: store),
                    didDispatch: { presses.withLock { $0.append(.now) } }
                )
                let threads = ThreadStore(directory: try directory())
                let talkCoordinator = AgentCoordinator(
                    provider: { _ in provider }, host: PerryToolHost(executors: screen.executors + [talkPlan]),
                    threads: threads, consent: ToolConsentStore(directory: nil),
                    observations: store, workers: workers, workerLease: lease
                )
                let talkCapture = TalkObservationCapture(
                    workers: workers, targetHint: { fixture.hint }, appBundleID: { $0.bundleID }
                )
                let pid = fixture.app.processIdentifier
                let windowID = try XCTUnwrap(fixture.hint.windowID)
                for trial in 0..<talkTrials {
                    let even = trial.isMultiple(of: 2)
                    let button = even ? "Overview" : "Details"
                    let expected = even ? "Details" : "Overview"
                    let goal = "Click \(button) and wait for \(expected)"
                    let observedAt = DispatchTime.now().uptimeNanoseconds
                    let observation = try await talkCapture.capture()
                    let observed = DispatchTime.now().uptimeNanoseconds - observedAt
                    XCTAssertEqual(try XCTUnwrap(observation.processID), pid, "The observation must come from the fixture")
                    XCTAssertEqual(try XCTUnwrap(observation.windowID), windowID, "The observation must come from the fixture window")
                    XCTAssertEqual(observation.snapshot.appBundleID, "dev.perry.torture-fixture")
                    XCTAssertEqual(fixtureButtonTitle(pid), button, "The fixture must show \(button) before trial \(trial)")
                    var spatial = AgentCoordinator.SpatialContext(observation: observation, bindings: [], skill: nil)
                    spatial.allowsSpeechPlan = true
                    spatial.preparedSpeech = VerifiedPlanCompiler.compile(goal)
                    guard let speech = spatial.preparedSpeech else {
                        return XCTFail("The goal must compile without inference: \(goal)")
                    }
                    XCTAssertEqual(speech.receipt, "Clicked \(button). \(expected) appeared.")
                    let forms = fixture.lines("form").count
                    let acceptance = fixture.lines("accepted").count
                    presses.withLock { $0.removeAll(keepingCapacity: true) }
                    let start = DispatchTime.now().uptimeNanoseconds
                    var prepared: UInt64?
                    let result = await talkCoordinator.runToEnd(
                        threadID: UUID(), goal: goal, kind: .talk(spatial), target: spatial.target
                    ) { event in
                        if case .toolCallFinished(let finished) = event {
                            XCTAssertFalse(finished.isError, "\(finished)")
                        }
                        if case .toolCallStarted(let call) = event, call.name == VerifiedPlanTool.name, prepared == nil {
                            prepared = DispatchTime.now().uptimeNanoseconds
                        }
                    }
                    let end = DispatchTime.now().uptimeNanoseconds
                    let transition = fixtureButtonTitle(pid)
                    let pressed = presses.withLock { $0.count }
                    let accepted = fixture.last("accepted").flatMap(UInt64.init)
                    let acceptedInWindow = accepted.map { $0 >= start && $0 <= end } ?? false
                    XCTAssertEqual(result.finish, .completed)
                    XCTAssertNotNil(prepared, "The prepared talk press must announce its plan call")
                    XCTAssertTrue(provider.requests.isEmpty, "A spoken verified click must not call a model")
                    guard result.finish == .completed, let prepared, let accepted, acceptedInWindow, pressed == 1,
                          fixture.lines("form").count == forms + 1, fixture.lines("accepted").count == acceptance + 1,
                          transition == expected else {
                        return XCTFail("""
                            Talk trial \(trial) did not land \(goal): finish \(result.finish), presses \(pressed), \
                            accepted in window \(acceptedInWindow), button \(transition ?? "nil") not \(expected), \
                            forms \(fixture.lines("form").count - forms), model requests \(provider.requests.count), \
                            log \(fixture.lines)
                            """)
                    }
                    print("TALKPRESS", trial, Double(prepared - start) / 1e6,
                          Double(accepted - start) / 1e6, Double(end - start) / 1e6,
                          "observe", Double(observed) / 1e6, "button", transition ?? "nil", "answer", result.answer)
                }
#if DEBUG
                guard let lag = UInt64(env["PERRY_TALK_RELEASE_LAG_MS"] ?? "0"), lag <= 150 else {
                    return XCTFail("Expected 0 to 150 ms between the end of speech and key-up")
                }
                for trial in 0..<audioTrials {
                    guard #available(macOS 26, *) else { throw XCTSkip("SpeechAnalyzer requires macOS 26") }
                    let even = (trial + talkTrials).isMultiple(of: 2)
                    let button = even ? "Overview" : "Details"
                    let expected = even ? "Details" : "Overview"
                    let goal = "Click \(button) and wait for \(expected)"
                    let file = try AnalyzerRecognitionTests.synthesizedSpeech(goal)
                    defer { try? FileManager.default.removeItem(at: file) }
                    let chunks = try AnalyzerRecognitionTests.tapBuffers(from: file)
                    let input = SFSpeechInput()
                    input.replayTarget = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US"))
                    guard input.replayTarget != nil else { return XCTFail("No English recognition assets") }
                    let home = HomeController()
                    home.threadStore = threads
                    let output = TalkCompletionTests.Output()
                    var runID: UUID?
                    var heard = ""
                    var confirmed = false
                    let session = TalkSession(
                        sessionController: SessionController(), overlayState: PerryCursorState(), output: output,
                        services: .init(makeInput: { input }, output: output, capture: { try await talkCapture.capture() },
                            acceptInput: { home.acceptInput($0, threadID: $1, contextKey: $2) },
                            targetHint: { fixture.hint },
                            run: { request, spatial in
                                runID = request.request.id
                                heard = request.request.text
                                confirmed = spatial?.allowsSpeechPlan == true
                                return home.runSpokenTurn(request, spatial: spatial, coordinator: talkCoordinator)
                            }, preparePlan: { command, context, threadID, runID in
                                await talkCoordinator.prepareSpeechPlan(command, context: context, threadID: threadID, runID: runID)
                            }), tracer: PointerTraceRecorder(point: { .zero })
                    )
                    let before = fixture.lines("accepted").count
                    presses.withLock { $0.removeAll() }
                    var completed = false
                    session.onTurnCompleted = { completed = true }
                    session.keyDown()
                    session.holdCommitted()
                    let (speechEnd, released) = try await AnalyzerRecognitionTests.play(chunks, into: input, releaseLagMS: lag) {
                        XCTAssertTrue(presses.withLock { $0.isEmpty }, "A partial triggered a press before key-up")
                        session.keyUp()
                    }
                    await session.turnTask?.value
                    if let runID {
                        PerfMark.write("fixture.speech", runID: runID, atUptimeNS: speechEnd)
                        PerfMark.flush()
                    }
                    guard let accepted = fixture.last("accepted").flatMap(UInt64.init),
                          let runID, input.lastVoicedUptime != nil, completed, confirmed,
                          provider.requests.isEmpty, presses.withLock({ $0.count }) == 1,
                          fixture.lines("accepted").count == before + 1, accepted > released, released >= speechEnd,
                          fixtureButtonTitle(pid) == expected else {
                        return XCTFail("Audio trial \(trial) expected \(goal), heard \(heard), confirmed \(confirmed), completed \(completed), presses \(presses.withLock { $0.count }), requests \(provider.requests.count)")
                    }
                    PerfMark.write("fixture.accepted", runID: runID, atUptimeNS: accepted)
                    PerfMark.flush()
                    print("AUDIOPRESS", trial, "voice-to-accept-ms", Double(accepted - speechEnd) / 1e6,
                          "release-to-accept-ms", Double(accepted - released) / 1e6, "heard", heard)
                    session.cancel()
                }
#endif
            }
        }
        if let provider {
            let runs = Int(ProcessInfo.processInfo.environment["PERRY_PLAN_MODEL_TRIALS"] ?? "1") ?? 1
            guard (1...10).contains(runs) else { return XCTFail("Expected 1 to 10 live model trials") }
            let presses = Int(ProcessInfo.processInfo.environment["PERRY_PLAN_BUTTON_TRIALS"] ?? "0") ?? 0
            guard (0...10).contains(presses) else { return XCTFail("Expected 0 to 10 button trials") }
            for trial in 0..<(runs + presses) {
                let single = trial >= runs
                let expectedActions = single ? 1 : 6
                observe()
                let loop = AgentLoop(provider: provider, host: host)
                let even = trial.isMultiple(of: 2)
                let next = single ? previous : even ? ["Oslo", "East", "Norway", "Red", "Spring"] : ["Milan", "Lombardy", "Italy", "Green", "Summer"]
                let button = even ? "Overview" : "Details"
                let assignments = zip(labels, next).map { "\($0) to \($1)" }.joined(separator: ", ")
                let transition = "\(button) and wait for \(even ? "Details" : "Overview")"
                let goal = single ? "Click \(transition)" : "Set \(assignments), then click \(transition)"
                let reference = single ? "" : """
                The observed plain text fields City, Region, Country, Color, Season currently contain \(previous.joined(separator: ", ")) respectively.
                """
                let system = "The foreground form has already been observed. Use ui.verifiedPlan once with \(expectedActions) steps in order. \(reference)"
                let receipt: AgentLoop.CompletionReceipt?
                if env["PERRY_PLAN_BASELINE"] == "1" { receipt = nil }
                else { receipt = { call, result, _ in GoalReceipt.verifiedPlan(goal: goal, call: call, result: result) } }
                phases.withLock { $0.removeAll(keepingCapacity: true) }
                dispatches.withLock { $0.removeAll(keepingCapacity: true) }
                let start = ContinuousClock.now
                var calls = 0
                for await event in loop.run(system: system, messages: [.user([.text(goal)])], context: context, tier: .fast, receipt: receipt) {
                    switch event {
                    case .toolCallStarted:
                        calls += 1
                        print("PLAN model decision", start.duration(to: .now))
                    case .toolCallFinished(let result):
                        print("PLAN model result", start.duration(to: .now))
                        XCTAssertFalse(result.isError, "\(result)")
                    case .finished(let reason): XCTAssertEqual(reason, .completed)
                    default: break
                    }
                }
                let end = ContinuousClock.now
                let actions = dispatches.withLock { $0 }
                var marks = phases.withLock { $0 }
                if let first = actions.first { marks.append(("first.dispatch", first)) }
                marks.append(("finished", end))
                for (name, instant) in marks.sorted(by: { $0.1 < $1.1 }) {
                    print(single ? "BUTTONSTAGE" : "MODELSTAGE", trial, name, start.duration(to: instant))
                }
                XCTAssertEqual(calls, 1)
                let verified = await loop.verifiedReceipt
                XCTAssertEqual(verified != nil, receipt != nil)
                XCTAssertEqual(actions.count, expectedActions)
                XCTAssertEqual(fixture.lines("form").count, formTrials + trial + 1)
                XCTAssertEqual(fixture.last("form"), next.joined(separator: "|"))
                guard calls == 1, actions.count == expectedActions, fixture.last("form") == next.joined(separator: "|") else { break }
                previous = next
            }
            await provider.shutdown()
        }
    }

    func testSpokenClickRereadsTheWindowWhenTheOutcomeAppearedDuringPreparation() async throws {
        guard let path = ProcessInfo.processInfo.environment["PERRY_PLAN_FIXTURE"] else {
            throw XCTSkip("Run scripts/lab/verified-plan-bench.sh on the mini")
        }
        let title = "Perry Plan Fixture"
        let fixture = try await Fixture.launch(URL(fileURLWithPath: path), title: title, activate: true)
        defer { fixture.quit() }
        let target = try await focusedTarget(fixture, title: title)
        let command = try XCTUnwrap(VerifiedPlanCompiler.compile("Click Overview and wait for Details"))
        let scan = await VerifiedAXSession.scanClick(hint: target.hint)
        let preview = try XCTUnwrap(scan)
        XCTAssertNil(preview.match(command, target: ScreenTargetHint(processID: target.processID)))
        let edit = try XCTUnwrap(VerifiedPlanCompiler.compile("Set City to Oslo"))
        XCTAssertNil(preview.match(edit, target: target.hint))
        let prepared = try XCTUnwrap(preview.match(command, target: target.hint))
        XCTAssertTrue(fixture.lines("accepted").isEmpty)

        let store = AgentObservationStore()
        let host = PerryToolHost(executors: [VerifiedPlanTool(
            worker: ToolWorkerContext(workers: ScreenWorkerService(), lease: nil, observations: store)
        )])
        let other = ToolContext(surface: .agent)
        store.store(.init(index: ElementIndex(elements: []), window: target), runID: other.runID)
        let first = await host.handle(command.call, context: other)
        XCTAssertFalse(first.isError, "\(first)")

        let talk = ToolContext(surface: .talk)
        store.store(.init(index: ElementIndex(elements: []), window: prepared.window, localPlan: prepared), runID: talk.runID)
        let stale = await host.handle(command.call, context: talk)
        XCTAssertTrue(stale.isError, "\(stale)")
        XCTAssertTrue("\(stale)".contains("the expected label was already visible"), "\(stale)")
        XCTAssertEqual(fixture.lines("accepted").count, 1)
        XCTAssertEqual(fixtureButtonTitle(target.processID), "Details")
    }

    func testMutationCreatingDuplicateLabelRefusesNextAction() async throws {
        guard let path = ProcessInfo.processInfo.environment["PERRY_PLAN_FIXTURE"] else {
            throw XCTSkip("Run scripts/lab/verified-plan-bench.sh on the mini")
        }
        let title = "Perry Plan Ambiguity Fixture"
        let fixture = try await Fixture.launch(URL(fileURLWithPath: path), title: title, activate: true)
        defer { fixture.quit() }
        let target = try await focusedTarget(fixture, title: title)
        let store = AgentObservationStore()
        let host = PerryToolHost(executors: [VerifiedPlanTool(
            worker: ToolWorkerContext(workers: ScreenWorkerService(), lease: nil, observations: store), didDispatch: nil
        )])
        let context = ToolContext(surface: .agent)
        store.store(.init(index: ElementIndex(elements: []), window: target), runID: context.runID)
        let steps: [[String]] = [["set", "City", "", "Lyon"], ["set", "Region", "", "Rhone"], ["click", "Overview", "Details"]]
        let call = ToolCall(id: "ambiguity", name: VerifiedPlanTool.name,
                            arguments: .object(["steps": .array(steps.map { .array($0.map(JSONValue.string)) })]))
        let result = await host.handle(call, context: context)
        await fixture.settle()
        XCTAssertTrue(result.isError)
        XCTAssertTrue("\(result)".contains("more than one visible control"), "\(result)")
        XCTAssertEqual(fixture.lines("duplicate-region").count, 1)
        XCTAssertEqual(fixture.lines("field City").count, 1)
        XCTAssertTrue(fixture.lines("field Region").isEmpty, "Region was written despite duplicate label")
        XCTAssertTrue(fixture.lines("ambiguity-pressed").isEmpty, "Overview was activated despite ambiguity")
    }
}

@MainActor
final class CrossAppInputLiveTests: XCTestCase {
    private func fixtureURL() throws -> URL {
        let env = ProcessInfo.processInfo.environment
        guard let path = env["PERRY_PLAN_FIXTURE"], NativeDocumentInput.enabled else {
            throw XCTSkip("Set PERRY_PLAN_FIXTURE on the mini with native input enabled")
        }
        return URL(fileURLWithPath: path)
    }

    private func focusedTarget(_ fixture: Fixture, title: String) async throws -> ScreenWindowTarget {
        let pid = fixture.app.processIdentifier
        let app = AXUIElementCreateApplication(pid)
        let id = try XCTUnwrap(fixture.hint.windowID)
        let deadline = ContinuousClock.now.advanced(by: .seconds(3))
        while !fixture.app.isFinishedLaunching || !fixture.app.isActive || !AXQuery.bool(app, kAXFrontmostAttribute)
                || !VerifiedAXSession.isFrontWindow(pid: pid, windowID: id) {
            guard ContinuousClock.now < deadline else { throw TortureFailure(description: "Fixture never came to front") }
            try await Task.sleep(for: .milliseconds(5))
        }
        if title == "Perry Input Web Fixture" {
            while ContinuousClock.now < deadline {
                if let field = AXQuery.element(app, kAXFocusedUIElementAttribute),
                   AXQuery.string(field, kAXRoleAttribute) == kAXTextFieldRole { break }
                try await Task.sleep(for: .milliseconds(10))
            }
        }
        let window = try XCTUnwrap(AXQuery.element(app, kAXFocusedWindowAttribute))
        let bounds = try XCTUnwrap(AXQuery.frame(of: window))
        return ScreenWindowTarget(
            bundleID: "dev.perry.torture-fixture", processID: pid, windowID: id,
            connectionGeneration: 1, sessionID: "cross-app-input", title: title, x: bounds.minX, y: bounds.minY,
            width: bounds.width, height: bounds.height, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
        )
    }

    private func launch(_ title: String) async throws -> (Fixture, ScreenWindowTarget) {
        let fixture = try await Fixture.launch(try fixtureURL(), title: title, activate: true)
        do {
            let focused = await fixture.wait(for: "focus", timeout: 4)
            XCTAssertTrue(focused, "\(title) never reported focus: \(fixture.lines)")
            return (fixture, try await focusedTarget(fixture, title: title))
        } catch {
            fixture.quit()
            throw error
        }
    }

    func testDocumentSelectionAndSave() async throws {
        let title = "perry-scratch-\(UUID().uuidString).txt"
        let (fixture, target) = try await launch(title)
        let file = fixture.logURL.deletingLastPathComponent().appendingPathComponent(title)
        defer {
            fixture.quit()
            try? FileManager.default.removeItem(at: file)
        }
        let text = "Perry café 🦦"
        let start = ContinuousClock.now
        let typed = try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: target)
        let inserted = ContinuousClock.now
        XCTAssertNotNil(typed)
        let saved = try await NativeDocumentInput.perform(.hotkey(keys: ["cmd", "s"], target: nil), target: target)
        print("CROSSAPP NSDocument", start.duration(to: inserted), inserted.duration(to: .now))
        XCTAssertNotNil(saved)
        XCTAssertEqual(try Data(contentsOf: file), Data(text.utf8))
    }

    func testDictationThroughDriverWithoutPriorCapture() async throws {
        let (fixture, target) = try await launch("Perry Input Field Fixture")
        defer { fixture.quit() }
        let config = try XCTUnwrap(CuaDriverConfiguration.discoverWithInstalledApps())
        let driver = CuaDriverClient(configuration: config, allowsRestart: true, allowsForegroundInput: false)
        addTeardownBlock { await driver.shutdown() }
        let hint = ScreenTargetHint(bundleID: target.bundleID, processID: target.processID)
        var expected = ""
        for index in 0..<12 {
            let chunk = "word\(index) "
            let start = ContinuousClock.now
            let actual = try await driver.insertText(chunk, target: hint, sessionID: target.sessionID)
            print("DICTATION", index, start.duration(to: .now))
            XCTAssertEqual(actual.windowID, target.windowID)
            expected += chunk
            XCTAssertEqual(fixture.decodedLast("name"), expected)
        }
    }

    func testNativeTextFieldReceivesPostedInput() async throws {
        let text = "Perry cross-app 123"
        let (fixture, target) = try await launch("Perry Input Field Fixture")
        defer { fixture.quit() }
        let save = try await NativeDocumentInput.perform(.hotkey(keys: ["cmd", "s"], target: nil), target: target)
        XCTAssertNil(save, "Non-document controls must leave Save to the normal driver")
        let multiline = try await NativeDocumentInput.perform(.typeText(text: "line\nline", target: nil), target: target)
        XCTAssertNil(multiline)
        let start = ContinuousClock.now
        let outcome = try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: target)
        let elapsed = start.duration(to: .now)
        _ = await fixture.wait(for: "name", timeout: 1)
        print("CROSSAPP NSTextField result", outcome ?? "nil", "elapsed", elapsed, "log", fixture.lines)
        XCTAssertNotNil(outcome, "NSTextField was declined")
        XCTAssertEqual(fixture.decodedLast("name"), text)
    }

    func testNativeTextViewReceivesPostedInput() async throws {
        let text = "Perry cross-app notes\nsecond line"
        let (fixture, target) = try await launch("Perry Input TextView Fixture")
        defer { fixture.quit() }
        let start = ContinuousClock.now
        let outcome = try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: target)
        let elapsed = start.duration(to: .now)
        _ = await fixture.wait(for: "notes", timeout: 1)
        print("CROSSAPP NSTextView result", outcome ?? "nil", "elapsed", elapsed, "log", fixture.lines)
        XCTAssertNotNil(outcome, "NSTextView was declined")
        XCTAssertEqual(fixture.decodedLast("notes"), text)
    }

    private func bulkSample(units: Int) -> String {
        String(String(repeating: "perry-0123456789-", count: units / 17 + 1).prefix(units))
    }

    func testBulkTextViewInputIsExactAndLeavesTheClipboardAlone() async throws {
        let (fixture, target) = try await launch("Perry Input TextView Fixture")
        defer { fixture.quit() }
        let clipboard = NSPasteboard.general.changeCount
        var expected = ""
        for units in [63, 64, 65, 90, 130, 512, 1024] {
            let text = bulkSample(units: units)
            let start = ContinuousClock.now
            let outcome = try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: target)
            let elapsed = start.duration(to: .now)
            expected += text
            print("CROSSAPP NSTextView bulk units", units, "result", outcome ?? "nil", "elapsed", elapsed)
            XCTAssertEqual(outcome, "Verified the inserted text.", "\(units) units was declined")
            await fixture.settle(0.1)
            XCTAssertEqual(fixture.decodedLast("notes"), expected, "\(units) units")
        }
        XCTAssertEqual(NSPasteboard.general.changeCount, clipboard, "Bulk insertion must not use the clipboard")
    }

    func testBulkTextPreservesCombiningMarksAndEmoji() async throws {
        let (fixture, target) = try await launch("Perry Input TextView Fixture")
        defer { fixture.quit() }
        var expected = ""
        for lead in [62, 63, 64] {
            let text = String(repeating: "a", count: lead) + "🦦e\u{301}👨‍👩‍👧‍👦 end\nsecond line"
            let outcome = try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: target)
            XCTAssertEqual(outcome, "Verified the inserted text.", "lead \(lead)")
            expected += text
            await fixture.settle(0.1)
            let received = try XCTUnwrap(fixture.decodedLast("notes"))
            XCTAssertTrue(received.utf8.elementsEqual(expected.utf8), "lead \(lead): the editor value differs byte for byte")
        }
    }

    func testOversizedInputIsDeclinedBeforeAnythingIsSent() async throws {
        let (fixture, target) = try await launch("Perry Input TextView Fixture")
        defer { fixture.quit() }
        let text = bulkSample(units: NativeInputPlan.limit + 1)
        let outcome = try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: target)
        XCTAssertNil(outcome)
        await fixture.settle(0.3)
        XCTAssertTrue(fixture.lines("notes").isEmpty, "Declined text still reached the editor: \(fixture.lines)")
    }

    func testSecureFieldDeclinesBeforePosting() async throws {
        let (fixture, target) = try await launch("Perry Input Secure Fixture")
        defer { fixture.quit() }
        do {
            _ = try await NativeDocumentInput.perform(.typeText(text: "hunter2", target: nil), target: target)
            XCTFail("A secure control must stop fallback")
        } catch ScreenDriverError.toolRejected(let reason) {
            guard case .toolRejected(let expected) = CuaDriverClient.secureFieldNeedsTheUser else { return XCTFail() }
            XCTAssertEqual(reason, expected)
        }
        await fixture.settle(0.5)
        XCTAssertTrue(fixture.lines("password").isEmpty, "Secure field received input: \(fixture.lines)")
    }

    func testWebInputReceivesPostedInput() async throws {
        let text = "Perry web 456"
        let (fixture, target) = try await launch("Perry Input Web Fixture")
        defer { fixture.quit() }
        let start = ContinuousClock.now
        let outcome = try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: target)
        let elapsed = start.duration(to: .now)
        _ = await fixture.wait(for: "web-input", timeout: 1)
        await fixture.settle(0.2)
        print("CROSSAPP WKWebView result", outcome ?? "nil", "elapsed", elapsed, "log", fixture.lines)
        XCTAssertNotNil(outcome)
        XCTAssertEqual(fixture.decodedLast("web-input"), text)
    }
}
