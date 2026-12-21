import AppKit
import AVFoundation
import XCTest
import PerryBrain
import PerryGuide
@testable import Perry

@MainActor
final class FinderBenchTests: XCTestCase {
    func testExactCommandScope() {
        XCTAssertEqual(FinderColumnSelection.command("Select Budget 2026.txt"), "Budget 2026.txt")
        XCTAssertEqual(FinderColumnSelection.command("Select budget.pdf."), "budget.pdf")
        for command in ["open Budget.txt", "select ../secret.txt", "select Budget.txt and open it", "select .env", "select Budget", "select file.txt?"] {
            XCTAssertNil(FinderColumnSelection.command(command))
        }
    }

    func testFinderSelection() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PERRY_FINDER_BENCH"] == "1")
        let folder = try directory().resolvingSymlinksInPath()
        let files = try ["Budget 2025.txt", "Budget 2026.txt", "Budget 2026 copy.txt", "budget.pdf", "invoice.pdf"].map {
            let url = folder.appendingPathComponent($0)
            try Data("Fixture".utf8).write(to: url)
            return url
        }
        NSWorkspace.shared.activateFileViewerSelecting([files[0]])
        try await Task.sleep(for: .seconds(1))
        print("BENCH trusted", AXIsProcessTrusted())
        let pid = try XCTUnwrap(NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.finder").first?.processIdentifier)
        let app = AXUIElementCreateApplication(pid)
        let window = try XCTUnwrap(AXQuery.element(app, kAXFocusedWindowAttribute))
        XCTAssertEqual(AXQuery.string(window, kAXTitleAttribute), folder.lastPathComponent)
        guard AXQuery.string(window, kAXTitleAttribute) == folder.lastPathComponent else { return }
        defer {
            if let close = AXQuery.element(window, kAXCloseButtonAttribute) {
                AXUIElementPerformAction(close, kAXPressAction as CFString)
            }
        }
        let focus = try XCTUnwrap(AXQuery.element(app, kAXFocusedUIElementAttribute))
        let frame = try XCTUnwrap(AXQuery.frame(of: window))
        let id = try XCTUnwrap(FinderColumnSelection.frontWindowID(pid: pid))
        let target = ScreenWindowTarget(
            bundleID: "com.apple.finder", processID: pid, windowID: id, connectionGeneration: 1,
            sessionID: "fixture", title: folder.lastPathComponent, x: frame.minX, y: frame.minY,
            width: frame.width, height: frame.height, zIndex: nil, isOnScreen: true, isOnCurrentSpace: true
        )
        print("BENCH visible", AXQuery.elements(focus,kAXVisibleChildrenAttribute).count,
              "owner", AXQuery.element(focus,kAXWindowAttribute) != nil)
        let store = AgentObservationStore()
        let workers = ScreenWorkerService()
        let tool = try XCTUnwrap(SearchSelectTools(workers: workers, lease: nil, observations: store).executors.first)
        let context = ToolContext(surface: .agent)
        func selection() -> URL? {
            guard let list = AXQuery.element(app, kAXFocusedUIElementAttribute) else { return nil }
            let rows = AXQuery.elements(list, kAXSelectedChildrenAttribute)
            return rows.count == 1 ? FinderColumnSelection.file(in: rows[0]) : nil
        }
        func matches(_ wanted: URL) throws -> Bool {
            guard let selected = selection() else { return false }
            let actual = try selected.resourceValues(forKeys: [.fileResourceIdentifierKey]).fileResourceIdentifier
            let expected = try wanted.resourceValues(forKeys: [.fileResourceIdentifierKey]).fileResourceIdentifier
            return actual?.isEqual(expected) == true
        }
        guard try matches(files[0]) else { return XCTFail("wrong initial selection") }
        for i in 0..<20 {
            let file = files[1 - i % 2]
            let start = ProcessInfo.processInfo.systemUptime
            NSWorkspace.shared.activateFileViewerSelecting([file])
            while try !matches(file) {
                guard ProcessInfo.processInfo.systemUptime - start < 2 else { return XCTFail("reveal timeout") }
                try await Task.sleep(for: .milliseconds(1))
            }
            print("BENCH reveal",i,(ProcessInfo.processInfo.systemUptime - start) * 1000)
        }
        for i in 0..<20 {
            let file = files[1 - i % 2]
            store.store(.init(index: ElementIndex(elements: []), window: target), runID: context.runID)
            let call = ToolCall(id: String(i), name: tool.spec.name, arguments: .object(["query": .string(file.lastPathComponent)]))
            let start = ProcessInfo.processInfo.systemUptime
            let result = try await tool.run(call, context: context)
            let duration = (ProcessInfo.processInfo.systemUptime - start) * 1000
            if result.isError {
                if case .text(let reason) = result.content.first { XCTFail(reason) }
                return
            }
            guard try matches(file) else { return XCTFail("Finder selection mismatch") }
            print("BENCH tool",i,duration,(ProcessInfo.processInfo.systemUptime - start) * 1000)
        }
        if ProcessInfo.processInfo.environment["PERRY_SETTLE_BENCH"] == "1" {
            for i in 0..<12 {
                let file = files[1 - i % 2]
                let watch = try XCTUnwrap(SettleWatch.arm(.pressKey(key: "down", modifiers: nil, target: nil), pid: pid))
                let start = ContinuousClock.now
                let result = try await FinderColumnSelection.select(file.lastPathComponent, in: target)
                let selected = ContinuousClock.now
                await watch.wait()
                let done = ContinuousClock.now
                XCTAssertEqual(result, .selected)
                XCTAssertTrue(try matches(file))
                print("BENCH settle", i, "events", watch.changes.changeCount, "wait", done - selected, "total", done - start)
            }
        }
        let coordinator = AgentCoordinator(
            provider: { _ in throw CancellationError() },
            host: PerryToolHost(executors: [tool]), threads: ThreadStore(directory: try directory()),
            consent: ToolConsentStore(directory: nil), observations: store, workers: workers
        )
        let observation = GuideObservation(
            snapshot: AXSnapshot(appBundleID: target.bundleID, windowTitle: target.title, elements: []),
            processID: pid, windowID: id, windowBounds: AXElementFrame(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height)
        )
        let thread = UUID()
        for i in 0..<20 {
            let file = files[1 - i % 2]
            let start = ProcessInfo.processInfo.systemUptime
            let response = await coordinator.runToEnd(
                threadID: thread, goal: "Select " + file.lastPathComponent,
                kind: .talk(.init(observation: observation, bindings: [], skill: nil))
            )
            guard response.finish == .completed, try matches(file) else { return XCTFail("Local command failed: \(response.finish)") }
            print("BENCH transcript", i, (ProcessInfo.processInfo.systemUptime - start) * 1000)
        }
        if ProcessInfo.processInfo.environment["PERRY_SPOKEN_FINDER"] == "1" {
            guard #available(macOS 26, *),
                  let target = await AnalyzerRecognitionSession.prepare(locale: Locale(identifier: "en-US")) else {
                throw XCTSkip("Missing speech assets")
            }
            for i in 0..<6 {
                let file = files[3 + i % 2]
                let sound = try directory().appendingPathComponent("command.aiff")
                let say = Process()
                say.executableURL = URL(fileURLWithPath: "/usr/bin/say")
                say.arguments = ["-o", sound.path, "Select " + file.deletingPathExtension().lastPathComponent + " dot P D F"]
                try say.run()
                say.waitUntilExit()
                let audio = try AnalyzerRecognitionTests.tapBuffers(from: sound)
                let events = AsyncStream<DictationRecognitionEvent>.makeStream()
                let session = AnalyzerRecognitionSession(target: target, words: []) { events.continuation.yield($0) }
                let timeout = Task {
                    try await Task.sleep(for: .seconds(8))
                    events.continuation.finish()
                }
                defer { timeout.cancel(); session.cancel() }
                let start = ContinuousClock.now
                var frames = 0
                for chunk in audio {
                    frames += Int(chunk.frameLength)
                    try await Task.sleep(until: start.advanced(by: .seconds(Double(frames) / 48000)), clock: .continuous)
                    session.append(chunk, owned: true)
                }
                let end = ContinuousClock.now
                session.endAudio()
                var text: String?
                for await event in events.stream {
                    if case .failure(let error) = event { throw error }
                    if case .transcript(let value, true, _) = event { text = value; break }
                }
                let heard = try XCTUnwrap(text)
                print("BENCH heard", heard, "final", end.duration(to: .now))
                let response = await coordinator.runToEnd(
                    threadID: thread, goal: heard, kind: .talk(.init(observation: observation, bindings: [], skill: nil))
                )
                let correct = try matches(file)
                print("BENCH spoken",i, correct, end.duration(to: .now))
                XCTAssertTrue(correct && response.finish == .completed)
            }
        }
        guard ProcessInfo.processInfo.environment["PERRY_LIVE_CHATGPT_TESTS"] == "1" else { return }
        let process = try liveChatGPTProcess(root: directory())
        let epoch = ContinuousClock.now
        let provider = CodexAppServerProvider(process: process, models: { BrainModelCatalog.codex }, mark: { name in
            print("BENCH", name, epoch.duration(to: .now))
        })
        let repeatTurn = ProcessInfo.processInfo.environment["PERRY_FINDER_REPEAT"] == "1"
        let threadID = UUID().uuidString
        for file in repeatTurn ? [files[1], files[0], files[1]] : [files[1]] {
            let context = ToolContext(surface: .agent, threadID: threadID)
            store.store(.init(index: ElementIndex(elements: []), window: target), runID: context.runID)
            let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [FinderFixtureTool(tool: tool, filename: file.lastPathComponent)]))
            let start = ContinuousClock.now
            var successes = 0
            for await event in loop.run(
                system: "Finder is open on a disposable test folder in column view. The window has been observed. Use the provided tool once with visibleOnly true and the exact query.",
                messages: [.user([.text("Select \(file.lastPathComponent) without opening it.")])], context: context, tier: .fast
            ) {
                switch event {
                case .toolCallStarted: print("BENCH model decision",start.duration(to: .now))
                case .toolCallFinished(let result):
                    if !result.isError { successes += 1 }
                    print("BENCH model result",start.duration(to: .now))
                case .finished(let reason): XCTAssertEqual(reason, .completed)
                default: break
                }
            }
            print("BENCH model finished", start.duration(to: .now))
            XCTAssertEqual(successes, 1)
            XCTAssertTrue(try matches(file))
        }
        await provider.shutdown()
    }
}

private struct FinderFixtureTool: ToolExecutor {
    let tool: any ToolExecutor
    let filename: String
    var spec: ToolSpec { tool.spec }
    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard case .object(var args) = call.arguments,
              args.removeValue(forKey: "query") == .string(filename),
              (args.removeValue(forKey: "bundleID") ?? .string("com.apple.finder")) == .string("com.apple.finder"),
              (args.removeValue(forKey: "visibleOnly") ?? .bool(true)) == .bool(true),
              args.isEmpty else {
            return .text(call.id, "Outside fixture", isError: true)
        }
        let selection = ToolCall(id: call.id, name: call.name, arguments: .object([
            "query": .string(filename), "visibleOnly": .bool(true)
        ]))
        let result = try await tool.run(selection, context: context)
        return .text(call.id, result.isError ? "Could not select" : "Selected", isError: result.isError)
    }
}
