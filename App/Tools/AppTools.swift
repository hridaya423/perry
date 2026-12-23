import AppKit
import PerryBrain

struct AppTools {
    static let launchName = "app.launch"
    static let quit = "quit by itself as soon as it was opened"
    static let isUnknown = "no app matches"
    static let isLate = "has no window in front yet"
    var executors: [any ToolExecutor] { [LaunchTool()] }

    private struct LaunchTool: ToolExecutor {
        let spec = ToolSpec(
            name: AppTools.launchName,
            description: "Launch or activate an app.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "name": .object(["type": .string("string"), "description": .string("Its name, like Notes, or its bundle identifier")]),
                ]),
                "required": .array([.string("name")]),
            ]),
            tier: .yellow,
            surfaces: [.agent]
        )

        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let name = call.arguments["name"]?.stringValue
            let bundleID = call.arguments["bundleID"]?.stringValue ?? name.flatMap { $0.contains(".") ? $0 : nil }
            guard name != nil || bundleID != nil else {
                return .text(call.id, "app.launch: pass a name or bundleID", isError: true)
            }
            let resolved = await MainActor.run {
                bundleID.flatMap { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) }
                    ?? name.flatMap(AppTools.app(called:))
            }
            guard let resolved else {
                return .text(call.id, "app.launch: \(AppTools.isUnknown)", isError: true)
            }
            do {
                let app: NSRunningApplication
                do { app = try await NSWorkspace.shared.openApplication(at: resolved, configuration: .init()) } catch {
                    // macOS gives up on an app that is too busy to answer, though it is open.
                    guard let open = Bundle(url: resolved)?.bundleIdentifier.flatMap({ NSRunningApplication.runningApplications(withBundleIdentifier: $0).first }) else { throw error }
                    app = open
                }
                let deadline = ContinuousClock.now.advanced(by: .seconds(3))
                while !Self.isInFront(app.processIdentifier), ContinuousClock.now < deadline {
                    guard !app.isTerminated else { return .text(call.id, "app.launch: \(resolved.deletingPathExtension().lastPathComponent) \(AppTools.quit)", isError: true) }
                    try await Task.sleep(for: .milliseconds(30))
                }
                return .text(call.id, #"{"launched":"\#(resolved.deletingPathExtension().lastPathComponent)","bundleID":"\#(app.bundleIdentifier ?? "")"}"#
                    + (Self.isInFront(app.processIdentifier) ? "" : " It \(AppTools.isLate)."))
            } catch {
                return .text(call.id, "app.launch failed: \(error.localizedDescription)", isError: true)
            }
        }

        private static func isInFront(_ pid: pid_t) -> Bool {
            let front = EnvironmentProbe.frontmostTarget()
            return front.processID == pid && front.windowID != nil
        }
    }

    static func app(called name: String) -> URL? {
        func bare(_ name: String) -> String { PreparedText.key(name).filter { $0 != " " } }
        func file(_ app: URL) -> String { bare(app.deletingPathExtension().lastPathComponent) }
        let wanted = bare(name), apps = QuickPick.installedApps()
        guard !wanted.isEmpty else { return nil }
        // An app can be open from anywhere, such as a disk image or a build folder.
        return apps.first { file($0) == wanted } ?? apps.first { bare(QuickPick.shownName($0)) == wanted }
            ?? NSWorkspace.shared.runningApplications.first { $0.activationPolicy == .regular && $0.localizedName.map(bare) == wanted }?.bundleURL
            ?? apps.first { PreparedText.gist($0.deletingPathExtension().lastPathComponent) == PreparedText.gist(name) }
            ?? apps.first { file($0).contains(wanted) }
    }
}
