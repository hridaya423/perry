import AppKit
import PerryBrain
import XCTest
@testable import Perry

/// Finds things by looking, against prepared pictures and against real apps on the test Mac. Every press here is harmless.
@MainActor
final class WindowEyesLiveTests: XCTestCase {
    private let environment = ProcessInfo.processInfo.environment
    private func ms(_ start: ContinuousClock.Instant) -> Int { Int(start.duration(to: .now) / .milliseconds(1)) }

    private struct Picture: Decodable {
        let image: String
        let request: String
        let size: [Double]
        let box: [Double]?
    }

    private func provider() throws -> (any ModelProvider)? {
        guard let key = environment["PERRY_QUICK_KEY_FILE"].flatMap({ try? String(contentsOfFile: $0, encoding: .utf8) }) else { return nil }
        let preset = try XCTUnwrap(ProviderPreset.preset(id: "fireworks"))
        return preset.makeProvider(
            id: ProviderID(rawValue: preset.id), displayName: preset.name,
            baseURL: try XCTUnwrap(environment["PERRY_QUICK_BASE"].flatMap(URL.init) ?? preset.baseURL),
            key: key.trimmingCharacters(in: .whitespacesAndNewlines),
            models: .init(fast: "accounts/fireworks/routers/deepseek-v4p1-flash-1214-ultrafast", deep: "accounts/fireworks/routers/deepseek-v4p1-flash-1017-ultrafast"),
            capabilities: [.streaming], transport: URLSessionLineStreaming()
        )
    }

    func testPreparedPictures() async throws {
        guard let root = environment["PERRY_EYES_PICTURES"].map({ URL(filePath: $0) }) else { throw XCTSkip("Set PERRY_EYES_PICTURES to run.") }
        let provider = try provider()
        await provider?.warm()
        var start = ContinuousClock.now
        await WindowEyes.prewarm()
        print("EYES prewarm", ms(start))
        for folder in try FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil).sorted(by: { $0.path < $1.path }) where folder.hasDirectoryPath {
            guard let manifest = try? Data(contentsOf: folder.appending(path: "manifest.json")) else { continue }
            for item in try JSONDecoder().decode([Picture].self, from: manifest) {
                guard let image = NSImage(contentsOf: folder.appending(path: item.image))?.cgImage(forProposedRect: nil, context: nil, hints: nil) else { continue }
                let scale = item.size[0] == 2560 ? 1.6 : 1.0, size = CGSize(width: item.size[0] / scale, height: item.size[1] / scale)
                start = .now
                let text = Task.detached { WindowEyes.readText(WindowEyes.resized(image, longEdge: WindowEyes.readEdge), size: size) }
                let found = await WindowEyes.search(item.request, in: image, text: text, size: size, provider: provider)
                let point = found?.point
                let wanted = item.box.map { CGRect(x: $0[0] / scale, y: $0[1] / scale, width: ($0[2] - $0[0]) / scale, height: ($0[3] - $0[1]) / scale) }
                let verdict = switch (point, wanted) {
                case (nil, nil): "RIGHT-ABSENT"
                case (nil, _): "MISSED"
                case (_, nil): "INVENTED"
                case (let point?, let box?): box.contains(point) ? "RIGHT" : "WRONG"
                }
                print("EYES", folder.lastPathComponent, "|", item.request, "|", verdict, "|", found?.how ?? "none", "|", ms(start), point.map { "\(Int($0.x)),\(Int($0.y))" } ?? "")
            }
        }
    }

    /// PERRY_EYES_APP is a bundle id and PERRY_EYES_GOALS a list separated by semicolons.
    func testRealApp() async throws {
        guard let bundle = environment["PERRY_EYES_APP"] else { throw XCTSkip("Set PERRY_EYES_APP to run.") }
        print("EYES may record", CGPreflightScreenCaptureAccess(), "may post", CGPreflightPostEventAccess(), "trusted", AXIsProcessTrusted())
        await WindowEyes.prewarm()
        let provider = try provider()
        await provider?.warm()
        let location = try XCTUnwrap(NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle))
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        _ = try await NSWorkspace.shared.openApplication(at: location, configuration: configuration)
        try await Task.sleep(for: .seconds(3))
        for goal in (environment["PERRY_EYES_GOALS"] ?? "").split(separator: ";").map(String.init) {
            guard let hint = current(bundle) else { print("EYESAPP", goal, "| no window"); continue }
            if environment["PERRY_EYES_TALKING"] == "1" {
                await WindowEyes.prepare(hint)
                try await Task.sleep(for: .milliseconds(600))
                if let provider, let lead = Int(environment["PERRY_EYES_EARLY_MS"] ?? "") {
                    let asked = Task { await QuickPick.rehearse(goal, hint: hint, provider: nil, eyes: provider) }
                    try await Task.sleep(for: .milliseconds(lead))
                    _ = asked
                }
            }
            let start = ContinuousClock.now
            guard let choice = await QuickPick.choose(goal, hint: hint, runID: UUID(), provider: nil, eyes: provider) else {
                print("EYESAPP", goal, "| DECLINED |", ms(start), await words(hint)); continue
            }
            let chosen = ms(start)
            guard let seen = choice.preparation?.seen else { print("EYESAPP", goal, "| read by accessibility |", choice.receipt); continue }
            let pressed = Mutex(0)
            do {
                try await seen.press(mayContinue: {}, didPress: { pressed.set(Int(start.duration(to: .now) / .milliseconds(1))) })
                print("EYESAPP", goal, "|", choice.receipt, seen.point, "| chosen", chosen, "| pressed", pressed.value, "| changed", ms(start))
            } catch {
                print("EYESAPP", goal, "| UNPROVEN", choice.receipt, seen.point, "| chosen", chosen, "| pressed", pressed.value, "|", error)
            }
            try await Task.sleep(for: .milliseconds(900))
            if let folder = environment["PERRY_EYES_SAVE"], let shot = await seen.camera.shot(), let data = ModelImage.jpeg(shot, quality: 0.7) {
                try data.write(to: URL(filePath: folder).appending(path: goal.replacing(" ", with: "-") + ".jpg"))
            }
        }
    }

    private func words(_ hint: ScreenTargetHint) async -> [String] {
        guard let window = VerifiedAXSession.frontTarget(hint) else { return ["no window"] }
        return await WindowEyes.glimpse(window)?.text.value.map(\.text) ?? ["no picture"]
    }

    private final class Mutex: @unchecked Sendable {
        private let lock = NSLock()
        private var stored: Int
        init(_ value: Int) { stored = value }
        var value: Int { lock.withLock { stored } }
        func set(_ value: Int) { lock.withLock { stored = value } }
    }

    private func current(_ bundle: String) -> ScreenTargetHint? {
        guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: bundle).first, app.isActive else { return nil }
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        guard let window = list.first(where: { $0[kCGWindowLayer as String] as? Int == 0 && $0[kCGWindowOwnerPID as String] as? pid_t == app.processIdentifier }),
              let id = window[kCGWindowNumber as String] as? Int64 else { return nil }
        return ScreenTargetHint(bundleID: bundle, processID: app.processIdentifier, windowID: id, windowTitle: window[kCGWindowName as String] as? String)
    }
}
