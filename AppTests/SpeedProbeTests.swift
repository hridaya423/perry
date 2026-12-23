import AppKit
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
