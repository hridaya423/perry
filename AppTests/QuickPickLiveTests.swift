import AppKit
import PerryBrain
import XCTest
@testable import Perry

/// Reads real apps and asks the fast brain which control it would press. Never presses anything.
@MainActor
final class QuickPickLiveTests: XCTestCase {
    private struct Case { let bundle: String; let goals: [(String, Set<String>)] }

    private let cases: [Case] = [
        .init(bundle: "com.apple.calculator", goals: [("add", ["Add"]), ("press seven", ["7"]), ("I want to divide", ["Divide"]), ("book me a table for two", [])]),
        .init(bundle: "com.apple.systempreferences", goals: [("open the sound settings", ["Sound"]), ("take me to bluetooth", ["Bluetooth"]), ("order a pizza", [])]),
        .init(bundle: "com.apple.iCal", goals: [("switch to the month view", ["Month"]), ("jump to today", ["Today"]), ("show the week", ["Week"])]),
        .init(bundle: "com.apple.Notes", goals: [("start a new note", ["New Note"]), ("view my notes as a gallery", ["Gallery View", "Gallery"])]),
        .init(bundle: "com.apple.finder", goals: [("use the column view", ["columns", "Column View", "as Columns"]), ("go back", ["Back"])]),
        .init(bundle: "com.apple.Safari", goals: [("open a new tab", ["New Tab"]), ("open the sidebar", ["Sidebar", "Show Sidebar"])]),
    ]

    func testChoicesInRealApps() async throws {
        let environment = ProcessInfo.processInfo.environment
        guard let path = environment["PERRY_QUICK_KEY_FILE"], let key = try? String(contentsOfFile: path, encoding: .utf8) else {
            throw XCTSkip("Set PERRY_QUICK_KEY_FILE to run.")
        }
        let preset = try XCTUnwrap(ProviderPreset.preset(id: environment["PERRY_QUICK_PRESET"] ?? "groq"))
        let model = environment["PERRY_QUICK_MODEL"] ?? "qwen/qwen3.8-27b"
        let provider = preset.makeProvider(
            id: ProviderID(rawValue: preset.id), displayName: preset.name, baseURL: try XCTUnwrap(preset.baseURL),
            key: key.trimmingCharacters(in: .whitespacesAndNewlines), models: .init(fast: model, deep: model),
            capabilities: [.streaming], transport: URLSessionLineStreaming()
        )
        await provider.warm()
        func ms(_ start: ContinuousClock.Instant) -> Int { Int(start.duration(to: .now) / .milliseconds(1)) }
        var asked = 0
        for app in cases {
            guard let hint = await front(app.bundle) else { print("QUICK", app.bundle, "no window"); continue }
            let start = ContinuousClock.now
            guard let view = await VerifiedAXSession.open(hint, runID: UUID(), budget: .seconds(2)) else {
                print("QUICK", app.bundle, "unreadable after", ms(start)); continue
            }
            let read = ms(start)
            let controls = QuickPick.pressable(view.controls)
            print("QUICKAPP", app.bundle, "read_ms", read, "all", view.controls.count, "pressable", controls.count, controls.prefix(40).map(\.label))
            for (goal, wanted) in app.goals {
                let named = QuickPick.named(goal, in: controls)
                let begin = ContinuousClock.now
                var answer = named.map(QuickPick.Answer.control)
                if answer == nil {
                    if asked > 0 { try await Task.sleep(for: .seconds(Double(environment["PERRY_QUICK_GAP"] ?? "0") ?? 0)) }
                    asked += 1
                    let sent = ContinuousClock.now
                    answer = await QuickPick.ask(provider, goal: goal, controls: controls)
                    print("QUICKASK ms", ms(sent))
                }
                let label: String? = if case .control(let index) = answer { controls[index].label } else { nil }
                let right = label.map(wanted.contains) ?? wanted.isEmpty
                print("QUICKPICK", app.bundle, "goal", goal, "->", label ?? "\(String(describing: answer))", right ? "RIGHT" : label == nil ? "DECLINED" : "WRONG", named == nil ? "model" : "named", ms(begin))
            }
        }
    }

    private func front(_ bundle: String) async -> ScreenTargetHint? {
        guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) else { return nil }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        guard let app = try? await NSWorkspace.shared.openApplication(at: url, configuration: configuration) else { return nil }
        for _ in 0..<40 {
            try? await Task.sleep(for: .milliseconds(100))
            let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
            guard let window = list.first(where: { $0[kCGWindowLayer as String] as? Int == 0 && $0[kCGWindowOwnerPID as String] as? pid_t == app.processIdentifier }),
                  let id = window[kCGWindowNumber as String] as? Int64, app.isActive else { continue }
            let title = window[kCGWindowName as String] as? String
            return ScreenTargetHint(bundleID: bundle, processID: app.processIdentifier, windowID: id, windowTitle: title?.isEmpty == false ? title : nil)
        }
        return nil
    }
}
