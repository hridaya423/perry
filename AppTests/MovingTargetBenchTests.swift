import ApplicationServices
import AppKit
import CryptoKit
import ImageIO
import Security
import XCTest
import PerryBrain
@testable import Perry

private struct BenchFailure: Error, CustomStringConvertible {
    let description: String
}

private func nowNanoseconds() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }

private enum BenchConfiguration: String {
    case attendedOverlay = "attended-overlay"
    case attendedDriver = "attended-driver"
    case unattended

    var unattended: Bool { self == .unattended }
    var showsCursorOverlay: Bool { self != .attendedDriver }
}

private enum BenchMode: String { case control, reaction }

private enum ReactionMatcher: String { case blob, raw }

private enum DecoySet: String { case classic, hard }

/// Everything the environment says about which bench to run, checked before any file or app is touched.
/// A key that belongs to the other mode is an error, never ignored: the control path and the reaction
/// path must not run on settings meant for each other.
private struct BenchSelection: Equatable {
    var mode: BenchMode
    var configurationNames: [String]
    var loop: String
    var gaps: [Int]
    var matcher: ReactionMatcher
    var decoySet: DecoySet
    var seed: UInt64
    var randomSeed: Bool
    var matchedControl: Bool
    var primerMilliseconds: Int?

    static func resolve(_ environment: [String: String]) throws -> BenchSelection {
        func given(_ key: String) -> String? { environment[key].flatMap { $0.isEmpty ? nil : $0 } }
        let modeName = given("PERRY_MT_MODE") ?? "control"
        guard let mode = BenchMode(rawValue: modeName) else {
            throw BenchFailure(description: "PERRY_MT_MODE must be control or reaction, not \"\(modeName)\"")
        }
        let foreign: [String]
        switch mode {
        case .control: foreign = ["PERRY_MT_GAPS", "PERRY_MT_MATCHER", "PERRY_MT_PRIMER"]
        case .reaction: foreign = ["PERRY_MT_CONFIGS", "PERRY_MT_LOOP", "PERRY_MT_MATCHED"]
        }
        for key in foreign where given(key) != nil {
            throw BenchFailure(description: "\(key) does not apply to PERRY_MT_MODE=\(mode.rawValue); unset it instead of letting it be ignored")
        }
        let decoyName = given("PERRY_MT_DECOYSET") ?? DecoySet.classic.rawValue
        guard let decoySet = DecoySet(rawValue: decoyName) else {
            throw BenchFailure(description: "PERRY_MT_DECOYSET must be classic or hard, not \"\(decoyName)\"")
        }
        if mode == .control, decoySet == .hard {
            throw BenchFailure(description: "PERRY_MT_DECOYSET=hard is for the reaction bench; the control detector accepts near-magenta and would click the decoys")
        }
        let matchedText = given("PERRY_MT_MATCHED") ?? "0"
        guard matchedText == "0" || matchedText == "1" else {
            throw BenchFailure(description: "PERRY_MT_MATCHED must be 0 or 1, not \"\(matchedText)\"")
        }
        let seedText = given("PERRY_MT_SEED") ?? (mode == .reaction ? "random" : "1")
        let randomSeed = seedText == "random"
        guard randomSeed || UInt64(seedText) != nil else {
            throw BenchFailure(description: "PERRY_MT_SEED must be a whole number or random, not \"\(seedText)\"")
        }

        var names = [BenchConfiguration.attendedOverlay.rawValue]
        var loop = BenchSettings.Loop.chain.rawValue
        var gaps = [8]
        var matcher = ReactionMatcher.blob
        var primer: Int?
        switch mode {
        case .control:
            names = (given("PERRY_MT_CONFIGS") ?? names[0]).split(separator: ",").map { String($0).trimmingCharacters(in: .whitespaces) }
            for name in names where BenchConfiguration(rawValue: name) == nil {
                throw BenchFailure(description: "PERRY_MT_CONFIGS has unknown \"\(name)\"; use attended-overlay, attended-driver or unattended")
            }
            guard !names.isEmpty else { throw BenchFailure(description: "PERRY_MT_CONFIGS is empty") }
            loop = given("PERRY_MT_LOOP") ?? loop
            guard BenchSettings.Loop(rawValue: loop) != nil else { throw BenchFailure(description: "PERRY_MT_LOOP must be chain or observe") }
        case .reaction:
            if let text = given("PERRY_MT_GAPS") {
                let parsed = text.split(separator: ",").map { Int($0.trimmingCharacters(in: .whitespaces)) }
                guard !parsed.isEmpty, parsed.allSatisfy({ ($0 ?? 0) >= 1 && ($0 ?? 0) <= 100 }) else {
                    throw BenchFailure(description: "PERRY_MT_GAPS is a comma list of down-up gaps of 1 to 100 ms, not \"\(text)\"")
                }
                gaps = parsed.compactMap { $0 }
            }
            guard Set(gaps).count == gaps.count else { throw BenchFailure(description: "PERRY_MT_GAPS repeats a gap") }
            if let text = given("PERRY_MT_MATCHER") {
                guard let value = ReactionMatcher(rawValue: text) else {
                    throw BenchFailure(description: "PERRY_MT_MATCHER must be blob or raw, not \"\(text)\"")
                }
                matcher = value
            }
            if let text = given("PERRY_MT_PRIMER") {
                guard let value = Int(text), (0...50).contains(value) else {
                    throw BenchFailure(description: "PERRY_MT_PRIMER is the primer settle in whole ms, 0 to 50, not \"\(text)\"")
                }
                primer = value
            }
            names = gaps.map { "reaction-gap\($0)" + (primer.map { "-primer\($0)" } ?? "") }
        }
        return BenchSelection(
            mode: mode, configurationNames: names, loop: loop, gaps: gaps, matcher: matcher, decoySet: decoySet,
            seed: randomSeed ? 1 : UInt64(seedText)!, randomSeed: randomSeed, matchedControl: matchedText == "1",
            primerMilliseconds: primer
        )
    }
}

private struct BenchSettings {
    enum Loop: String { case chain, observe }

    let mode: BenchMode
    let fixture: URL
    let output: URL
    let label: String
    let runs: Int
    let seconds: Double
    let seed: UInt64
    let randomSeed: Bool
    /// The signed control on the reaction path's fixture: same size, position, colours and strip.
    let matchedControl: Bool
    /// nil keeps the engine policy default; set only by --primer-ms.
    let primerMilliseconds: Int?
    let configurations: [BenchConfiguration]
    let gaps: [Int]
    let matcher: ReactionMatcher
    let decoySet: DecoySet
    let loop: Loop
    let side: Int
    let decoys: Int
    let pause: String
    let settleMilliseconds: Int
    let timeoutMilliseconds: Int

    private static let sandbox = "/build/moving-target/"

    private static func fixtureURL(_ path: String?) throws -> URL {
        guard let path, path.hasSuffix(".app"), URL(fileURLWithPath: path).standardizedFileURL.path.contains(sandbox),
              FileManager.default.fileExists(atPath: path) else {
            throw BenchFailure(description: "PERRY_MT_FIXTURE must be an existing .app under \(sandbox); scripts/lab/moving-target-bench.sh builds it")
        }
        return URL(fileURLWithPath: path)
    }

    private static func outputURL(_ path: String?) throws -> URL {
        guard let path, URL(fileURLWithPath: path).standardizedFileURL.path.contains(sandbox) else {
            throw BenchFailure(description: "PERRY_MT_OUT must be a fresh directory under \(sandbox)")
        }
        var isDirectory: ObjCBool = false
        if FileManager.default.fileExists(atPath: path, isDirectory: &isDirectory) {
            let contents = (try? FileManager.default.contentsOfDirectory(atPath: path)) ?? ["?"]
            guard isDirectory.boolValue, contents.isEmpty else {
                throw BenchFailure(description: "PERRY_MT_OUT already holds results; give each run its own directory")
            }
        }
        return URL(fileURLWithPath: path)
    }

    /// `expected` is the mode the calling test measures. Settings for the other mode skip the test, so a
    /// class-wide run never measures the wrong path; the script also checks `meta.json` for the mode it asked for.
    static func load(experimental: Bool = false, routeTiming: Bool = false, mode expected: BenchMode = .control) throws -> BenchSettings {
        let environment = ProcessInfo.processInfo.environment
        guard environment["PERRY_MT"] == "1" else {
            throw XCTSkip("Run scripts/lab/moving-target-bench.sh on the Mac mini; it sets PERRY_MT=1 and builds the fixture")
        }
        let selection = try BenchSelection.resolve(environment)
        guard selection.mode == expected else {
            throw XCTSkip("PERRY_MT_MODE=\(selection.mode.rawValue); this test measures the \(expected.rawValue) path")
        }
        func integer(_ key: String, _ fallback: Int) -> Int { Int(environment[key] ?? "") ?? fallback }
        guard selection.decoySet == .classic || integer("PERRY_MT_DECOYS", 0) >= 1 else {
            throw BenchFailure(description: "PERRY_MT_DECOYSET=hard draws nothing without PERRY_MT_DECOYS >= 1")
        }
        var outputPath = environment["PERRY_MT_OUT"]
        if experimental || routeTiming, var path = outputPath {
            while path.hasSuffix("/") { path.removeLast() }
            outputPath = path + (routeTiming ? "-route-timing" : "-experimental")
        }
        return BenchSettings(
            mode: selection.mode,
            fixture: try fixtureURL(environment["PERRY_MT_FIXTURE"]),
            output: try outputURL(outputPath),
            label: (environment["PERRY_MT_LABEL"] ?? "current-perry") + (routeTiming ? "-route-timing" : experimental ? "-experimental-push" : ""),
            runs: max(1, integer("PERRY_MT_RUNS", 10)),
            seconds: Double(max(1, integer("PERRY_MT_SECONDS", 60))),
            seed: selection.seed,
            randomSeed: selection.randomSeed,
            matchedControl: selection.matchedControl,
            primerMilliseconds: selection.primerMilliseconds,
            configurations: selection.mode == .control ? selection.configurationNames.compactMap(BenchConfiguration.init(rawValue:)) : [],
            gaps: selection.gaps,
            matcher: selection.matcher,
            decoySet: selection.decoySet,
            loop: Loop(rawValue: selection.loop) ?? .chain,
            side: max(24, integer("PERRY_MT_SIDE", 56)),
            decoys: max(0, integer("PERRY_MT_DECOYS", 0)),
            pause: environment["PERRY_MT_PAUSE"] ?? "0-0",
            settleMilliseconds: max(0, integer("PERRY_MT_SETTLE_MS", 600)),
            timeoutMilliseconds: max(1, integer("PERRY_MT_TIMEOUT_MS", 2000))
        )
    }

    /// Alternate the slot order every round so no configuration always runs first or last.
    static func counterbalanced(runs: Int, slots: Int) -> [(run: Int, slot: Int, round: Int)] {
        (0..<runs).map { run in
            let round = run / slots
            let position = run % slots
            return (run, round.isMultiple(of: 2) ? position : slots - 1 - position, round)
        }
    }

    func counterbalancedPlan() -> [(run: Int, configuration: BenchConfiguration, seed: UInt64)] {
        Self.counterbalanced(runs: runs, slots: configurations.count).map {
            ($0.run, configurations[$0.slot], seed + UInt64($0.round))
        }
    }

    func reactionConfigName(gap: Int) -> String { "reaction-gap\(gap)" + (primerMilliseconds.map { "-primer\($0)" } ?? "") }

    func reactionPlan() -> [(run: Int, gap: Int, seed: UInt64)] {
        Self.counterbalanced(runs: runs, slots: gaps.count).map { ($0.run, gaps[$0.slot], seed + UInt64($0.round)) }
    }

    /// Both paths see this fixture when it is set: it is the reaction path's by definition.
    var matchedFixture: Bool { mode == .reaction || matchedControl }

    func seedArgument(_ seed: UInt64) -> String { randomSeed ? "random" : String(seed) }
}

private final class JSONLines: @unchecked Sendable {
    private let lock = NSLock()
    private let handle: FileHandle

    init(_ url: URL) throws {
        FileManager.default.createFile(atPath: url.path, contents: nil)
        handle = try FileHandle(forWritingTo: url)
    }

    func row(_ fields: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys]) else { return }
        lock.lock()
        handle.write(data + Data([10]))
        lock.unlock()
    }

    func close() { try? handle.close() }
}

enum MovingTargetDetector {
    struct Found: Equatable {
        let x: Double
        let y: Double
        let width: Int
        let height: Int
        let pixels: Int
    }

    private static func isTarget(_ red: Int, _ green: Int, _ blue: Int) -> Bool {
        red >= 170 && blue >= 170 && green <= 110 && abs(red - blue) <= 80
    }

    static func find(in data: Data) -> Found? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
              let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        let width = image.width
        let height = image.height
        var buffer = [UInt8](repeating: 0, count: width * height * 4)
        let drew = buffer.withUnsafeMutableBytes { raw -> Bool in
            guard let context = CGContext(
                data: raw.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        guard drew else { return nil }
        return buffer.withUnsafeBufferPointer { pixels -> Found? in
            find(in: pixels, width: width, height: height)
        }
    }

    private static func find(in pixels: UnsafeBufferPointer<UInt8>, width: Int, height: Int) -> Found? {
        let stride = 4
        var minX = Int.max, minY = Int.max, maxX = -1, maxY = -1
        var y = 0
        while y < height {
            var x = 0
            while x < width {
                let index = (y * width + x) * 4
                if isTarget(Int(pixels[index]), Int(pixels[index + 1]), Int(pixels[index + 2])) {
                    minX = min(minX, x); maxX = max(maxX, x)
                    minY = min(minY, y); maxY = max(maxY, y)
                }
                x += stride
            }
            y += stride
        }
        guard maxX >= 0 else { return nil }
        let left = max(0, minX - stride), right = min(width - 1, maxX + stride)
        let top = max(0, minY - stride), bottom = min(height - 1, maxY + stride)
        var count = 0
        var exact = (minX: Int.max, minY: Int.max, maxX: -1, maxY: -1)
        for row in top...bottom {
            for column in left...right {
                let index = (row * width + column) * 4
                guard isTarget(Int(pixels[index]), Int(pixels[index + 1]), Int(pixels[index + 2])) else { continue }
                count += 1
                exact.minX = min(exact.minX, column); exact.maxX = max(exact.maxX, column)
                exact.minY = min(exact.minY, row); exact.maxY = max(exact.maxY, row)
            }
        }
        let boxWidth = exact.maxX - exact.minX + 1
        let boxHeight = exact.maxY - exact.minY + 1
        guard boxWidth >= 12, boxHeight >= 12, Double(count) / Double(boxWidth * boxHeight) >= 0.7 else { return nil }
        return Found(
            x: Double(exact.minX + exact.maxX) / 2 + 0.5,
            y: Double(exact.minY + exact.maxY) / 2 + 0.5,
            width: boxWidth, height: boxHeight, pixels: count
        )
    }
}

private struct RunReport {
    var clicks = 0
    var observes = 0
    var toolErrors = 0
    var abortReason: String?
    var experimentalSummary: [String: Any]?
    var experimentalFailures: [String] = []
    var fixture: [String: Any] = [:]
}

private func fixtureDescriptor(_ ready: [String: Any]) -> [String: Any] {
    ["colors", "id_strip", "decoy_set", "window_pt", "window_x_pt", "scale", "side", "refresh_ms"].reduce(into: [:]) { result, key in
        if let value = ready[key] { result[key] = value }
    }
}

private struct DriveSetup: Sendable {
    let host: PerryToolHost
    let context: ToolContext
    let bundleID: String
    let loop: BenchSettings.Loop
    let seconds: Double
    let pid: pid_t
    let log: JSONLines
}

final class MovingTargetBenchTests: XCTestCase {
    private static let bundleID = "dev.perry.moving-target"

    func testMovingTargetLatency() async throws {
        try await bench(try BenchSettings.load(), experiment: nil)
    }

    /// Opt-in comparison against the experimental driver with pushed frames. Same fixture, same
    /// tools and same live channel; only the executable and its launch-time subscription differ.
    func testMovingTargetLatencyExperimentalPush() async throws {
        let experiment = try ExperimentalPushDriver.load()
        try await bench(try BenchSettings.load(experimental: true), experiment: experiment)
    }

    /// Route and primer ground truth: the experimental push run, with the timing build of the experimental driver
    /// (`build/cua-experimental/out-timing/cua-driver`, named by PERRY_MT_ROUTE_TIMING_SHA256) writing its marks to
    /// `run-NN.route-timing.jsonl` next to each fixture log. Run it through scripts/lab/cua-experimental-route-timing.sh.
    func testMovingTargetRouteTiming() async throws {
        let experiment = try ExperimentalPushDriver.loadRouteTiming()
        try await bench(try BenchSettings.load(routeTiming: true), experiment: experiment)
    }

    /// The reaction path: the selected window drives the decision and the input, with no tool call in between.
    /// Skips unless PERRY_MT_MODE=reaction, which is what `moving-target-bench.sh --reaction` sets.
    func testMovingTargetReaction() async throws {
        try await reactionBench(try BenchSettings.load(mode: .reaction))
    }

    private func bench(_ settings: BenchSettings, experiment: ExperimentalPushDriver?) async throws {
        XCTAssertTrue(AXIsProcessTrusted(), "Grant Accessibility to Perry on this Mac before running the bench")
        XCTAssertTrue(CGPreflightScreenCaptureAccess(), "Grant Screen Recording to Perry on this Mac before running the bench")
        guard AXIsProcessTrusted(), CGPreflightScreenCaptureAccess() else { return }
        try FileManager.default.createDirectory(at: settings.output, withIntermediateDirectories: true)

        var runs: [[String: Any]] = []
        var failures: [String] = []
        for step in settings.counterbalancedPlan() {
            let name = String(format: "run-%02d", step.run)
            let fixtureLog = settings.output.appendingPathComponent("\(name).fixture.jsonl")
            let harnessLog = settings.output.appendingPathComponent("\(name).harness.jsonl")
            var entry: [String: Any] = [
                "run": step.run, "config": step.configuration.rawValue, "seed": step.seed,
                "fixture_log": fixtureLog.lastPathComponent, "harness_log": harnessLog.lastPathComponent,
            ]
            do {
                let report = try await runOnce(
                    settings, step.configuration, step.seed, fixtureLog: fixtureLog, harnessLog: harnessLog, experiment: experiment
                )
                entry["fixture"] = report.fixture
                entry["clicks"] = report.clicks
                entry["observes"] = report.observes
                entry["tool_errors"] = report.toolErrors
                entry["status"] = report.abortReason.map { "aborted: \($0)" }
                    ?? (report.experimentalFailures.isEmpty ? "ok" : "failed: experimental driver")
                if let reason = report.abortReason { failures.append("\(name): \(reason)") }
                for problem in report.experimentalFailures { failures.append("\(name): \(problem)") }
                if let summary = report.experimentalSummary { entry["experimental"] = summary }
                if experiment?.routeTiming == true {
                    let timing = Self.routeTimingLog(for: fixtureLog)
                    let rows = Self.rows(timing)
                    let clickIDs = Set(rows.compactMap { $0["click"] as? Int }.filter { $0 > 0 })
                    entry["route_timing_log"] = timing.lastPathComponent
                    entry["route_timing_marks"] = rows.count
                    entry["route_timing_clicks"] = clickIDs.count
                    entry["clock_offset_ns"] = Self.clockOffsetNanoseconds()
                    if rows.isEmpty { failures.append("\(name): the driver wrote no route timing marks to \(timing.lastPathComponent)") }
                }
                let hits = Self.rows(fixtureLog).filter { $0["e"] as? String == "hit" }.count
                entry["hits"] = hits
                if hits == 0 { failures.append("\(name): the fixture accepted no click; is its window visible and in front?") }
            } catch {
                entry["status"] = "failed: \(error)"
                failures.append("\(name): \(error)")
            }
            runs.append(entry)
            try writeMeta(settings, runs: runs, experiment: experiment)
        }
        print("moving-target: results in \(settings.output.path)")
        XCTAssertTrue(failures.isEmpty, failures.joined(separator: "\n"))
    }

    private func writeMeta(_ settings: BenchSettings, runs: [[String: Any]], experiment: ExperimentalPushDriver?) throws {
        let process = ProcessInfo.processInfo
        var meta: [String: Any] = [
            "label": settings.label,
            "mode": settings.mode.rawValue,
            "matched_control": settings.matchedControl,
            "fixture_options": settings.matchedFixture ? "decoyset idstrip=1 colors=device left=250 width=540" : "default",
            "loop": settings.mode == .reaction ? "reaction" : settings.loop.rawValue,
            "seconds": settings.seconds,
            "timeout_ms": settings.timeoutMilliseconds,
            "side": settings.side,
            "decoys": settings.decoys,
            "pause": settings.pause,
            "base_seed": settings.randomSeed ? "random" : String(settings.seed),
            "configs": settings.mode == .reaction ? settings.gaps.map(settings.reactionConfigName) : settings.configurations.map(\.rawValue),
            "os": process.operatingSystemVersionString,
            "host": process.environment["PERRY_MT_HOST"] ?? "unknown",
            "low_power_mode": process.isLowPowerModeEnabled,
            "runs": runs,
        ]
        if let experiment {
            meta["experimental_driver"] = ["sha256": experiment.sha256, "path": experiment.executable.path]
            if experiment.routeTiming { meta["route_timing"] = ["env": "CUA_DRIVER_ROUTE_TIMING_LOG", "logs": "run-NN.route-timing.jsonl"] }
        }
        if settings.mode == .reaction {
            meta["reaction"] = [
                "matcher": settings.matcher.rawValue, "decoy_set": settings.decoySet.rawValue, "gaps_ms": settings.gaps,
                "colors": "device", "id_strip": true, "tolerance": Self.reactionTolerance,
                "policy": [
                    "rearm": "afterQuietFrame", "effect": "targetGone", "effect_deadline_ms": 300, "max_actions": Self.reactionBudget(settings),
                    "primer_settle_ms": Double(Self.primerSettle(settings).nanoseconds) / 1e6, "primer_explicit": settings.primerMilliseconds != nil,
                ] as [String: Any],
                "engine": "PerryReactionEngine", "route": Self.reactionRoute, "cua_driver": "none",
            ] as [String: Any]
        }
        let data = try JSONSerialization.data(withJSONObject: meta, options: [.prettyPrinted, .sortedKeys])
        try data.write(to: settings.output.appendingPathComponent("meta.json"))
    }

    private static func rows(_ url: URL) -> [[String: Any]] {
        ((try? String(contentsOf: url, encoding: .utf8)) ?? "").split(separator: "\n").compactMap {
            (try? JSONSerialization.jsonObject(with: Data($0.utf8))) as? [String: Any]
        }
    }

    private struct LaunchedFixture {
        let app: NSRunningApplication
        let pid: pid_t
        let window: Int64
        let ready: [String: Any]
    }

    private func launchFixture(_ settings: BenchSettings, seed: UInt64, log: URL) async throws -> LaunchedFixture {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        configuration.createsNewApplicationInstance = true
        var arguments = [
            log.path, settings.seedArgument(seed), "side=\(settings.side)", "decoys=\(settings.decoys)", "pause=\(settings.pause)",
        ]
        if settings.matchedFixture {
            arguments += ["decoyset=\(settings.decoySet.rawValue)", "idstrip=1", "colors=device", "left=250", "width=540"]
        }
        configuration.arguments = arguments
        let app = try await NSWorkspace.shared.openApplication(at: settings.fixture, configuration: configuration)
        let deadline = Date().addingTimeInterval(10)
        while Date() < deadline {
            if let ready = Self.rows(log).first(where: { $0["e"] as? String == "ready" }),
               let pid = ready["pid"] as? Int, let window = ready["window"] as? Int {
                if settings.matchedFixture {
                    guard ready["id_strip"] as? Bool == true, ready["colors"] as? String == "device",
                          ready["decoy_set"] as? String == settings.decoySet.rawValue,
                          (ready["window_pt"] as? [Double])?.first == 540 else {
                        app.forceTerminate()
                        throw BenchFailure(description: "the fixture did not apply the matched options (idstrip, colors, decoyset, width); its ready row says \(ready)")
                    }
                }
                return LaunchedFixture(app: app, pid: pid_t(pid), window: Int64(window), ready: ready)
            }
            try await Task.sleep(for: .milliseconds(50))
        }
        app.forceTerminate()
        throw BenchFailure(description: "the fixture never became ready; build it with scripts/lab/moving-target-fixture/build.sh")
    }

    private func bringToFront(_ app: NSRunningApplication, settleMilliseconds: Int) async throws {
        let frontDeadline = Date().addingTimeInterval(5)
        while !app.isActive, Date() < frontDeadline {
            app.activate()
            try await Task.sleep(for: .milliseconds(100))
        }
        guard app.isActive else { throw BenchFailure(description: "the fixture would not come to the front") }
        try await Task.sleep(for: .milliseconds(settleMilliseconds))
    }

    private func runOnce(
        _ settings: BenchSettings, _ configuration: BenchConfiguration, _ seed: UInt64,
        fixtureLog: URL, harnessLog: URL, experiment: ExperimentalPushDriver?
    ) async throws -> RunReport {
        let launched = try await launchFixture(settings, seed: seed, log: fixtureLog)
        let (app, pid, window) = (launched.app, launched.pid, launched.window)
        defer { app.forceTerminate() }
        try await bringToFront(app, settleMilliseconds: settings.settleMilliseconds)

        let tally = PushTally()
        let timingLog = experiment?.routeTiming == true ? Self.routeTimingLog(for: fixtureLog) : nil
        let service = experiment.map {
            ScreenWorkerService(
                configuration: $0.production,
                liveLauncher: $0.launcher(processID: pid, window: window, tally: tally, timingLog: timingLog)
            )
        } ?? ScreenWorkerService()
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        var actuation: (@Sendable (CGPoint, String?) -> Void)?
        if configuration.showsCursorOverlay { actuation = { _, _ in } }
        let screenTools = ScreenTools(workers: service, lease: lease, observations: observations).executors
        let uiTools = UITools(workers: service, lease: lease, observations: observations, onActuation: actuation).executors
        let host = PerryToolHost(executors: screenTools + uiTools)
        let context = ToolContext(surface: .agent, runID: UUID(), unattended: configuration.unattended)
        observations.setTarget(ScreenTargetHint(bundleID: Self.bundleID, processID: pid, windowID: window), runID: context.runID)
        let log = try JSONLines(harnessLog)
        defer { log.close() }
        let setup = DriveSetup(
            host: host, context: context, bundleID: Self.bundleID, loop: settings.loop,
            seconds: settings.seconds, pid: pid, log: log
        )

        var report = RunReport()
        do {
            report = try await service.withWorker(scope: .foreground, resources: []) { worker in
                lease.set(worker, for: setup.context.runID)
                defer { lease.set(nil, for: setup.context.runID) }
                return await Self.drive(setup)
            }
        } catch {
            report.abortReason = "worker: \(error)"
        }
        try? await service.shutdown()
        report.fixture = fixtureDescriptor(launched.ready)
        if experiment != nil {
            tally.finish(&report, window: window)
            log.row(["e": "push_summary"].merging(report.experimentalSummary ?? [:]) { _, new in new })
        }
        return report
    }

    private static func routeTimingLog(for fixtureLog: URL) -> URL {
        let name = fixtureLog.lastPathComponent.replacingOccurrences(of: ".fixture.jsonl", with: ".route-timing.jsonl")
        return fixtureLog.deletingLastPathComponent().appendingPathComponent(name)
    }

    /// Wall clock minus CLOCK_UPTIME_RAW, from the tightest of nine back-to-back reads. The driver stamps its timing
    /// marks on the wall clock and the fixture stamps hits on the uptime clock; this joins them.
    private static func clockOffsetNanoseconds() -> Int64 {
        var best: (gap: UInt64, offset: Int64)?
        for _ in 0..<9 {
            let before = nowNanoseconds()
            let wall = clock_gettime_nsec_np(CLOCK_REALTIME)
            let after = nowNanoseconds()
            let gap = after - before
            if best == nil || gap < best!.gap {
                best = (gap, Int64(bitPattern: wall) - Int64(bitPattern: before / 2 + after / 2))
            }
        }
        return best?.offset ?? 0
    }

    private static func image(in result: ToolResult) -> Data? {
        for part in result.content {
            if case .image(let data, _) = part { return data }
        }
        return nil
    }

    private static func message(_ result: ToolResult) -> String {
        for part in result.content {
            if case .text(let text) = part { return String(text.prefix(160)) }
        }
        return ""
    }

    private static func drive(_ setup: DriveSetup) async -> RunReport {
        var report = RunReport()
        var consecutiveErrors = 0
        var calls = 0

        func call(_ name: String, _ arguments: JSONValue) async -> (result: ToolResult, started: UInt64, finished: UInt64) {
            calls += 1
            let started = nowNanoseconds()
            let result = await setup.host.handle(ToolCall(id: "\(name)-\(calls)", name: name, arguments: arguments), context: setup.context)
            return (result, started, nowNanoseconds())
        }

        func observe() async -> Data? {
            let outcome = await call("screen.observe", .object([:]))
            report.observes += 1
            let data = image(in: outcome.result)
            var row: [String: Any] = [
                "e": "observe", "start_ns": outcome.started, "end_ns": outcome.finished,
                "error": outcome.result.isError, "image": data != nil,
            ]
            if outcome.result.isError { row["message"] = message(outcome.result) }
            setup.log.row(row)
            if outcome.result.isError || data == nil {
                report.toolErrors += 1
                consecutiveErrors += 1
            } else {
                consecutiveErrors = 0
            }
            return data
        }

        let go = nowNanoseconds()
        setup.log.row(["e": "start", "t_ns": go, "loop": setup.loop.rawValue, "pid": Int(setup.pid)])
        kill(setup.pid, SIGUSR1)
        let deadline = go + UInt64(setup.seconds * 1_000_000_000)
        var frame = await observe()
        while nowNanoseconds() < deadline {
            if consecutiveErrors >= 10 {
                report.abortReason = "ten tool errors in a row; see \(setup.log)"
                break
            }
            guard let current = frame else {
                frame = await observe()
                continue
            }
            let detectStart = nowNanoseconds()
            let found = MovingTargetDetector.find(in: current)
            let detectEnd = nowNanoseconds()
            setup.log.row([
                "e": "detect", "start_ns": detectStart, "end_ns": detectEnd, "found": found != nil,
                "x": found?.x ?? NSNull(), "y": found?.y ?? NSNull(),
            ])
            guard let found else {
                frame = await observe()
                continue
            }
            let outcome = await call("ui.click", .object([
                "x": .number(found.x), "y": .number(found.y), "bundleID": .string(setup.bundleID),
            ]))
            report.clicks += 1
            var row: [String: Any] = [
                "e": "click", "start_ns": outcome.started, "end_ns": outcome.finished,
                "x": found.x, "y": found.y, "error": outcome.result.isError,
            ]
            if outcome.result.isError {
                row["message"] = message(outcome.result)
                report.toolErrors += 1
                consecutiveErrors += 1
            } else {
                consecutiveErrors = 0
            }
            setup.log.row(row)
            if setup.loop == .chain, !outcome.result.isError, let next = image(in: outcome.result) {
                frame = next
            } else {
                frame = await observe()
            }
        }
        setup.log.row(["e": "end", "t_ns": nowNanoseconds()])
        return report
    }
}

private final class PushTally: @unchecked Sendable {
    static let eventLimit = 50_000
    static let methodLimit = 16

    private let lock = NSLock()
    private var launches = 0
    private var subscribed = false
    private var subscribeFailure: String?
    private var events = 0
    private var truncated = false
    private var frames = 0
    private var wrongWindow = 0
    private var notDisplayOnly = 0
    private var regressions = 0
    private var lastSequence: Double?
    private var firstFrameNanoseconds: UInt64?
    private var otherNotifications: [String: Int] = [:]
    private var observeCalls = 0
    private var actCalls = 0
    private var callErrors = 0
    private var errorDetails: [String] = []
    private var expectedWindow: Int64?

    func launched() -> Int { lock.withLock { launches += 1; return launches } }

    func setWindow(_ window: Int64) { lock.withLock { expectedWindow = window } }

    func confirmSubscription() { lock.withLock { subscribed = true } }

    func failSubscription(_ reason: String) { lock.withLock { subscribeFailure = reason } }

    func noteCall(isAction: Bool) { lock.withLock { if isAction { actCalls += 1 } else { observeCalls += 1 } } }

    func noteCallError(_ detail: String) {
        lock.withLock {
            callErrors += 1
            if errorDetails.count < 8 { errorDetails.append(String(detail.prefix(300))) }
        }
    }

    func noteDetail(_ detail: String) {
        lock.withLock { if errorDetails.count < 8 { errorDetails.append(String(detail.prefix(300))) } }
    }

    func note(_ notification: JSONRPCNotification) -> Bool {
        lock.withLock {
            events += 1
            if events >= Self.eventLimit { truncated = true }
            if notification.method == "notifications/cua/frame" {
                frames += 1
                if firstFrameNanoseconds == nil { firstFrameNanoseconds = nowNanoseconds() }
                let params = notification.params
                if params["display_only"]?.boolValue != true { notDisplayOnly += 1 }
                if let window = params["window"]?.doubleValue, let expected = expectedWindow, Int64(window) != expected {
                    wrongWindow += 1
                }
                if let sequence = params["sequence"]?.doubleValue {
                    if let last = lastSequence, sequence <= last { regressions += 1 }
                    lastSequence = sequence
                }
            } else if otherNotifications[notification.method] != nil || otherNotifications.count < Self.methodLimit {
                otherNotifications[notification.method, default: 0] += 1
            }
            return !truncated
        }
    }

    func finish(_ report: inout RunReport, window: Int64) {
        lock.withLock {
            var problems: [String] = []
            if launches != 1 { problems.append("the experimental driver launched \(launches) times, expected 1; that is a respawn or a fallback") }
            if let subscribeFailure {
                problems.append("resources/subscribe with ai.cua/push failed: \(subscribeFailure)")
            } else if !subscribed {
                problems.append("the push subscription was never confirmed")
            }
            if frames == 0 { problems.append("no pushed frames arrived") }
            if notDisplayOnly > 0 { problems.append("\(notDisplayOnly) pushed frames were not display_only") }
            if wrongWindow > 0 { problems.append("\(wrongWindow) pushed frames named a window other than \(window)") }
            if regressions > 0 { problems.append("\(regressions) pushed frames had a non-increasing sequence") }
            if callErrors > 0 { problems.append("\(callErrors) live driver calls failed: \(errorDetails.joined(separator: " | "))") }
            else if !errorDetails.isEmpty { problems.append("the driver reported: \(errorDetails.joined(separator: " | "))") }
            if observeCalls != report.observes || actCalls != report.clicks {
                problems.append("live driver calls (observe \(observeCalls), act \(actCalls)) differ from tool calls (observe \(report.observes), click \(report.clicks)); a call fell back")
            }
            report.experimentalFailures = problems
            let summary: [String: Any] = [
                "subscribed": subscribed, "push_frames": frames, "events_drained": events, "drain_truncated": truncated,
                "other_notifications": otherNotifications, "live_observe_calls": observeCalls, "live_act_calls": actCalls,
                "live_call_errors": callErrors, "error_details": errorDetails, "launches": launches, "first_frame_ns": firstFrameNanoseconds ?? NSNull(),
            ]
            report.experimentalSummary = summary
            print("moving-target experimental: subscribed=\(subscribed) frames=\(frames) events=\(events) launches=\(launches) live observe/act=\(observeCalls)/\(actCalls)")
        }
    }
}

private actor ExperimentalPushChannel: CuaLiveChannel {
    private static let subscribeTimeout = Duration.seconds(5)

    private let inner: CuaLiveProcessChannel
    private let tally: PushTally
    private var drain: Task<Void, Never>?

    init(inner: CuaLiveProcessChannel, tally: PushTally) {
        self.inner = inner
        self.tally = tally
    }

    func initialize() async throws -> CuaLiveHandshake {
        let handshake = try await inner.initialize()
        let events = await inner.debugEvents()
        let tally = tally
        drain = Task {
            for await event in events {
                guard !Task.isCancelled else { break }
                if case .notification(let notification) = event, !tally.note(notification) { break }
            }
        }
        do {
            let reply = try await inner.debugRequest("resources/subscribe", params: .object([
                "uri": .string("cua://live/preview"),
                "_meta": .object(["ai.cua/push": .bool(true)]),
            ]), timeout: Self.subscribeTimeout)
            guard reply.objectValue?.isEmpty == true else {
                throw BenchFailure(description: "resources/subscribe replied with \(reply), expected {}")
            }
            tally.confirmSubscription()
        } catch {
            tally.failSubscription("\(error)")
            throw error
        }
        return handshake
    }

    func computer(_ arguments: JSONValue, timeout: Duration) async throws -> JSONValue {
        tally.noteCall(isAction: arguments["actions"] != nil)
        let isAction = arguments["actions"] != nil
        do {
            let reply = try await inner.computer(arguments, timeout: timeout)
            let view = reply["_meta"]?["ai.cua/live"]?["view"]
            let texts = (reply["content"]?.arrayValue ?? []).compactMap { $0["text"]?.stringValue }
            if reply["isError"]?.boolValue == true || (!isAction && (view == nil || view == .null)) {
                tally.noteDetail("\(isAction ? "act" : "observe") reply without a view: \(texts.first.map { String($0.prefix(240)) } ?? "no text")")
            }
            return reply
        } catch {
            tally.noteCallError("\(isAction ? "act" : "observe") \(type(of: error)): \(error)")
            throw error
        }
    }

    func signalStop() async { await inner.signalStop() }

    func terminate() async throws {
        drain?.cancel()
        try await inner.terminate()
    }
}

private struct ExperimentalPushDriver: Sendable {
    static let bundleID = "dev.perry.moving-target"

    let executable: URL
    let sha256: String
    let production: CuaDriverConfiguration
    var routeTiming = false

    /// The timing build of the experimental driver, by explicit digest. It is a different binary from `load()`'s.
    static func loadRouteTiming() throws -> ExperimentalPushDriver {
        guard let expected = ProcessInfo.processInfo.environment["PERRY_MT_ROUTE_TIMING_SHA256"], !expected.isEmpty else {
            throw XCTSkip("Set PERRY_MT_ROUTE_TIMING_SHA256 on the Mac mini to time the instrumented experimental driver")
        }
        let sha256 = expected.lowercased()
        guard sha256.count == 64, sha256.allSatisfy(\.isHexDigit) else {
            throw BenchFailure(description: "PERRY_MT_ROUTE_TIMING_SHA256 must be 64 hex digits")
        }
        let executable = try verifiedExecutable(sha256: sha256, relativePath: timingPath)
        guard try Data(contentsOf: executable, options: .mappedIfSafe).range(of: Data("CUA_DRIVER_ROUTE_TIMING_LOG".utf8)) != nil else {
            throw BenchFailure(description: "\(executable.path) has no route timing marks; build it with PERRY_CUA_TIMING=1")
        }
        guard let production = CuaDriverConfiguration.discoverWithInstalledApps() else {
            throw BenchFailure(description: "the bundled driver is needed to resolve windows and was not found")
        }
        return ExperimentalPushDriver(executable: executable, sha256: sha256, production: production, routeTiming: true)
    }

    static let timingPath = "build/cua-experimental/out-timing/cua-driver"

    static func load() throws -> ExperimentalPushDriver {
        guard let expected = ProcessInfo.processInfo.environment["PERRY_MT_EXPERIMENTAL_SHA256"], !expected.isEmpty else {
            throw XCTSkip("Set PERRY_MT_EXPERIMENTAL_SHA256 on the Mac mini to compare the experimental driver")
        }
        let sha256 = expected.lowercased()
        guard sha256.count == 64, sha256.allSatisfy(\.isHexDigit) else {
            throw BenchFailure(description: "PERRY_MT_EXPERIMENTAL_SHA256 must be 64 hex digits")
        }
        let executable = try verifiedExecutable(sha256: sha256)
        guard let production = CuaDriverConfiguration.discoverWithInstalledApps() else {
            throw BenchFailure(description: "the bundled driver is needed to resolve windows and was not found")
        }
        return ExperimentalPushDriver(executable: executable, sha256: sha256, production: production)
    }

    static func verifiedExecutable(
        sha256 expected: String, relativePath: String = "build/cua-experimental/out/cua-driver", file: String = #filePath
    ) throws -> URL {
        let root = URL(fileURLWithPath: file).deletingLastPathComponent().deletingLastPathComponent()
        let url = root.appendingPathComponent(relativePath)
        let values = try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
        guard values.isRegularFile == true, values.isSymbolicLink != true,
              FileManager.default.isExecutableFile(atPath: url.path) else {
            throw BenchFailure(description: "\(url.path) must be a regular executable file, not a link")
        }
        let digest = SHA256.hash(data: try Data(contentsOf: url, options: .mappedIfSafe))
            .map { String(format: "%02x", $0) }.joined()
        guard digest == expected else {
            throw BenchFailure(description: "\(url.path) has SHA-256 \(digest), expected \(expected)")
        }
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(url as CFURL, SecCSFlags(), &code) == errSecSuccess, let code else {
            throw BenchFailure(description: "\(url.path) is not signed code")
        }
        var failure: Unmanaged<CFError>?
        let flags = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures | kSecCSCheckNestedCode)
        guard SecStaticCodeCheckValidityWithErrors(code, flags, nil, &failure) == errSecSuccess else {
            let reason = failure?.takeRetainedValue().localizedDescription ?? "unknown"
            throw BenchFailure(description: "strict signature validation failed for \(url.path): \(reason)")
        }
        return url
    }

    /// The production live manifest plus the two cursor tools the experimental driver calls itself.
    /// The grants exist only in this test's manifest copy; the launcher still pins the fixture PID and window.
    private static func manifest(hostBundleID: String, target: ScreenWindowTarget) throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-mt-experimental", isDirectory: true)
        guard let url = CuaCapabilityManifest.materializeLive(
            into: directory, hostBundleID: hostBundleID, targetBundleID: target.bundleID
        ) else {
            throw ScreenLiveError.unavailable("this app isn’t allowed for live control")
        }
        var yaml = try String(contentsOf: url, encoding: .utf8)
        let marker = "allow:\n  tools:\n"
        guard let range = yaml.range(of: marker) else {
            try? FileManager.default.removeItem(at: url)
            throw BenchFailure(description: "the live manifest has no allow list to extend")
        }
        yaml.insert(contentsOf: "    - set_agent_cursor_enabled\n    - set_agent_cursor_motion\n", at: range.upperBound)
        try yaml.write(to: url, atomically: true, encoding: .utf8)
        return url
    }

    func launcher(processID: pid_t, window: Int64, tally: PushTally, timingLog: URL? = nil) -> CuaLiveController.Launcher {
        tally.setWindow(window)
        let executable = executable, sha256 = sha256, hostBundleID = production.hostBundleID
        let relativePath = routeTiming ? Self.timingPath : "build/cua-experimental/out/cua-driver"
        return { target in
            guard target.bundleID == Self.bundleID, target.processID == processID, target.windowID == window,
                  NSRunningApplication(processIdentifier: processID)?.bundleIdentifier == Self.bundleID else {
                throw ScreenLiveError.unavailable("the experimental driver may only control the moving-target fixture")
            }
            guard tally.launched() == 1 else {
                throw ScreenLiveError.unavailable("the experimental driver may launch once per run")
            }
            _ = try Self.verifiedExecutable(sha256: sha256, relativePath: relativePath)
            let manifest = try Self.manifest(hostBundleID: hostBundleID, target: target)
            let configuration = CuaDriverConfiguration(
                executableURL: executable, capabilityManifestURL: manifest, hostBundleID: hostBundleID
            )
            let inner: CuaLiveProcessChannel
            if let timingLog {
                inner = try await CuaLiveProcessChannel.launchRouteTimed(
                    configuration: configuration, processID: target.processID, manifestURL: manifest, timingLog: timingLog
                )
            } else {
                inner = try await CuaLiveProcessChannel.launch(
                    configuration: configuration, processID: target.processID, manifestURL: manifest
                )
            }
            return ExperimentalPushChannel(inner: inner, tally: tally)
        }
    }
}

// MARK: - Reaction path

/// Nearest-rank percentile, the same rule the report uses.
private func nearestRank(_ samples: [Double], _ fraction: Double) -> Double? {
    guard !samples.isEmpty else { return nil }
    let ordered = samples.sorted()
    return ordered[max(0, Int((fraction * Double(ordered.count)).rounded(.up)) - 1)]
}

private func latencySummary(_ samples: [Double]) -> [String: Any] {
    guard !samples.isEmpty else { return ["n": 0] }
    return [
        "n": samples.count, "p50": nearestRank(samples, 0.5)!, "p95": nearestRank(samples, 0.95)!,
        "min": samples.min()!, "max": samples.max()!,
    ]
}

/// The pixels of one target-coloured filled square, found in a raw BGRA buffer with no image decode.
/// It finds every significant blob, not the first: one valid square is a match, two blobs are ambiguous
/// (a decoy the colour test cannot tell from the target), and a lone blob of the wrong size is nothing.
/// Boxes live in a stack buffer. The bench builds Debug and `@_optimize(speed)` does nothing there (measured:
/// 4.8 ms either way on a 1600x1256 frame, 0.26 ms optimised), so the cost is cut by doing less: raw pointers
/// with wrapping arithmetic, and a coarse scan stride of a sixth of the smallest accepted side (4 to 16 px)
/// instead of a fixed 4. A blob smaller than the stride can be missed; that is noise, not a second target.
private struct RawBlobFinder: Sendable {
    struct Blob: Equatable {
        let centerX: Double
        let centerY: Double
        let width: Int
        let height: Int
    }

    enum Outcome: Equatable {
        case none
        case ambiguous
        case found(Blob)
    }

    let red: Int
    let green: Int
    let blue: Int
    let tolerance: Int
    let minSide: Int
    let maxSide: Int

    fileprivate struct Box {
        var left: Int
        var top: Int
        var right: Int
        var bottom: Int
    }

    fileprivate struct Plane {
        let base: UnsafePointer<UInt8>
        let bytesPerRow: Int
        let width: Int
        let height: Int
        let red: Int
        let green: Int
        let blue: Int
        let tolerance: Int

        @inline(__always)
        func hit(_ x: Int, _ y: Int) -> Bool {
            let pixel = base + (y &* bytesPerRow &+ x &* 4)
            let dr = Int(pixel[2]) &- red, dg = Int(pixel[1]) &- green, db = Int(pixel[0]) &- blue
            return (dr < 0 ? 0 &- dr : dr) <= tolerance && (dg < 0 ? 0 &- dg : dg) <= tolerance && (db < 0 ? 0 &- db : db) <= tolerance
        }

        func runX(_ y: Int, _ x: Int) -> (Int, Int) {
            var low = x, high = x
            while low > 0, hit(low &- 1, y) { low &-= 1 }
            while high < width &- 1, hit(high &+ 1, y) { high &+= 1 }
            return (low, high)
        }

        func runY(_ x: Int, _ y: Int) -> (Int, Int) {
            var low = y, high = y
            while low > 0, hit(x, low &- 1) { low &-= 1 }
            while high < height &- 1, hit(x, high &+ 1) { high &+= 1 }
            return (low, high)
        }
    }

    private static let capacity = 8

    func find(_ p: UnsafeBufferPointer<UInt8>, width: Int, height: Int, bytesPerRow: Int) -> Outcome {
        guard width > 0, height > 0, bytesPerRow >= width * 4, let base = p.baseAddress,
              p.count >= (height - 1) * bytesPerRow + width * 4 else { return .none }
        let plane = Plane(
            base: base, bytesPerRow: bytesPerRow, width: width, height: height,
            red: red, green: green, blue: blue, tolerance: tolerance
        )
        let sides = (minSide, maxSide, max(4, min(16, minSide / 6)))
        return withUnsafeTemporaryAllocation(of: Box.self, capacity: Self.capacity) { boxes in
            Self.scan(plane, boxes, sides.0, sides.1, sides.2)
        }
    }

    fileprivate static func scan(_ plane: Plane, _ boxes: UnsafeMutableBufferPointer<Box>, _ minSide: Int, _ maxSide: Int, _ coarse: Int) -> Outcome {
        var count = 0
        var y = 0
        while y < plane.height {
            var x = 0
            while x < plane.width {
                var covered = false
                var index = 0
                while index < count {
                    let box = boxes[index]
                    if x >= box.left &- 6, x <= box.right &+ 6, y >= box.top &- 6, y <= box.bottom &+ 6 {
                        covered = true
                        x = box.right &+ 7
                        break
                    }
                    index &+= 1
                }
                if covered { continue }
                if plane.hit(x, y) {
                    if count == capacity { return .ambiguous }
                    let (l1, r1) = plane.runX(y, x)
                    let column = (l1 &+ r1) / 2
                    let (top, bottom) = plane.runY(column, y)
                    let (left, right) = plane.runX((top &+ bottom) / 2, column)
                    boxes[count] = Box(left: left, top: top, right: right, bottom: bottom)
                    count &+= 1
                }
                x &+= coarse
            }
            y &+= coarse
        }
        var significant = 0
        var chosen = 0
        var index = 0
        while index < count {
            let box = boxes[index]
            if (box.right &- box.left &+ 1) &* (box.bottom &- box.top &+ 1) >= 32 {
                significant &+= 1
                chosen = index
            }
            index &+= 1
        }
        guard significant > 0 else { return .none }
        guard significant == 1 else { return .ambiguous }
        let box = boxes[chosen]
        let w = box.right &- box.left &+ 1
        let h = box.bottom &- box.top &+ 1
        guard w >= minSide, w <= maxSide, h >= minSide, h <= maxSide,
              Double(max(w, h)) / Double(min(w, h)) <= 1.35 else { return .none }
        var filled = 0, sampled = 0
        var row = box.top
        while row <= box.bottom {
            var column = box.left
            while column <= box.right {
                sampled &+= 1
                if plane.hit(column, row) { filled &+= 1 }
                column &+= 3
            }
            row &+= 3
        }
        guard Double(filled) / Double(sampled) >= 0.9 else { return .none }
        return .found(RawBlobFinder.Blob(
            centerX: Double(box.left &+ box.right &+ 1) / 2, centerY: Double(box.top &+ box.bottom &+ 1) / 2, width: w, height: h
        ))
    }
}

/// DIAGNOSTIC ONLY. The fixture's frame identity strip lets the log tie a frame to a fixture target. No
/// match, refusal, identity, rearm or click may read it. 17 cells of 6 pt from x = 8 pt, centred 8 pt above the bottom edge.
/// A black cell is 1. Cell 0 and cell 16 are sync (black). Cells 1...12 are the id, low bit first (mod 4096).
/// Cells 13...15 are id % 7, low bit first. Anything else reads as no id.
private enum FrameStrip {
    static let cells = 17
    static let cellPoints = 6.0
    static let originPoints = 8.0
    static let centerAboveBottomPoints = 8.0

    static func bits(for id: Int) -> [Bool] {
        let value = id & 0xFFF
        let check = value % 7
        return [true] + (0..<12).map { (value >> $0) & 1 == 1 } + (0..<3).map { (check >> $0) & 1 == 1 } + [true]
    }

    static func decode(_ p: UnsafeBufferPointer<UInt8>, width: Int, height: Int, bytesPerRow: Int, scale: Double) -> Int? {
        guard width > 0, height > 0, scale > 0, bytesPerRow >= width * 4, p.baseAddress != nil,
              p.count >= (height - 1) * bytesPerRow + width * 4 else { return nil }
        let y = height - Int((centerAboveBottomPoints * scale).rounded())
        guard y >= 0, y < height else { return nil }
        var bits = [Bool](repeating: false, count: cells)
        for cell in 0..<cells {
            let x = Int(((originPoints + cellPoints * Double(cell) + cellPoints / 2) * scale).rounded())
            guard x >= 0, x < width else { return nil }
            let i = y * bytesPerRow + x * 4
            bits[cell] = p[i] < 96 && p[i + 1] < 96 && p[i + 2] < 96
        }
        guard bits[0], bits[cells - 1] else { return nil }
        var value = 0
        for bit in 0..<12 where bits[1 + bit] { value |= 1 << bit }
        var check = 0
        for bit in 0..<3 where bits[13 + bit] { check |= 1 << bit }
        return check == value % 7 ? value : nil
    }
}

private final class ReactionProbe: @unchecked Sendable {
    struct Row {
        let sequence: UInt64
        let receivedNs: UInt64
        let displayNs: UInt64
        let id: Int
        let found: Bool
        let unique: Bool
    }

    typealias Snapshot = (rows: [Row], stripInvalid: Int, decisions: Int, overflowed: Bool)

    private let lock = NSLock()
    private let capacity: Int
    private var rows: [Row] = []
    private var lastID = -2
    private var stripInvalid = 0
    private var decisions = 0
    private var overflowed = false

    init(capacity: Int) {
        self.capacity = capacity
        rows.reserveCapacity(capacity)
    }

    /// One row when the strip id changes and one per frame that matched; blank repeats are not stored.
    func note(_ frame: PerryReactionFrame, id: Int?, decision: PerryReactionDecision?) {
        lock.lock()
        defer { lock.unlock() }
        if decision != nil {
            decisions += 1
            if id == nil { stripInvalid += 1 }
        }
        let current = id ?? -1
        guard decision != nil || current != lastID else { return }
        lastID = current
        guard rows.count < capacity else { overflowed = true; return }
        rows.append(Row(
            sequence: frame.sequence, receivedNs: frame.receivedNs, displayNs: frame.displayTimeNs ?? 0,
            id: current, found: decision != nil, unique: decision?.unique ?? false
        ))
    }

    func snapshot() -> Snapshot {
        lock.withLock { (rows, stripInvalid, decisions, overflowed) }
    }
}

private final class ReactionEvents: @unchecked Sendable {
    private let lock = NSLock()
    private var endedAt: UInt64?
    private var endedWith: PerryReactionEndReason?
    private var refusals: [(PerryReactionRefusal, UInt64)] = []

    func add(_ event: PerryReactionEvent, at ns: UInt64) {
        lock.withLock {
            switch event {
            case .ended(let reason): endedAt = ns; endedWith = reason
            case .refused(let reason, _): if refusals.count < 10_000 { refusals.append((reason, ns)) }
            case .armed, .hit, .effect, .unresolved: break
            }
        }
    }

    var ended: (at: UInt64, reason: PerryReactionEndReason)? {
        lock.withLock { endedAt.flatMap { at in endedWith.map { (at, $0) } } }
    }

    func refusalCount(after ns: UInt64) -> [PerryReactionRefusal: Int] {
        lock.withLock { refusals.filter { $0.1 > ns }.reduce(into: [:]) { $0[$1.0, default: 0] += 1 } }
    }
}

private struct ReactionOutcome: Sendable {
    let report: PerryReactionReport
    let go: UInt64
    let stopNs: UInt64
}

private final class StopFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var raised = false
    var isSet: Bool { lock.withLock { raised } }
    func raise() { lock.withLock { raised = true } }
}

/// Turns one reaction run into the harness rows the existing report reads, plus the checks the report
/// cannot make. Every stamp is CLOCK_UPTIME_RAW nanoseconds, the fixture's clock.
///
/// `id_mismatch`, `strip_invalid_frames` and the frame correlation are diagnostics in the summary; they never fail a run.
///
/// Report mapping: `click` runs from the frame callback to the later of the release post and the
/// fixture's accept, so the report's "visible -> tool called" is display to frame callback,
/// "tool called -> accepted" is frame callback to accepted, and "event posted -> accepted" uses the
/// event's own creation stamp. `detect` spans callback to match. `observe` rows do not exist.
private struct ReactionLog {
    var harnessRows: [[String: Any]] = []
    var summary: [String: Any] = [:]
    var failures: [String] = []

    static func build(
        report: PerryReactionReport, probe: ReactionProbe.Snapshot, fixture: [[String: Any]],
        go: UInt64, stopNs: UInt64, titlebar: Double, ended: (at: UInt64, reason: PerryReactionEndReason)?,
        lateRefusals: [PerryReactionRefusal: Int]
    ) -> ReactionLog {
        var log = ReactionLog()
        func number(_ row: [String: Any], _ key: String) -> Double? { (row[key] as? NSNumber)?.doubleValue }
        func stamp(_ row: [String: Any], _ key: String) -> UInt64? { (row[key] as? NSNumber)?.uint64Value }

        let inputs = fixture.filter { ["hit", "miss", "other"].contains($0["e"] as? String ?? "") && stamp($0, "t_ns") != nil }
            .sorted { stamp($0, "t_ns")! < stamp($1, "t_ns")! }
        let shown = Dictionary(fixture.filter { $0["e"] as? String == "shown" }.compactMap { row in
            (row["id"] as? Int).map { ($0, row) }
        }, uniquingKeysWith: { first, _ in first })
        var presentedByID: [Int: [UInt64]] = [:]
        for row in fixture where row["e"] as? String == "presented" {
            if let id = row["id"] as? Int, let ns = stamp(row, "presented_ns") { presentedByID[id & 0xFFF, default: []].append(ns) }
        }
        let rowBySequence = Dictionary(probe.rows.map { ($0.sequence, $0) }, uniquingKeysWith: { first, _ in first })

        log.harnessRows.append(["e": "start", "t_ns": go, "loop": "reaction"])
        let hits = report.hits.sorted { $0.index < $1.index }
        var pointErrors: [Double] = []
        var idMismatch = 0
        var unaccepted = 0
        var stages: [String: [Double]] = [
            "display_to_received": [], "received_to_matched": [], "matched_to_admitted": [],
            "admitted_to_down_posted": [], "down_posted_to_accepted": [],
        ]
        func signedMilliseconds(_ later: UInt64, _ earlier: UInt64) -> Double { Double(Int64(bitPattern: later &- earlier)) / 1e6 }
        for (offset, hit) in hits.enumerated() {
            let nextAdmitted = offset + 1 < hits.count ? hits[offset + 1].admittedNs : UInt64.max
            let input = inputs.first { stamp($0, "t_ns")! >= hit.admittedNs && stamp($0, "t_ns")! < nextAdmitted }
            let accepted = input.flatMap { stamp($0, "t_ns") }
            if accepted == nil { unaccepted += 1 }
            let up = hit.upPostedNs == 0 ? hit.downPostedNs : hit.upPostedNs
            let frame = rowBySequence[hit.frameSequence]
            let frameID: Any = (frame?.id ?? -1) >= 0 ? frame!.id : NSNull()
            var detail: [String: Any] = [
                "e": "reaction", "index": hit.index, "x": hit.point.x, "y": hit.point.y, "identity": hit.identity,
                "frame_sequence": hit.frameSequence, "display_ns": hit.displayTimeNs.map { $0 as Any } ?? NSNull(),
                "received_ns": hit.receivedNs, "matched_ns": hit.matchedNs, "admitted_ns": hit.admittedNs,
                "down_posted_ns": hit.downPostedNs, "up_posted_ns": hit.upPostedNs,
                "accepted_ns": accepted.map { $0 as Any } ?? NSNull(), "frame_id": frameID,
                "effect_ns": report.effectNs[hit.index].map { $0 as Any } ?? NSNull(),
            ]
            if let display = hit.displayTimeNs, display > 0 { stages["display_to_received"]!.append(signedMilliseconds(hit.receivedNs, display)) }
            stages["received_to_matched"]!.append(signedMilliseconds(hit.matchedNs, hit.receivedNs))
            stages["matched_to_admitted"]!.append(signedMilliseconds(hit.admittedNs, hit.matchedNs))
            stages["admitted_to_down_posted"]!.append(signedMilliseconds(hit.downPostedNs, hit.admittedNs))
            if let accepted { stages["down_posted_to_accepted"]!.append(signedMilliseconds(accepted, hit.downPostedNs)) }
            if let input, let target = input["id"] as? Int {
                if let frame, frame.id >= 0, frame.id != target & 0xFFF { idMismatch += 1 }
                if let row = shown[target], let x = number(row, "x"), let y = number(row, "y"), let side = number(row, "s") {
                    let error = max(abs(hit.point.x - (x + side / 2)), abs(hit.point.y - (y + side / 2 + titlebar)))
                    pointErrors.append(error)
                    detail["point_error_pt"] = error
                }
            }
            log.harnessRows.append(detail)
            log.harnessRows.append([
                "e": "detect", "start_ns": hit.receivedNs, "end_ns": hit.matchedNs, "found": true, "x": hit.point.x, "y": hit.point.y,
            ])
            log.harnessRows.append([
                "e": "click", "start_ns": hit.receivedNs, "end_ns": max(up, accepted ?? 0), "x": hit.point.x, "y": hit.point.y, "error": false,
            ])
        }

        var firstSeen: [Int: ReactionProbe.Row] = [:]
        for row in probe.rows where row.id >= 0 && firstSeen[row.id] == nil { firstSeen[row.id] = row }
        var delivery: [Double] = [], displayClock: [Double] = []
        for (id, seen) in firstSeen.sorted(by: { $0.value.receivedNs < $1.value.receivedNs }) {
            guard let candidates = presentedByID[id],
                  let shownNs = candidates.min(by: {
                      abs(Int64(bitPattern: $0 &- seen.receivedNs)) < abs(Int64(bitPattern: $1 &- seen.receivedNs))
                  }) else { continue }
            delivery.append(signedMilliseconds(seen.receivedNs, shownNs))
            if seen.displayNs > 0 { displayClock.append(signedMilliseconds(seen.displayNs, shownNs)) }
            log.harnessRows.append([
                "e": "frame", "id": id, "sequence": seen.sequence, "received_ns": seen.receivedNs, "display_ns": seen.displayNs,
                "presented_ns": shownNs,
            ])
        }
        log.harnessRows.append(["e": "end", "t_ns": stopNs])

        let refusals = report.refusals
        let refusalCounts = Dictionary(uniqueKeysWithValues: refusals.map { ($0.key.rawValue, $0.value) })
        log.harnessRows.append(["e": "refusals", "counts": refusalCounts])
        log.summary = [
            "hits_dispatched": report.hits.count, "frames_seen": report.framesSeen,
            "first_frame_ns": report.firstFrameNs, "end_reason": String(describing: report.endReason),
            "refusals": refusalCounts,
            "refusals_after_stop": Dictionary(uniqueKeysWithValues: lateRefusals.map { ($0.key.rawValue, $0.value) }),
            "effects_seen": report.effectNs.count, "unresolved_hit": report.unresolvedHit.map { $0 as Any } ?? NSNull(),
            "point_error_pt": latencySummary(pointErrors), "frame_delivery_ms": latencySummary(delivery),
            "display_time_minus_presented_ms": latencySummary(displayClock),
            "stage_ms": stages.mapValues(latencySummary), "id_mismatch": idMismatch, "no_fixture_input": unaccepted,
            "decisions": probe.decisions, "strip_invalid_frames": probe.stripInvalid, "probe_overflow": probe.overflowed,
        ] as [String: Any]

        let fatal: [PerryReactionRefusal] = [.covered, .geometryChanged, .windowGone, .permission, .postFailed, .expired, .budget]
        for reason in fatal where (refusals[reason] ?? 0) > 0 {
            log.failures.append("\(refusals[reason]!) \(reason.rawValue) refusals; the session ended and later targets were never offered to the engine")
        }
        if let index = report.unresolvedHit {
            log.failures.append("hit \(index) had no visible effect within the deadline; the engine froze (a click that missed or was ignored)")
        }
        switch report.endReason {
        case .finished, .revoked: break
        case .refused(let reason) where reason == .revoked || reason == .consentLost: break
        case .refused, .budgetSpent, .streamError:
            log.failures.append("the session ended before the run did: \(report.endReason)")
        }
        if let ended, ended.at < stopNs {
            log.failures.append("the session ended \(Double(stopNs - ended.at) / 1e6) ms before the run did: \(ended.reason)")
        }
        if probe.overflowed { log.failures.append("the probe filled; the frame correlation is partial") }
        if report.hits.isEmpty {
            log.failures.append(probe.decisions == 0
                ? "the matcher never saw the target; check the capture's colour space against ready.target_rgb, or try --matcher raw"
                : "\(probe.decisions) frames matched but nothing was dispatched; see refusals")
        } else if unaccepted == report.hits.count {
            log.failures.append("the engine dispatched \(report.hits.count) clicks and the fixture accepted none; is the window-addressed event reaching the app?")
        }
        return log
    }
}

extension MovingTargetBenchTests {
    fileprivate static let reactionTolerance = 24
    fileprivate static let reactionRoute = "ScreenWorkerService(configuration: nil).withWorker(.foreground) -> ScreenWorkerHandle.armReaction; stop via ScreenWorkerHandle.liveStop"

    /// The engine's own default unless --primer-ms chose one; the effective value goes in meta.json either way.
    fileprivate static func primerSettle(_ settings: BenchSettings) -> Duration {
        settings.primerMilliseconds.map { .milliseconds($0) } ?? PerryReactionPolicy(maxActions: 1, expiresAfter: .seconds(1)).primerSettle
    }

    fileprivate static func reactionBudget(_ settings: BenchSettings) -> Int { Int(settings.seconds * 60) + 100 }

    fileprivate func reactionBench(_ settings: BenchSettings) async throws {
        XCTAssertTrue(AXIsProcessTrusted(), "Grant Accessibility to Perry on this Mac before running the bench")
        XCTAssertTrue(CGPreflightScreenCaptureAccess(), "Grant Screen Recording to Perry on this Mac before running the bench")
        guard AXIsProcessTrusted(), CGPreflightScreenCaptureAccess() else { return }
        try FileManager.default.createDirectory(at: settings.output, withIntermediateDirectories: true)

        var runs: [[String: Any]] = []
        var failures: [String] = []
        for step in settings.reactionPlan() {
            let name = String(format: "run-%02d", step.run)
            let fixtureLog = settings.output.appendingPathComponent("\(name).fixture.jsonl")
            let harnessLog = settings.output.appendingPathComponent("\(name).harness.jsonl")
            var entry: [String: Any] = [
                "run": step.run, "config": settings.reactionConfigName(gap: step.gap), "gap_ms": step.gap,
                "seed": settings.randomSeed ? "random" : String(step.seed),
                "fixture_log": fixtureLog.lastPathComponent, "harness_log": harnessLog.lastPathComponent,
            ]
            do {
                let outcome = try await reactionOnce(settings, gap: step.gap, seed: step.seed, fixtureLog: fixtureLog, harnessLog: harnessLog)
                entry.merge(outcome.entry) { _, new in new }
                var problems = outcome.failures
                if outcome.fixtureHits == 0 { problems.append("the fixture accepted no click; is its window visible and in front?") }
                entry["status"] = problems.isEmpty ? "ok" : "failed: \(problems.joined(separator: "; "))"
                failures += problems.map { "\(name): \($0)" }
            } catch {
                entry["status"] = "failed: \(error)"
                failures.append("\(name): \(error)")
            }
            runs.append(entry)
            try writeMeta(settings, runs: runs, experiment: nil)
        }
        print("moving-target reaction: results in \(settings.output.path)")
        XCTAssertTrue(failures.isEmpty, failures.joined(separator: "\n"))
    }

    private func reactionOnce(
        _ settings: BenchSettings, gap: Int, seed: UInt64, fixtureLog: URL, harnessLog: URL
    ) async throws -> (entry: [String: Any], failures: [String], fixtureHits: Int) {
        let launched = try await launchFixture(settings, seed: seed, log: fixtureLog)
        defer { launched.app.forceTerminate() }
        let ready = launched.ready
        guard let rgb = ready["target_rgb"] as? [Int], rgb.count == 3,
              let scale = (ready["scale"] as? NSNumber)?.doubleValue, scale > 0,
              let titlebar = (ready["titlebar_pt"] as? NSNumber)?.doubleValue else {
            throw BenchFailure(description: "the fixture's ready row lacks target_rgb, scale or titlebar_pt; rebuild it with scripts/lab/moving-target-fixture/build.sh")
        }
        guard ready["entropy"] as? Bool == settings.randomSeed else {
            throw BenchFailure(description: "the fixture did not apply the seed option; its ready row says \(ready)")
        }
        try await bringToFront(launched.app, settleMilliseconds: settings.settleMilliseconds)
        let fixtureEntry = fixtureDescriptor(ready)

        let probe = ReactionProbe(capacity: 24_000)
        let matcher = Self.reactionMatcher(settings, rgb: rgb, scale: scale, probe: probe)
        let stop = StopFlag()
        let plan = PerryReactionPlan(
            runID: UUID(),
            window: PerryReactionWindow(processID: launched.pid, windowID: CGWindowID(launched.window)),
            match: matcher,
            policy: PerryReactionPolicy(
                maxActions: Self.reactionBudget(settings), expiresAfter: .seconds(Int(settings.seconds) + 20),
                downUpGap: .milliseconds(gap), rearm: .afterQuietFrame, effectDeadline: .milliseconds(300),
                primerSettle: Self.primerSettle(settings)
            ),
            consent: { !stop.isSet }
        )
        // Fresh authority per run: a new service with no Cua helper, one foreground worker, and a plan that
        // names only this fixture's pid and window. The worker claims the fixture's bundle ID itself. Nothing
        // in the timed section starts a process: the stream is up and enabled before `go` is sent.
        guard NSRunningApplication(processIdentifier: launched.pid)?.bundleIdentifier == Self.bundleID else {
            throw BenchFailure(description: "the reaction bench may only control the moving-target fixture")
        }
        let events = ReactionEvents()
        let lease = ForegroundWorkerLease()
        let service = ScreenWorkerService(configuration: nil)
        let (pid, seconds, runID) = (launched.pid, settings.seconds, plan.runID)
        let outcome: ReactionOutcome
        do {
            outcome = try await service.withWorker(scope: .foreground, resources: []) { worker in
                lease.set(worker, for: runID)
                defer { lease.set(nil, for: runID) }
                let session = try await worker.armReaction(plan)
                let drain = Task { for await event in session.events { events.add(event, at: nowNanoseconds()) } }
                let go = nowNanoseconds()
                kill(pid, SIGUSR1)
                let deadline = go + UInt64(seconds * 1_000_000_000)
                do {
                    while nowNanoseconds() < deadline, events.ended == nil { try await Task.sleep(for: .milliseconds(25)) }
                } catch {
                    stop.raise()
                    await worker.liveStop()
                    _ = await session.finish()
                    await drain.value
                    throw error
                }
                let stopNs = nowNanoseconds()
                stop.raise()
                await worker.liveStop()
                let report = await session.finish()
                await drain.value
                for decision in session.coverDiagnostics where decision.contains("blocked") { print("Moving target \(decision)") }
                return ReactionOutcome(report: report, go: go, stopNs: stopNs)
            }
        } catch {
            try? await service.shutdown()
            throw error
        }
        try? await service.shutdown()
        let (report, go, stopNs) = (outcome.report, outcome.go, outcome.stopNs)

        let fixtureRows = Self.rows(fixtureLog)
        let log = ReactionLog.build(
            report: report, probe: probe.snapshot(), fixture: fixtureRows, go: go, stopNs: stopNs, titlebar: titlebar,
            ended: events.ended, lateRefusals: events.refusalCount(after: stopNs)
        )
        let output = try JSONLines(harnessLog)
        for row in log.harnessRows { output.row(row) }
        output.close()

        let fixtureHits = fixtureRows.filter { $0["e"] as? String == "hit" }.count
        let entry: [String: Any] = [
            "clicks": report.hits.count, "observes": 0, "tool_errors": 0, "hits": fixtureHits,
            "fixture_seed": ready["seed"] ?? NSNull(), "reaction": log.summary, "fixture": fixtureEntry,
            "route": Self.reactionRoute,
            "window_x_pt": ready["window_x_pt"] ?? NSNull(),
            "reaches_notification_area": ((ready["window_x_pt"] as? [Double])?.last).map { ($0 >= 830) as Any } ?? NSNull(),
        ]
        return (entry, log.failures, fixtureHits)
    }

    /// The production blob helper by default, or the raw finder as an independent cross-check. The decision,
    /// its uniqueness and its identity come from the target's pixels alone. The id strip is decoded after the
    /// match and goes only to the probe for the log; nothing the engine decides or does depends on it.
    fileprivate static func reactionMatcher(
        _ settings: BenchSettings, rgb: [Int], scale: Double, probe: ReactionProbe
    ) -> PerryPixelMatcher {
        let sidePixels = Double(settings.side) * scale
        let inner: PerryPixelMatcher
        switch settings.matcher {
        case .blob:
            inner = PerryPixelPatterns.uniqueBlob(
                color: (r: rgb[0], g: rgb[1], b: rgb[2]), tolerance: reactionTolerance,
                minArea: Int(sidePixels * sidePixels * 0.5), maxArea: Int(sidePixels * sidePixels * 1.6)
            )
        case .raw:
            let finder = RawBlobFinder(
                red: rgb[0], green: rgb[1], blue: rgb[2], tolerance: reactionTolerance,
                minSide: Int(sidePixels * 0.7), maxSide: Int(sidePixels * 1.3)
            )
            inner = { frame in
                let outcome = frame.withBGRA {
                    finder.find($0, width: frame.pixelWidth, height: frame.pixelHeight, bytesPerRow: frame.bytesPerRow)
                }
                switch outcome {
                case .none: return nil
                case .ambiguous: return PerryReactionDecision(point: .zero, identity: 0, unique: false)
                case .found(let blob):
                    return PerryReactionDecision(point: CGPoint(x: blob.centerX / frame.scale, y: blob.centerY / frame.scale), unique: true)
                }
            }
        }
        return { frame in
            let decision = inner(frame)
            let id = frame.withBGRA {
                FrameStrip.decode($0, width: frame.pixelWidth, height: frame.pixelHeight, bytesPerRow: frame.bytesPerRow, scale: frame.scale)
            }
            probe.note(frame, id: id, decision: decision)
            return decision
        }
    }
}

// MARK: - Support tests (no fixture, no permissions; they run in every suite)

final class MovingTargetBenchSupportTests: XCTestCase {
    private struct Canvas {
        let width: Int
        let height: Int
        let scale: Int
        var bytes: [UInt8]

        init(scale: Int) {
            self.scale = scale
            width = 800 * scale
            height = 628 * scale
            bytes = [UInt8](repeating: 0, count: width * height * 4)
            fill(0, 0, 800, 628, (237, 237, 237))
        }

        /// Points, top-left origin. Colour is red, green, blue; the buffer is BGRA like the capture.
        mutating func fill(_ x: Int, _ y: Int, _ w: Int, _ h: Int, _ color: (Int, Int, Int)) {
            for row in (y * scale)..<min(height, (y + h) * scale) {
                for column in (x * scale)..<min(width, (x + w) * scale) {
                    let i = (row * width + column) * 4
                    bytes[i] = UInt8(color.2); bytes[i + 1] = UInt8(color.1); bytes[i + 2] = UInt8(color.0); bytes[i + 3] = 255
                }
            }
        }

        mutating func stripe(id: Int) {
            for (index, bit) in FrameStrip.bits(for: id).enumerated() where bit {
                fill(8 + 6 * index, 628 - 4 - 8, 6, 8, (0, 0, 0))
            }
        }

        func find(_ finder: RawBlobFinder) -> RawBlobFinder.Outcome {
            bytes.withUnsafeBufferPointer { finder.find($0, width: width, height: height, bytesPerRow: width * 4) }
        }

        func decode() -> Int? {
            bytes.withUnsafeBufferPointer {
                FrameStrip.decode($0, width: width, height: height, bytesPerRow: width * 4, scale: Double(scale))
            }
        }

        func finder() -> RawBlobFinder {
            RawBlobFinder(red: 255, green: 0, blue: 255, tolerance: 24, minSide: 39 * scale, maxSide: 73 * scale)
        }
    }

    private let magenta = (255, 0, 255)
    private let nearMisses = [(255, 128, 255), (191, 26, 191), (153, 0, 153), (255, 51, 140)]

    func testRawFinderTakesTheTargetAmongNearColourDecoys() {
        for scale in [1, 2] {
            var canvas = Canvas(scale: scale)
            for (index, color) in nearMisses.enumerated() { canvas.fill(60 + index * 170, 380, 56, 56, color) }
            canvas.fill(200, 150, 56, 56, magenta)
            XCTAssertEqual(
                canvas.find(canvas.finder()),
                .found(RawBlobFinder.Blob(centerX: 228 * Double(scale), centerY: 178 * Double(scale), width: 56 * scale, height: 56 * scale)),
                "scale \(scale)"
            )
        }
    }

    func testRawFinderSeesNothingOnABlankFieldOrOnlyNearColours() {
        var canvas = Canvas(scale: 2)
        XCTAssertEqual(canvas.find(canvas.finder()), .none)
        for (index, color) in nearMisses.enumerated() { canvas.fill(60 + index * 170, 380, 56, 56, color) }
        XCTAssertEqual(canvas.find(canvas.finder()), .none)
    }

    func testRawFinderRefusesTwoTargetColouredBlobsAndAnySizeOfSecondBlob() {
        var twins = Canvas(scale: 2)
        twins.fill(200, 150, 56, 56, magenta)
        twins.fill(500, 300, 56, 56, magenta)
        XCTAssertEqual(twins.find(twins.finder()), .ambiguous)

        var small = Canvas(scale: 1)
        small.fill(200, 150, 56, 56, magenta)
        small.fill(500, 300, 20, 20, magenta)
        XCTAssertEqual(small.find(small.finder()), .ambiguous, "a second blob cancels the decision however small")

        var speck = Canvas(scale: 1)
        speck.fill(200, 150, 56, 56, magenta)
        speck.fill(500, 300, 2, 2, magenta)
        guard case .found = speck.find(speck.finder()) else { return XCTFail("a one-sample speck is noise, not a second target") }
    }

    func testRawFinderRejectsAWronglySizedLoneBlob() {
        var tiny = Canvas(scale: 1)
        tiny.fill(200, 150, 20, 20, magenta)
        XCTAssertEqual(tiny.find(tiny.finder()), .none)
        var tall = Canvas(scale: 1)
        tall.fill(200, 150, 56, 5, magenta)
        XCTAssertEqual(tall.find(tall.finder()), .none)
        var huge = Canvas(scale: 1)
        huge.fill(100, 100, 120, 120, magenta)
        XCTAssertEqual(huge.find(huge.finder()), .none)
    }

    func testRawFinderIgnoresBuffersThatDoNotCoverTheirGeometry() {
        let finder = RawBlobFinder(red: 255, green: 0, blue: 255, tolerance: 24, minSide: 10, maxSide: 100)
        let bytes = [UInt8](repeating: 255, count: 64)
        XCTAssertEqual(bytes.withUnsafeBufferPointer { finder.find($0, width: 100, height: 100, bytesPerRow: 400) }, .none)
        XCTAssertEqual(bytes.withUnsafeBufferPointer { finder.find($0, width: 4, height: 4, bytesPerRow: 8) }, .none)
    }

    func testFrameStripRoundTripsAtBothScalesAndRejectsDamage() {
        DispatchQueue.concurrentPerform(iterations: 12) { index in
            let scale = 1 + index / 6, id = [0, 1, 7, 77, 1234, 4095][index % 6]
            var canvas = Canvas(scale: scale)
            canvas.stripe(id: id)
            XCTAssertEqual(canvas.decode(), id, "id \(id) scale \(scale)")
        }
        var wrapped = Canvas(scale: 2)
        wrapped.stripe(id: 4096 + 5)
        XCTAssertEqual(wrapped.decode(), 5, "ids wrap at 4096")

        var flipped = Canvas(scale: 2)
        flipped.stripe(id: 77)
        flipped.fill(8 + 6 * 3, 628 - 12, 6, 8, (237, 237, 237))
        XCTAssertNil(flipped.decode(), "a damaged data cell must fail the check")

        let blank = Canvas(scale: 2)
        XCTAssertNil(blank.decode(), "no sync cells, no id")
        var halfDrawn = Canvas(scale: 1)
        halfDrawn.stripe(id: 9)
        halfDrawn.fill(8 + 6 * 16, 628 - 12, 6, 8, (237, 237, 237))
        XCTAssertNil(halfDrawn.decode(), "a missing end sync means a torn strip")
    }

    func testStripCheckBitsAreIdModSeven() {
        XCTAssertEqual(FrameStrip.bits(for: 0), [true] + [Bool](repeating: false, count: 15) + [true])
        let bits = FrameStrip.bits(for: 6)
        XCTAssertEqual(Array(bits[1...12]), [false, true, true] + [Bool](repeating: false, count: 9))
        XCTAssertEqual(Array(bits[13...15]), [false, true, true], "6 % 7 = 6")
        XCTAssertEqual(bits.count, FrameStrip.cells)
    }

    func testSelectionDefaultsToTheControlBench() throws {
        let selection = try BenchSelection.resolve([:])
        XCTAssertEqual(selection.mode, .control)
        XCTAssertEqual(selection.configurationNames, ["attended-overlay"])
        XCTAssertEqual(selection.loop, "chain")
        XCTAssertEqual(selection.seed, 1)
        XCTAssertFalse(selection.randomSeed)
    }

    func testSelectionDefaultsTheReactionBenchToRandomTargets() throws {
        let selection = try BenchSelection.resolve(["PERRY_MT_MODE": "reaction"])
        XCTAssertEqual(selection.mode, .reaction)
        XCTAssertEqual(selection.gaps, [8])
        XCTAssertEqual(selection.configurationNames, ["reaction-gap8"])
        XCTAssertEqual(selection.matcher, .blob)
        XCTAssertTrue(selection.randomSeed)
        let pinned = try BenchSelection.resolve(["PERRY_MT_MODE": "reaction", "PERRY_MT_SEED": "7", "PERRY_MT_GAPS": "2, 8,16,28", "PERRY_MT_MATCHER": "raw", "PERRY_MT_DECOYSET": "hard"])
        XCTAssertEqual(pinned.seed, 7)
        XCTAssertFalse(pinned.randomSeed)
        XCTAssertEqual(pinned.gaps, [2, 8, 16, 28])
        XCTAssertEqual(pinned.matcher, .raw)
        XCTAssertEqual(pinned.decoySet, .hard)
    }

    func testSelectionRefusesKeysThatBelongToTheOtherMode() {
        let reaction = ["PERRY_MT_MODE": "reaction"]
        for key in ["PERRY_MT_CONFIGS", "PERRY_MT_LOOP"] {
            XCTAssertThrowsError(try BenchSelection.resolve(reaction.merging([key: "chain"]) { $1 }), key)
        }
        for key in ["PERRY_MT_GAPS", "PERRY_MT_MATCHER"] {
            XCTAssertThrowsError(try BenchSelection.resolve([key: "8"]), key)
            XCTAssertThrowsError(try BenchSelection.resolve(["PERRY_MT_MODE": "control", key: "raw"]), key)
        }
        XCTAssertThrowsError(try BenchSelection.resolve(["PERRY_MT_DECOYSET": "hard"]), "hard decoys would fool the control detector")
        XCTAssertNoThrow(try BenchSelection.resolve(["PERRY_MT_DECOYSET": "classic"]))
        XCTAssertNoThrow(try BenchSelection.resolve(["PERRY_MT_GAPS": "", "PERRY_MT_MATCHER": ""]), "empty means unset")
        XCTAssertThrowsError(try BenchSelection.resolve(reaction.merging(["PERRY_MT_MATCHED": "1"]) { $1 }), "reaction is matched by definition")
        XCTAssertThrowsError(try BenchSelection.resolve(["PERRY_MT_MATCHED": "yes"]))
        XCTAssertTrue(try BenchSelection.resolve(["PERRY_MT_MATCHED": "1"]).matchedControl)
        XCTAssertFalse(try BenchSelection.resolve([:]).matchedControl, "the old fixture stays the default")
    }

    func testSelectionRefusesMalformedValues() {
        for environment in [
            ["PERRY_MT_MODE": "reactions"], ["PERRY_MT_MODE": "Reaction"],
            ["PERRY_MT_SEED": "abc"], ["PERRY_MT_SEED": "-1"], ["PERRY_MT_LOOP": "poll"],
            ["PERRY_MT_CONFIGS": "attended-overlay,nope"], ["PERRY_MT_CONFIGS": " , "],
            ["PERRY_MT_MODE": "reaction", "PERRY_MT_GAPS": "8,8"], ["PERRY_MT_MODE": "reaction", "PERRY_MT_GAPS": "0"],
            ["PERRY_MT_MODE": "reaction", "PERRY_MT_GAPS": "8,x"], ["PERRY_MT_MODE": "reaction", "PERRY_MT_GAPS": "101"],
            ["PERRY_MT_MODE": "reaction", "PERRY_MT_MATCHER": "fast"], ["PERRY_MT_MODE": "reaction", "PERRY_MT_DECOYSET": "nasty"],
        ] {
            XCTAssertThrowsError(try BenchSelection.resolve(environment), "\(environment)")
        }
    }

    func testCounterbalancingIsUnchangedForTheControl() {
        let plan = BenchSettings.counterbalanced(runs: 6, slots: 3)
        XCTAssertEqual(plan.map(\.slot), [0, 1, 2, 2, 1, 0])
        XCTAssertEqual(plan.map(\.round), [0, 0, 0, 1, 1, 1])
        XCTAssertEqual(BenchSettings.counterbalanced(runs: 3, slots: 1).map(\.round), [0, 1, 2])
    }

    func testReactionRowsFeedTheExistingReport() throws {
        func hit(_ index: Int, received: UInt64, admitted: UInt64, down: UInt64, up: UInt64, x: Double, sequence: UInt64) -> PerryReactionHit {
            PerryReactionHit(
                index: index, identity: UInt64(index + 1), point: CGPoint(x: x, y: 206), frameSequence: sequence,
                displayTimeNs: received - 9_000_000, receivedNs: received, matchedNs: received + 1_000_000,
                admittedNs: admitted, downPostedNs: down, upPostedNs: up
            )
        }
        var report = PerryReactionReport()
        report.hits = [
            hit(0, received: 1_000_000_000, admitted: 1_002_000_000, down: 1_002_500_000, up: 1_010_500_000, x: 300, sequence: 10),
            hit(1, received: 2_000_000_000, admitted: 2_002_000_000, down: 2_002_500_000, up: 2_010_500_000, x: 400, sequence: 20),
        ]
        report.endReason = .finished
        let probe: ReactionProbe.Snapshot = (
            rows: [
                .init(sequence: 10, receivedNs: 1_000_000_000, displayNs: 991_000_000, id: 1, found: true, unique: true),
                .init(sequence: 20, receivedNs: 2_000_000_000, displayNs: 1_991_000_000, id: 2, found: true, unique: true),
            ],
            stripInvalid: 0, decisions: 2, overflowed: false
        )
        let fixture: [[String: Any]] = [
            ["e": "go", "t_ns": 900_000_000],
            ["e": "shown", "id": 1, "x": 272.0, "y": 150.0, "s": 56.0, "drawn_ns": 985_000_000],
            ["e": "presented", "id": 1, "presented_ns": UInt64(992_000_000), "refresh_ms": 16.7],
            ["e": "hit", "id": 1, "x": 300.0, "y": 172.0, "t_ns": UInt64(1_004_000_000)],
            ["e": "shown", "id": 2, "x": 372.0, "y": 150.0, "s": 56.0, "drawn_ns": 1_985_000_000],
            ["e": "presented", "id": 2, "presented_ns": UInt64(1_992_000_000), "refresh_ms": 16.7],
            ["e": "hit", "id": 2, "x": 400.0, "y": 172.0, "t_ns": UInt64(2_004_000_000)],
        ]
        let log = ReactionLog.build(
            report: report, probe: probe, fixture: fixture, go: 900_000_000, stopNs: 3_000_000_000, titlebar: 28,
            ended: nil, lateRefusals: [:]
        )
        XCTAssertEqual(log.failures, [])

        let clicks = log.harnessRows.filter { $0["e"] as? String == "click" }
        XCTAssertEqual(clicks.count, 2)
        for (click, accepted) in zip(clicks, [UInt64(1_004_000_000), 2_004_000_000]) {
            let start = (click["start_ns"] as! NSNumber).uint64Value, end = (click["end_ns"] as! NSNumber).uint64Value
            XCTAssertTrue(start <= accepted && accepted <= end, "the report pairs a hit with the click that spans it")
            XCTAssertEqual(click["error"] as? Bool, false)
        }
        XCTAssertEqual(log.harnessRows.filter { $0["e"] as? String == "detect" }.count, 2)
        XCTAssertEqual(log.harnessRows.first?["e"] as? String, "start")
        XCTAssertEqual(log.harnessRows.last { $0["e"] as? String != "refusals" }?["e"] as? String, "end")
        XCTAssertEqual(log.harnessRows.filter { $0["e"] as? String == "observe" }.count, 0)

        let error = (log.summary["point_error_pt"] as? [String: Any])?["max"] as? Double
        XCTAssertEqual(error ?? -1, 0, accuracy: 0.001, "the decision is the fixture target centre plus the 28 pt title bar")
        let delivery = (log.summary["frame_delivery_ms"] as? [String: Any])?["p50"] as? Double
        XCTAssertEqual(delivery ?? .nan, 8, accuracy: 0.001, "frame id 1 was presented at 992 ms and seen at 1000 ms")
        let clock = (log.summary["display_time_minus_presented_ms"] as? [String: Any])?["p50"] as? Double
        XCTAssertEqual(clock ?? .nan, -1, accuracy: 0.001)
        XCTAssertEqual(log.summary["id_mismatch"] as? Int, 0)
    }

    func testReactionLogFlagsAFrozenSessionADroppedClickAndAnEarlyEnd() {
        var report = PerryReactionReport()
        report.hits = [PerryReactionHit(
            index: 0, identity: 1, point: CGPoint(x: 5, y: 5), frameSequence: 3, displayTimeNs: nil, receivedNs: 1_000_000_000,
            matchedNs: 1_001_000_000, admittedNs: 1_002_000_000, downPostedNs: 1_003_000_000, upPostedNs: 1_011_000_000
        )]
        report.unresolvedHit = 0
        report.refusals = [.geometryChanged: 1]
        report.endReason = .refused(.unresolved)
        let log = ReactionLog.build(
            report: report, probe: ([], 0, 4, false), fixture: [["e": "go", "t_ns": 900_000_000]], go: 900_000_000, stopNs: 5_000_000_000,
            titlebar: 28, ended: (1_400_000_000, .refused(.unresolved)), lateRefusals: [:]
        )
        let text = log.failures.joined(separator: "\n")
        XCTAssertTrue(text.contains("geometryChanged"), text)
        XCTAssertTrue(text.contains("no visible effect"), text)
        XCTAssertTrue(text.contains("ended before the run did"), text)
        XCTAssertTrue(text.contains("fixture accepted none"), text)
    }

    func testReactionLogAcceptsAStopAfterTheRunEnds() {
        var report = PerryReactionReport()
        report.endReason = .revoked("userStop")
        report.refusals = [.ambiguous: 40, .inFlight: 9]
        let log = ReactionLog.build(
            report: report, probe: ([], 0, 3, false), fixture: [], go: 0, stopNs: 1_000_000_000, titlebar: 28,
            ended: (1_000_500_000, .revoked("userStop")), lateRefusals: [.revoked: 1]
        )
        XCTAssertFalse(log.failures.contains { $0.contains("before the run did") }, "\(log.failures)")
        XCTAssertFalse(log.failures.contains { $0.contains("ambiguous") }, "decoys are refused by design, not a failure")
    }
}
