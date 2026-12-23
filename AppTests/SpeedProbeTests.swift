import AppKit
import AVFoundation
import PerryBrain
@testable import Perry
import XCTest

/// What each thing Perry does around a step costs on this Mac. PERRY_SPEED=1 runs it on apps it opens itself, and changes nothing in them.
@MainActor
final class SpeedProbeTests: XCTestCase {
    func testLiveCosts() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_SPEED"] == "1" else { throw XCTSkip("Set PERRY_SPEED=1 to run.") }
        let apps = (ProcessInfo.processInfo.environment["PERRY_SPEED_APPS"] ?? "com.apple.calculator com.apple.finder").split(separator: " ").map(String.init)
        for bundleID in apps {
            let app = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID)), configuration = NSWorkspace.OpenConfiguration()
            configuration.activates = true
            _ = try await NSWorkspace.shared.openApplication(at: app, configuration: configuration)
            try await Task.sleep(for: .seconds(2))
            let front = await EnvironmentProbe.frontmostTarget(), runID = UUID()
            guard front.bundleID == bundleID, let pid = front.processID, let window = VerifiedAXSession.frontTarget(front),
                  let camera = try await WindowCamera.open(window, titleMustMatch: false), let image = await camera.shot() else { print("EYES speed \(bundleID): no window"); continue }
            let point = CGPoint(x: window.width / 2, y: window.height / 2), fitted = ModelImage.limitingLongEdge(image), jpeg = ModelImage.jpeg(fitted, quality: 0.85)
            print("EYES speed \(bundleID) window \(Int(window.width))x\(Int(window.height)) picture \(image.width)x\(image.height) jpeg \((jpeg?.count ?? 0) / 1024) KB")
            try await Task.sleep(for: .milliseconds(400))
            guard let fed = try await WindowCamera.open(window, titleMustMatch: false), let drawn = await fed.shot() else { print("EYES speed: no feed"); continue }
            let differ = zip(WindowEyes.Pixels(image)?.bytes ?? [], WindowEyes.Pixels(drawn)?.bytes ?? []).count { abs(Int($0) - Int($1)) > 8 }
            print("EYES   feed running \(WindowFeed.live(for: window) != nil), \(drawn.width)x\(drawn.height), squares unlike the screenshot: \(differ)")
            await time("feed shot") { _ = await fed.shot() }
            await time("feed still") { _ = await fed.stillShot() }
            await time("frontmostTarget") { _ = await EnvironmentProbe.frontmostTarget() }
            await time("frontTarget") { _ = VerifiedAXSession.frontTarget(front) }
            await time("camera.open") { _ = try? await WindowCamera.open(window, titleMustMatch: false) }
            await time("shot full") { _ = await camera.shot() }
            await time("shot small") { _ = await camera.shot(width: WindowEyes.Pixels.columns) }
            await time("pixels full") { _ = WindowEyes.Pixels(image) }
            await time("fit and jpeg") { _ = ModelImage.jpeg(ModelImage.limitingLongEdge(image), quality: 0.85) }
            await time("Target.spot") { _ = await WindowEyes.Target.spot(point, in: window, asSeenIn: jpeg) }
            await time("isUncovered") { _ = await WindowEyes.Target.isUncovered(CGPoint(x: window.x + point.x, y: window.y + point.y), in: window) }
            await time("clickEvents") { _ = VerifiedAXSession.clickEvents(at: point, in: window, window: CGRect(x: window.x, y: window.y, width: window.width, height: window.height), hoverFirst: true, clicks: 1, held: []) }
            await time("isAnswering") { _ = Keys.isAnswering(pid) }
            await time("cursorRole") { _ = Keys.cursorRole(pid) }
            await time("key(for: a)") { _ = Keys.key(for: "a") }
            await time("key(for: g)") { _ = Keys.key(for: "g") }
            await time("read by name") { _ = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit) }
            await time("look, still") { _ = await NamedStepsTool.look(screenIsChanging: false) }
            await time("look, changing", 5) { _ = await NamedStepsTool.look(screenIsChanging: true) }
        }
    }

#if DEBUG
    /// How long after the user stops speaking each recognizer has the last word, and whether it agrees with the final text.
    /// PERRY_SPEED_SPEECH=1 runs it on spoken requests played in real time, with some noise from the room.
    func testWhenTheLastWordArrives() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_SPEED_SPEECH"] == "1" else { throw XCTSkip("Set PERRY_SPEED_SPEECH=1 to run.") }
        guard #available(macOS 26, *), let target = await AnalyzerRecognitionSession.readyTarget(for: Locale(identifier: "en-US")) else { throw XCTSkip("Needs speech assets.") }
        let requests = [
            "Start me a blank document and type Village Hall Summer Fete at the top of it", "Turn this note blue", "Open a new empty file for me",
            "Make a new spreadsheet and put the numbers twelve, thirty and eight down the first column", "Go to the applications folder and sort it by size",
            "Show me everything as a list", "Set a timer for twelve minutes but don't start it", "Can I see this from straight on top please",
        ]
        StreamingSpeech.prepare()
        try await Task.sleep(for: .seconds(4))
        var streamed: [Double] = [], agreed = 0, waits: [Double] = []
        let lag = Double(ProcessInfo.processInfo.environment["PERRY_TALK_RELEASE_LAG_MS"] ?? "") ?? 200
        for request in requests {
            let file = try AnalyzerRecognitionTests.synthesizedSpeech(request)
            defer { try? FileManager.default.removeItem(at: file) }
            var clip = try AnalyzerRecognitionTests.tapBuffers(from: file)
            while let last = clip.last, MicCapture.rms(last) < 0.01 { clip.removeLast() }
            let first = try XCTUnwrap(clip.first)
            for _ in 0..<Int(0.7 * first.format.sampleRate / Double(first.frameLength)) {
                let quiet = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: first.format, frameCapacity: first.frameLength))
                quiet.frameLength = first.frameLength
                memset(quiet.floatChannelData![0], 0, Int(first.frameLength) * MemoryLayout<Float>.size)
                clip.append(quiet)
            }
            let spoken = clip.count - Int(0.7 * first.format.sampleRate / Double(first.frameLength))
            for buffer in clip { for i in 0..<Int(buffer.frameLength) { buffer.floatChannelData![0][i] += Float.random(in: -0.004...0.004) } }
            let input = SFSpeechInput()
            input.replayTarget = target
            var heard: [(at: ContinuousClock.Instant, text: String, source: String)] = []
            input.onStreamed = { heard.append((.now, $0, "decoder")) }
            input.onHeard = { heard.append((.now, $0, "apple")) }
            XCTAssertTrue(try input.startIfReady())
            let start = ContinuousClock.now, step = Double(first.frameLength) / first.format.sampleRate, base = AVAudioTime.seconds(forHostTime: mach_absolute_time())
            var release: Task<(String, Double), Error>?
            for (index, buffer) in clip.enumerated() {
                if release == nil, Double(index - spoken) * step * 1000 >= lag {
                    let up = ContinuousClock.now
                    PerfMark.mark("bench.release")
                    release = Task {
                        try await input.drainAfterRelease()
                        PerfMark.mark("bench.drained")
                        let text = await input.finalize().transcript
                        PerfMark.mark("bench.text")
                        return (text, up.duration(to: .now) / .milliseconds(1))
                    }
                }
                try await Task.sleep(until: start + .seconds(Double(index + 1) * step), tolerance: .zero)
                input.appendReplay(buffer, at: base + Double(index + 1) * step)
            }
            let (text, wait) = try await XCTUnwrap(release).value
            waits.append(wait)
            let ended = start + .seconds(Double(spoken) * step), final = SpokenNumbers.key(text)
            func arrival(_ source: String) -> Double? { heard.first { $0.source == source && SpokenNumbers.key($0.text) == final }.map { ended.duration(to: $0.at) / .milliseconds(1) } }
            let decoder = arrival("decoder"), apple = arrival("apple")
            if let decoder { agreed += 1; streamed.append(decoder) }
            print("EYES speech | \(final) | release to text \(Int(wait)) | decoder \(decoder.map { "\(Int($0))" } ?? "differs: " + (heard.last { $0.source == "decoder" }?.text ?? "-")) | apple \(apple.map { "\(Int($0))" } ?? "-")")
        }
        print("EYES speech decoder agreed \(agreed) of \(requests.count), median \(streamed.sorted().dropFirst(streamed.count / 2).first ?? -1) ms after the last sound; text \(Int(waits.sorted()[waits.count / 2])) ms after release")
    }
#endif

    /// What the system and the app say, and when, after New Document is pressed. PERRY_SPEED_OPENING=1 runs it.
    func testWhenANewWindowIsKnown() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_SPEED_OPENING"] == "1" else { throw XCTSkip("Set PERRY_SPEED_OPENING=1 to run.") }
        for (bundleID, labels) in [("com.apple.iWork.Pages", ["New Document", "Create"]), ("com.apple.iWork.Numbers", ["New Document", "Create"])] {
            let app = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID)), configuration = NSWorkspace.OpenConfiguration()
            configuration.activates = true
            _ = try await NSWorkspace.shared.openApplication(at: app, configuration: configuration)
            try await Task.sleep(for: .seconds(3))
            for label in labels {
                let front = await EnvironmentProbe.frontmostTarget()
                guard case .controls(let controls, let session, _, _) = await VerifiedAXSession.open(front, runID: UUID(), budget: QuickPick.readLimit),
                      let control = controls.first(where: { $0.label == label && $0.role == "AXButton" }), let pid = front.processID else { print("EYES opening \(bundleID): no \(label)"); break }
                let start = ContinuousClock.now
                @Sendable nonisolated func since() -> Int { Int(start.duration(to: .now) / .milliseconds(1)) }
                try await session.perform(.click, control)
                let sent = since()
                let windows = Task.detached {
                    while since() < 3000 {
                        let now = await EnvironmentProbe.frontmostTarget()
                        if now.windowID != front.windowID { return since() }
                        try? await Task.sleep(for: .milliseconds(5))
                    }
                    return -1
                }
                let answers = Task.detached {
                    var log: [String] = []
                    while since() < 2500 {
                        let asked = since(), application = AXUIElementCreateApplication(pid)
                        AXUIElementSetMessagingTimeout(application, 2)
                        var window: CFTypeRef?, id = CGWindowID(0)
                        AXUIElementCopyAttributeValue(application, kAXFocusedWindowAttribute as CFString, &window)
                        if let window { id = AXQuery.windowID(window as! AXUIElement).flatMap { CGWindowID(exactly: $0) } ?? 0 }
                        let took = since() - asked
                        if took > 25 || log.last?.hasSuffix(" \(id)") != true { log.append("\(asked)+\(took) \(id)") }
                        try? await Task.sleep(for: .milliseconds(5))
                    }
                    return log
                }
                print("EYES opening \(bundleID) \(label): sent \(sent), new window listed \(await windows.value), app answers \(await answers.value) was \(front.windowID ?? 0)")
            }
        }
    }

    private func time(_ name: String, _ count: Int = 15, _ work: () async -> Void) async {
        var took = [Double]()
        for _ in 0..<count {
            let start = ContinuousClock.now
            await work()
            took.append(start.duration(to: .now) / .milliseconds(1))
        }
        took.sort()
        print("EYES   \(name.padding(toLength: 18, withPad: " ", startingAt: 0)) median \(String(format: "%6.1f", took[count / 2])) max \(String(format: "%6.1f", took[count - 1])) ms")
    }
}
