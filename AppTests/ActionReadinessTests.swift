import AppKit
import XCTest
@testable import Perry

final class ActionReadinessTests: XCTestCase {
    private func elapsed(_ body: () async -> Void) async -> Duration {
        let clock = ContinuousClock()
        let start = clock.now
        await body()
        return clock.now - start
    }

    func testSettleGivesUpWhenNothingChanges() async {
        let monitor = AXAppChangeMonitor()
        var settled = true
        let took = await elapsed {
            settled = await monitor.settle(since: monitor.changeCount, firstChange: .milliseconds(100), quiet: .milliseconds(40), limit: .seconds(4))
        }
        XCTAssertFalse(settled)
        XCTAssertGreaterThanOrEqual(took, .milliseconds(90))
        XCTAssertLessThan(took, .seconds(3), "gives up at the first-change bound, not the limit")
    }

    func testSettleReturnsOnceTheChangeGoesQuiet() async {
        let monitor = AXAppChangeMonitor()
        let mark = monitor.changeCount
        let change = Task {
            try? await Task.sleep(for: .milliseconds(30))
            monitor.noteSignal()
        }
        var settled = false
        let took = await elapsed {
            settled = await monitor.settle(since: mark, firstChange: .seconds(5), quiet: .milliseconds(40), limit: .seconds(6))
        }
        await change.value
        XCTAssertTrue(settled)
        XCTAssertLessThan(took, .seconds(3), "returns at the change plus the quiet period, not at the limit")
    }

    func testAChangeBetweenArmingAndWaitingIsNotMissed() async {
        let monitor = AXAppChangeMonitor()
        let mark = monitor.changeCount
        monitor.noteSignal()
        var settled = false
        let took = await elapsed {
            settled = await monitor.settle(since: mark, firstChange: .seconds(5), quiet: .milliseconds(40), limit: .seconds(6))
        }
        XCTAssertTrue(settled)
        XCTAssertLessThan(took, .seconds(3))
    }

    func testDriverTimeCountsTowardQuietWindow() async throws {
        let monitor = AXAppChangeMonitor()
        monitor.noteSignal()
        try await Task.sleep(for: .milliseconds(220))
        let took = await elapsed {
            let changed = await monitor.settle(since: 0, firstChange: .seconds(1), quiet: .milliseconds(200), limit: .seconds(1))
            XCTAssertTrue(changed)
        }
        XCTAssertLessThan(took, .milliseconds(150))
    }

    func testAChangeBeforeArmingDoesNotCount() async {
        let monitor = AXAppChangeMonitor()
        monitor.noteSignal()
        var settled = true
        _ = await elapsed {
            settled = await monitor.settle(since: monitor.changeCount, firstChange: .milliseconds(80), quiet: .milliseconds(40), limit: .milliseconds(300))
        }
        XCTAssertFalse(settled)
    }

    func testEndlessChangeStopsAtTheLimit() async {
        let monitor = AXAppChangeMonitor()
        let churn = Task {
            while !Task.isCancelled {
                monitor.noteSignal()
                try? await Task.sleep(for: .milliseconds(10))
            }
        }
        let took = await elapsed {
            _ = await monitor.settle(since: monitor.changeCount, firstChange: .milliseconds(200), quiet: .milliseconds(400), limit: .milliseconds(500))
        }
        churn.cancel()
        XCTAssertGreaterThanOrEqual(took, .milliseconds(450), "constant change never goes quiet, so only the limit ends it")
        XCTAssertLessThan(took, .seconds(3))
    }

    func testStopEndsTheSettleWaitAtOnce() async {
        let monitor = AXAppChangeMonitor()
        let waiting = Task {
            await monitor.settle(since: monitor.changeCount, firstChange: .seconds(20), quiet: .milliseconds(40), limit: .seconds(20))
        }
        try? await Task.sleep(for: .milliseconds(50))
        let took = await elapsed {
            waiting.cancel()
            _ = await waiting.value
        }
        XCTAssertLessThan(took, .seconds(10))
    }

    func testAStopThatArrivesBeforeTheWaitStartsStillEndsIt() async {
        let monitor = AXAppChangeMonitor()
        let waiting = Task {
            await monitor.settle(since: monitor.changeCount, firstChange: .seconds(20), quiet: .milliseconds(40), limit: .seconds(20))
        }
        waiting.cancel()
        let took = await elapsed { _ = await waiting.value }
        XCTAssertLessThan(took, .seconds(10))
    }

    func testWaitingForActivationIsBounded() async {
        let took = await elapsed {
            _ = await waitUntilActive(NSRunningApplication.current, within: .milliseconds(100))
        }
        XCTAssertLessThan(took, .seconds(5))
    }

    func testStopEndsTheActivationWaitAtOnce() async throws {
        let app = try XCTUnwrap(NSWorkspace.shared.runningApplications.first { !$0.isActive && $0.processIdentifier != getpid() })
        let waiting = Task { _ = await waitUntilActive(app, within: .seconds(20)) }
        try await Task.sleep(for: .milliseconds(50))
        let took = await elapsed {
            waiting.cancel()
            await waiting.value
        }
        XCTAssertLessThan(took, .seconds(10))
    }

    func testSettlePolicyFollowsTheLastOperation() {
        let point = ComputerTarget.point(ComputerCoordinates(x: 1, y: 2))
        XCTAssertEqual(PostActionSettle(.click(point)), .click)
        XCTAssertEqual(PostActionSettle(.pressKey(key: "return", modifiers: nil, target: nil)), .key)
        XCTAssertEqual(PostActionSettle(.steps([.click(point), .pressKey(key: "return", modifiers: nil, target: nil)])), .key)
        XCTAssertNil(PostActionSettle(.typeText(text: "a", target: nil)))
        XCTAssertNil(PostActionSettle(.steps([.pressKey(key: "return", modifiers: nil, target: nil), .typeText(text: "a", target: nil)])))
    }

    func testOneRunsMonitorNeverEndsAnothersWait() async {
        let first = AXAppChangeMonitor()
        let second = AXAppChangeMonitor()
        let mark = first.changeCount
        let waiting = Task {
            await first.settle(since: mark, firstChange: .seconds(20), quiet: .milliseconds(20), limit: .seconds(20))
        }
        try? await Task.sleep(for: .milliseconds(30))
        second.noteSignal()
        _ = await second.settle(since: 0, firstChange: .milliseconds(20), quiet: .milliseconds(10), limit: .milliseconds(50))
        second.release()
        let stopped = Task { await second.settle(since: second.changeCount, firstChange: .seconds(20), quiet: .milliseconds(40), limit: .seconds(20)) }
        stopped.cancel()
        _ = await stopped.value
        first.noteSignal()
        let settled = await waiting.value
        XCTAssertTrue(settled, "the first monitor was still waiting for its own change; nothing done to the second ended it early")
    }

    func testEachWatchGetsItsOwnMonitor() throws {
        let operation = ComputerAction.Operation.pressKey(key: "return", modifiers: nil, target: nil)
        let one = SettleWatch.arm(operation, pid: getpid())
        let two = SettleWatch.arm(operation, pid: getpid())
        defer {
            one?.release()
            two?.release()
        }
        try XCTSkipIf(one == nil || two == nil, "Accessibility is not granted to the test host")
        XCTAssertFalse(one?.changes === two?.changes)
    }

    func testReleasedMonitorLeavesNothingWatching() {
        let monitor = AXAppChangeMonitor()
        monitor.release()
        monitor.release()
        XCTAssertEqual(monitor.changeCount, 0)
    }
}
