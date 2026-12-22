import AppKit
import AVFoundation
import ApplicationServices
import os
import PerryBrain
import PerryOverlay
import XCTest
@testable import Perry

/// Runs ordinary commands against real apps on the test Mac: pick, press, prove. Every press here is harmless.
@MainActor
final class QuickPickLiveTests: XCTestCase {
    private struct Case {
        let bundle: String
        var url: String?
        /// Labels outside this list are blanked before anything leaves the Mac. Nil means the app shows nothing personal.
        var shareable: Set<String>?
        let goals: [(String, Set<String>)]
    }

    private let cases: [Case] = [
        .init(bundle: "com.apple.calculator", goals: [
            ("start over", ["All Clear", "Clear"]), ("hit seven", ["7"]), ("times", ["Multiply"]),
            ("put in a six", ["6"]), ("give me the answer", ["Equals"]), ("book me a table for two", []),
        ]),
        .init(bundle: "com.apple.systempreferences", goals: [
            ("open the sound settings", ["Sound"]), ("take me to bluetooth", ["Bluetooth"]),
            ("I want to change my wallpaper", ["Wallpaper"]), ("accessibility options please", ["Accessibility"]),
            ("back to where I was", ["Back", "Go Back"]), ("order a pizza", []),
        ]),
        .init(bundle: "com.apple.finder", shareable: [
            "Applications", "Downloads", "Documents", "Desktop", "Recents", "AirDrop", "Group", "Share", "Add Tags",
            "Action", "Search", "icon view", "list view", "column view", "gallery view", "Back", "Forward",
        ], goals: [
            ("go to the applications folder", ["Applications"]), ("switch to a list", ["list view"]),
            ("back to icons", ["icon view"]), ("take me to my downloads", ["Downloads"]),
        ]),
        .init(bundle: "com.apple.clock", goals: [
            ("go to the stopwatch", ["Stopwatch"]), ("timers please", ["Timers", "Timer"]), ("my alarms", ["Alarms", "Alarm"]),
            ("back to the world clock", ["World Clock"]),
        ]),
        .init(bundle: "com.apple.Safari", url: "https://www.apple.com/", goals: [
            ("go to the iPhone page", ["iPhone"]), ("take me to support", ["Support"]), ("go back a page", ["Go back", "Back"]),
        ]),
    ]

    /// Phrases and apps the rules were not tuned on.
    private let unseen: [Case] = [
        .init(bundle: "com.apple.ActivityMonitor", shareable: ["CPU", "Memory", "Energy", "Disk", "Network", "Search", "Info", "Stop", "More"], goals: [
            ("flip over to memory", ["Memory"]), ("I need the disk numbers", ["Disk"]), ("energy tab", ["Energy"]), ("back to CPU", ["CPU"]),
        ]),
        .init(bundle: "com.apple.systempreferences", goals: [
            ("displays", ["Displays"]), ("I want to change the dock", ["Desktop & Dock"]), ("get me to notifications", ["Notifications"]),
            ("change how Siri works", ["Siri"]), ("return to the previous page", ["Go Back"]), ("play some jazz", []),
        ]),
        .init(bundle: "com.apple.calculator", goals: [
            ("divide by", ["Divide"]), ("nine", ["9"]), ("percent", ["Per cent"]), ("text my brother", []),
        ]),
        .init(bundle: "com.apple.AppStore", goals: [
            ("go to arcade", ["Arcade"]), ("I'm looking for games to play", ["Play", "Games"]), ("updates please", ["Updates"]),
        ]),
        .init(bundle: "com.apple.Safari", url: "https://www.python.org/", goals: [
            ("I'd like the documentation", ["Documentation", "Docs"]), ("go to the community section", ["Community"]),
            ("head back", ["Go back", "Back"]),
        ]),
    ]

    /// The popover opened last stays open until the next click elsewhere.
    private let dialogs: [Case] = [
        .init(bundle: "com.apple.systempreferences", goals: [
            ("sound", ["Sound"]), ("wallpaper", ["Wallpaper"]), ("click screen saver", ["Screen Saver…"]), ("I'm finished here", []),
            ("click done", ["Done"]), ("click clock appearance", ["Clock Appearance…"]),
        ]),
    ]

    private struct Blanking: ModelProvider {
        let base: any ModelProvider
        let shareable: Set<String>?
        let names: [String]
        let tabsArePrivate: Bool
        var id: ProviderID { base.id }
        var displayName: String { base.displayName }
        var capabilities: ModelCapabilities { base.capabilities }
        func warm() async { await base.warm() }

        func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
            var request = request
            request.messages = request.messages.map { message in
                guard case .user(let parts) = message else { return message }
                return .user(parts.map { part in
                    guard case .text(let text) = part else { return part }
                    return .text(text.components(separatedBy: "\n").map(blank).joined(separator: "\n"))
                })
            }
            return base.stream(request)
        }

        private func blank(_ line: String) -> String {
            guard let row = line.wholeMatch(of: #/(button|link|checkbox|tab or option|menu|list row) (.*)/#) else { return line }
            let label = String(row.2)
            let personal = names.contains { label.localizedCaseInsensitiveContains($0) } || label.contains("@") || label.contains("Apple Account")
                || (tabsArePrivate && line.hasPrefix("tab or option "))
            return personal || shareable.map({ !$0.contains(label) }) == true ? "\(row.1) (private)" : line
        }
    }

    private func ms(_ start: ContinuousClock.Instant) -> Int { Int(start.duration(to: .now) / .milliseconds(1)) }

    func testOrdinaryCommandsInRealApps() async throws {
        let environment = ProcessInfo.processInfo.environment
        guard environment["PERRY_QUICK_LIVE"] == "1" else { throw XCTSkip("Set PERRY_QUICK_LIVE=1 to run.") }
        let key = environment["PERRY_QUICK_KEY_FILE"].flatMap { try? String(contentsOfFile: $0, encoding: .utf8) }
        let preset = try XCTUnwrap(ProviderPreset.preset(id: environment["PERRY_QUICK_PRESET"] ?? "groq"))
        let model = environment["PERRY_QUICK_MODEL"] ?? "qwen/qwen3.8-27b"
        let gap = Double(environment["PERRY_QUICK_GAP"] ?? "0") ?? 0
        let base = try key.map { key in preset.makeProvider(
            id: ProviderID(rawValue: preset.id), displayName: preset.name, baseURL: try XCTUnwrap(environment["PERRY_QUICK_BASE"].flatMap(URL.init) ?? preset.baseURL),
            key: key.trimmingCharacters(in: .whitespacesAndNewlines), models: .init(fast: model, deep: model),
            capabilities: [.streaming], transport: URLSessionLineStreaming()
        ) }
        let names = (NSFullUserName().split(separator: " ").map(String.init) + [NSUserName()]).filter { $0.count > 2 }
        await base?.warm()
        let only = environment["PERRY_QUICK_ONLY"]
        let set = environment["PERRY_QUICK_SET"]
        for app in set == "unseen" ? unseen : set == "dialogs" ? dialogs : cases where only.map(app.bundle.hasSuffix) ?? true {
            guard let hint = await front(app) else { print("QUICK", app.bundle, "no window"); continue }
            try await Task.sleep(for: .milliseconds(app.url == nil ? 900 : 3500))
            if base == nil, set != "dialogs" {
                let start = ContinuousClock.now
                var labels = ["unreadable"]
                if case .controls(let controls, _, _, _) = await VerifiedAXSession.open(hint, runID: UUID(), budget: .seconds(2)) {
                    labels = QuickPick.pressable(controls).map { control in
                        let shown = app.shareable?.contains(control.label) ?? !names.contains { control.label.localizedCaseInsensitiveContains($0) }
                        return "\(control.role.dropFirst(2)):\(shown ? control.label : "(private)")"
                    }
                } else {
                    print("QUICKTREE", tree(hint))
                }
                print("QUICKREAD", app.bundle, ms(start), labels)
                continue
            }
            let provider = base.map { Blanking(base: $0, shareable: app.shareable, names: names, tabsArePrivate: app.url != nil) }
            for (goal, wanted) in app.goals {
                try await Task.sleep(for: .seconds(gap))
                guard let hint = current(app.bundle) else { print("QUICKRUN", app.bundle, "|", goal, "| no window"); continue }
                let start = ContinuousClock.now
                let runID = UUID()
                guard QuickPick.eligible(goal) || QuickPick.namesAControl(goal), let choice = await QuickPick.choose(goal, hint: hint, runID: runID, provider: provider) else {
                    print("QUICKRUN", app.bundle, "|", goal, "|", wanted.isEmpty ? "RIGHT" : "DECLINED", "|", ms(start), base == nil ? tree(hint) : ""); continue
                }
                let chosen = ms(start)
                let label = choice.receipt.replacing(#/^(Clicked|Selected) |\.$/#, with: "")
                guard wanted.contains(label) else {
                    print("QUICKRUN", app.bundle, "|", goal, "| WRONG", label, "|", chosen); continue
                }
                guard let session = choice.preparation?.session else { continue }
                do {
                    _ = try await VerifiedPlan(wire: choice.call.arguments).run(
                        read: { try await session.read(valueLabels: $0) },
                        perform: { action, control in
                            do { try await session.perform(action, control) } catch { print("QUICKFAIL", error); throw error }
                            try await session.waitForPostedClick()
                        },
                        wake: { try await session.waitForChange(within: $0) }
                    )
                    print("QUICKRUN", app.bundle, "|", goal, "| RIGHT", label, "| chosen", chosen, "| proven", ms(start))
                } catch {
                    print("QUICKRUN", app.bundle, "|", goal, "| UNPROVEN", label, "| chosen", chosen, "| failed", ms(start), error)
                }
                try await Task.sleep(for: .milliseconds(900))
            }
        }
    }

#if DEBUG
    /// Speaks commands that need the small model, from audio to the press, with and without asking while the user is still talking.
    func testSpokenCommandsWithAndWithoutAskingEarly() async throws {
        let environment = ProcessInfo.processInfo.environment
        guard environment["PERRY_QUICK_SPOKEN"] == "1" else { throw XCTSkip("Set PERRY_QUICK_SPOKEN=1 to run.") }
        guard #available(macOS 26, *), let key = environment["PERRY_QUICK_KEY_FILE"].flatMap({ try? String(contentsOfFile: $0, encoding: .utf8) }),
              let target = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US")) else { throw XCTSkip("Needs a key and speech assets.") }
        let preset = try XCTUnwrap(ProviderPreset.preset(id: environment["PERRY_QUICK_PRESET"] ?? "groq")), model = try XCTUnwrap(environment["PERRY_QUICK_MODEL"])
        let base = preset.makeProvider(
            id: ProviderID(rawValue: preset.id), displayName: preset.name,
            baseURL: try XCTUnwrap(environment["PERRY_QUICK_BASE"].flatMap(URL.init) ?? preset.baseURL),
            key: key.trimmingCharacters(in: .whitespacesAndNewlines), models: .init(fast: model, deep: model),
            capabilities: [.streaming], transport: URLSessionLineStreaming()
        )
        await base.warm()
        let names = (NSFullUserName().split(separator: " ").map(String.init) + [NSUserName()]).filter { $0.count > 2 }
        let quick = Blanking(base: base, shareable: nil, names: names, tabsArePrivate: false)
        let bundle = "com.apple.systempreferences"
        let goals = [("I want to change my wallpaper", "Wallpaper"), ("I need to pair my headphones", "Bluetooth"),
                     ("make my screen brighter", "Displays"), ("I want to join another wireless network", "Wi-Fi")]
        guard await front(.init(bundle: bundle, goals: [])) != nil else { return XCTFail("System Settings did not open") }
        let workers = ScreenWorkerService(), lease = ForegroundWorkerLease(), store = AgentObservationStore(), brain = GroundingTestProvider()
        let presses = OSAllocatedUnfairLock(initialState: [UInt64]())
        let plan = VerifiedPlanTool(worker: ToolWorkerContext(workers: workers, lease: lease, observations: store), didDispatch: {
            presses.withLock { $0.append(DispatchTime.now().uptimeNanoseconds) }
        })
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let threads = ThreadStore(directory: folder)
        let coordinator = AgentCoordinator(
            provider: { _ in brain }, quickProvider: { quick }, host: PerryToolHost(executors: [plan]), threads: threads,
            consent: ToolConsentStore(directory: nil), observations: store, workers: workers, workerLease: lease
        )
        let clips = try goals.map { goal, _ in
            let file = try AnalyzerRecognitionTests.synthesizedSpeech(goal)
            defer { try? FileManager.default.removeItem(at: file) }
            return try AnalyzerRecognitionTests.tapBuffers(from: file)
        }
        let silence = try (0..<60).map { _ in
            let first = clips[0][0], quiet = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: first.format, frameCapacity: first.frameLength))
            quiet.frameLength = first.frameLength
            memset(quiet.floatChannelData![0], 0, Int(first.frameLength) * MemoryLayout<Float>.size)
            return quiet
        }
        let lag = UInt64(environment["PERRY_TALK_RELEASE_LAG_MS"] ?? "") ?? 100
        for round in 0..<(Int(environment["PERRY_QUICK_ROUNDS"] ?? "") ?? 6) {
            let early = round.isMultiple(of: 2)
            for (index, (_, wanted)) in goals.enumerated() {
                guard let hint = current(bundle) else { print("QUICKSAY no window"); continue }
                let capture = TalkObservationCapture(workers: workers, targetHint: { hint }, appBundleID: { $0.bundleID })
                let input = SFSpeechInput(), home = HomeController(), output = TalkCompletionTests.Output()
                input.replayTarget = target
                home.threadStore = threads
                var heard = "", said = ""
                let session = TalkSession(
                    sessionController: SessionController(), overlayState: PerryCursorState(), output: output,
                    services: .init(
                        makeInput: { input }, output: output, capture: { try await capture.capture() },
                        acceptInput: { home.acceptInput($0, threadID: $1, contextKey: $2) }, targetHint: { hint },
                        run: { request, spatial in
                            heard = request.request.text
                            let turn = home.runSpokenTurn(request, spatial: spatial, coordinator: coordinator)
                            let (events, relay) = AsyncStream<AgentLoopEvent>.makeStream()
                            Task { @MainActor in
                                for await event in turn.events {
                                    if case .textDelta(let text) = event { said += text }
                                    relay.yield(event)
                                }
                                relay.finish()
                            }
                            return (turn.threadID, events, turn.completion)
                        },
                        rehearse: early ? {
                            await QuickPick.rehearse($0, hint: $1, provider: quick, eyes: nil)
                        } : nil
                    ), tracer: PointerTraceRecorder(point: { .zero })
                )
                presses.withLock { $0.removeAll() }
                let asked = brain.requests.count
                session.keyDown()
                session.holdCommitted()
                let (_, released) = try await AnalyzerRecognitionTests.play(clips[index] + silence, into: input, releaseLagMS: lag) {
                    XCTAssertTrue(presses.withLock { $0.isEmpty }, "Perry pressed before the key was released")
                    session.keyUp()
                }
                await session.turnTask?.value
                let pressed = presses.withLock { $0.first }
                print("QUICKSAY", early ? "early" : "after", "|", heard, "|", said == "Clicked \(wanted)." || said == "Selected \(wanted)." ? "RIGHT" : pressed == nil ? "NO PRESS" : "WRONG \(said)",
                      "| release to press", pressed.map { ($0 - released) / 1_000_000 } ?? 0, "| big model calls", brain.requests.count - asked)
                session.cancel()
                try await Task.sleep(for: .milliseconds(700))
            }
        }
    }
#endif

    private func current(_ bundle: String) -> ScreenTargetHint? {
        guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: bundle).first, app.isActive else { return nil }
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        guard let window = list.first(where: {
            $0[kCGWindowLayer as String] as? Int == 0 && $0[kCGWindowOwnerPID as String] as? pid_t == app.processIdentifier
        }), let id = window[kCGWindowNumber as String] as? Int64 else { return nil }
        let title = window[kCGWindowName as String] as? String
        return ScreenTargetHint(bundleID: bundle, processID: app.processIdentifier, windowID: id, windowTitle: title?.isEmpty == false ? title : nil)
    }

    private func front(_ app: Case) async -> ScreenTargetHint? {
        let workspace = NSWorkspace.shared
        guard let location = workspace.urlForApplication(withBundleIdentifier: app.bundle) else { return nil }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        if let url = app.url.flatMap(URL.init(string:)) {
            _ = try? await workspace.open([url], withApplicationAt: location, configuration: configuration)
        } else if app.bundle == "com.apple.finder" {
            workspace.open(URL(filePath: "/Applications"))
        } else {
            _ = try? await workspace.openApplication(at: location, configuration: configuration)
        }
        for _ in 0..<50 {
            try? await Task.sleep(for: .milliseconds(100))
            if let hint = current(app.bundle) { return hint }
        }
        return nil
    }

    /// Role counts and total nodes, so a refused window can be explained without printing its contents.
    private func tree(_ hint: ScreenTargetHint) -> String {
        guard let pid = hint.processID else { return "" }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.25)
        guard let window = AXQuery.element(app, kAXFocusedWindowAttribute) else { return "no focused window" }
        var counts: [String: Int] = [:], queue = [(window, 0)], index = 0, deepest = 0, rows: [String] = []
        while index < queue.count, index < 4000 {
            let (element, depth) = queue[index]
            index += 1
            deepest = max(deepest, depth)
            counts[AXQuery.string(element, kAXRoleAttribute) ?? "none", default: 0] += 1
            if AXQuery.string(element, kAXRoleAttribute) == "AXRow", rows.count < 6 {
                var settable: DarwinBoolean = false
                AXUIElementIsAttributeSettable(element, kAXSelectedAttribute as CFString, &settable)
                var names: CFArray?
                AXUIElementCopyActionNames(element, &names)
                rows.append("[sub \(AXQuery.string(element, kAXSubroleAttribute) ?? "-") settable \(settable.boolValue) actions \(names as? [String] ?? []) \(outline(element, 0))]")
            }
            let visible = AXQuery.elements(element, kAXVisibleChildrenAttribute)
            queue += (visible.isEmpty ? AXQuery.elements(element, kAXChildrenAttribute) : visible).map { ($0, depth + 1) }
        }
        return "nodes \(index) depth \(deepest) \(counts.sorted { $0.value > $1.value }.map { "\($0.key)=\($0.value)" }) \(rows)"
    }

    private func outline(_ element: AXUIElement, _ depth: Int) -> String {
        guard depth < 4 else { return "" }
        let text = [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].map { (AXQuery.string(element, $0)?.count).map(String.init) ?? "-" }.joined(separator: "/")
        return "\(AXQuery.string(element, kAXRoleAttribute) ?? "none")(\(text)){" + AXQuery.elements(element, kAXChildrenAttribute).map { outline($0, depth + 1) }.joined(separator: ",") + "}"
    }
}
