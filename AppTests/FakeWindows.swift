import Foundation
import PerryGuide
@testable import Perry

/// One window that isn't there: it can be read, and it writes down what is done to it.
final class FakeWindows: @unchecked Sendable {
    private let lock = NSLock()
    private var done: [ComputerAction] = []
    private var looks = 0

    let target = ScreenWindowTarget(bundleID: "fixture.shared", processID: 4242, windowID: 1001, title: "Fixture", x: 0, y: 0, width: 400, height: 300)
    var actions: [ComputerAction] { lock.withLock { done } }
    var reads: Int { lock.withLock { looks } }

    func makeService() -> ScreenWorkerService {
        ScreenWorkerService(windows: WindowAccess(
            find: { _ in self.target },
            read: { target, _ in
                self.lock.withLock { self.looks += 1 }
                return WindowReader.Reading(
                    window: ScreenCapturedWindow(target: target, screenshotData: Data([1, 2]), accessibilitySnapshotModel: nil), controls: [:]
                )
            },
            act: { action, _ in self.lock.withLock { self.done.append(action) } }
        ))
    }
}

extension ScreenCapturedWindow {
    static func debugFixture(snapshot: AXSnapshot) -> ScreenCapturedWindow {
        ScreenCapturedWindow(
            target: ScreenWindowTarget(bundleID: snapshot.appBundleID, processID: 1, windowID: 1, title: snapshot.windowTitle, x: 0, y: 0, width: 800, height: 600),
            accessibilitySnapshotModel: snapshot, snapshotID: "debug-fixture"
        )
    }
}
