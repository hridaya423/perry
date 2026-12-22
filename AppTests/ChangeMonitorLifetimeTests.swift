import AppKit
import XCTest
@testable import Perry

final class ChangeMonitorLifetimeTests: XCTestCase {
    /// The app's messages arrive on the main thread while tasks let go of their monitors on others.
    @MainActor
    func testAMonitorCanBeLetGoWhileMessagesArrive() async throws {
        try XCTSkipUnless(AXIsProcessTrusted(), "needs Accessibility")
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 80, height: 40), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderFrontRegardless()
        defer { window.close() }
        let own = ProcessInfo.processInfo.processIdentifier
        let heard = await withTaskGroup(of: Int.self) { group in
            for _ in 0..<4 {
                group.addTask {
                    var heard = 0
                    for _ in 0..<400 {
                        let monitor = AXAppChangeMonitor()
                        guard let mark = monitor.arm(pid: own, notifications: [kAXTitleChangedNotification]) else { continue }
                        if await monitor.wait(after: mark, within: .milliseconds(3)) { heard += 1 }
                    }
                    return heard
                }
            }
            let talking = Task { @MainActor in
                var n = 0
                while !Task.isCancelled {
                    n += 1
                    window.title = "\(n)"
                    NSAccessibility.post(element: window, notification: .titleChanged)
                    await Task.yield()
                }
            }
            defer { talking.cancel() }
            return await group.reduce(0, +)
        }
        XCTAssertGreaterThan(heard, 0)
    }
}
