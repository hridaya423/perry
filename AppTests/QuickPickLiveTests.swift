import AppKit
import ApplicationServices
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
        guard environment["PERRY_QUICK_LIVE"] == "1" else { throw XCTSkip("Set PERRY_QUICK_LIVE=1 to run.") }
        let key = environment["PERRY_QUICK_KEY_FILE"].flatMap { try? String(contentsOfFile: $0, encoding: .utf8) }
        let preset = try XCTUnwrap(ProviderPreset.preset(id: environment["PERRY_QUICK_PRESET"] ?? "groq"))
        let model = environment["PERRY_QUICK_MODEL"] ?? "qwen/qwen3.8-27b"
        let provider = try key.map { key in preset.makeProvider(
            id: ProviderID(rawValue: preset.id), displayName: preset.name, baseURL: try XCTUnwrap(preset.baseURL),
            key: key.trimmingCharacters(in: .whitespacesAndNewlines), models: .init(fast: model, deep: model),
            capabilities: [.streaming], transport: URLSessionLineStreaming()
        ) }
        await provider?.warm()
        func ms(_ start: ContinuousClock.Instant) -> Int { Int(start.duration(to: .now) / .milliseconds(1)) }
        var asked = 0
        for app in cases {
            guard let hint = await front(app.bundle) else { print("QUICK", app.bundle, "no window"); continue }
            var last: (session: VerifiedAXSession, window: ScreenWindowTarget, controls: [VerifiedControl])?
            var reads: [String] = []
            for _ in 0..<5 {
                let start = ContinuousClock.now
                last = await VerifiedAXSession.open(hint, runID: UUID(), budget: .seconds(2))
                reads.append("\(last == nil ? "failed " : "")\(ms(start))")
                try await Task.sleep(for: .milliseconds(150))
            }
            print("QUICKTREE", app.bundle, "title", hint.windowTitle == nil ? "nil" : "set", tree(hint))
            guard let view = last else { print("QUICK", app.bundle, "unreadable", reads); continue }
            let controls = QuickPick.pressable(view.controls)
            print("QUICKAPP", app.bundle, "read_ms", reads, "all", view.controls.count, "pressable", controls.count, controls.prefix(40).map(\.label))
            guard let provider else { continue }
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
