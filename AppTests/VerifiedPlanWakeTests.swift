import CoreGraphics
import Foundation
import PerryBrain
import XCTest
@testable import Perry

final class VerifiedPlanWakeTests: XCTestCase {
    private final class Recorder: @unchecked Sendable {
        private let lock = NSLock()
        private var waits: [Duration] = []

        var wakes: [Duration] { lock.withLock { waits } }
        func wake(_ delay: Duration) { lock.withLock { waits.append(delay) } }
    }

    private func ctl(_ label: String, role: String = "AXButton", value: String? = nil) -> VerifiedControl {
        VerifiedControl(id: label, role: role, label: label, value: value, enabled: true,
                        frame: CGRect(x: 0, y: 0, width: 80, height: 24))
    }

    private func field(_ label: String, _ value: String) -> VerifiedControl {
        ctl(label, role: "AXTextField", value: value)
    }

    private func run(
        _ json: String, _ app: FakeApp, clock: FakeClock = FakeClock(),
        wake: (@Sendable (Duration) async throws -> Void)? = nil
    ) async throws -> Int {
        let plan = try VerifiedPlan(wire: JSONValue(parsing: Data(json.utf8)), timing: clock.timing())
        return try await plan.run(
            read: { labels in
                return try app.read(valueLabels: labels)
            },
            perform: { try app.perform($0, $1) },
            wake: wake
        )
    }

    func testWakeStandsInForTheSleepAndKeepsItsBound() async throws {
        let app = FakeApp([field("City", "")], onRead: { reads, screen in
            if reads == 3 { screen = [self.field("City", "Rome")] }
        })
        let recorder = Recorder()
        let clock = FakeClock()
        _ = try await run(#"{"steps":[["set","City","","Rome"]]}"#, app, clock: clock, wake: { recorder.wake($0) })
        XCTAssertEqual(recorder.wakes, [.milliseconds(25)])
        XCTAssertEqual(clock.sleeps, [])
    }

    func testWithoutAWakeTheScheduleIsTheOldSleep() async throws {
        let app = FakeApp([field("City", "")], onRead: { reads, screen in
            if reads == 3 { screen = [self.field("City", "Rome")] }
        })
        let clock = FakeClock()
        _ = try await run(#"{"steps":[["set","City","","Rome"]]}"#, app, clock: clock)
        XCTAssertEqual(clock.sleeps, [.milliseconds(25)])
    }

    func testCancellationDuringAWakeEndsThePlanWithoutAnotherAction() async throws {
        let app = FakeApp([field("City", "")])
        do {
            _ = try await run(#"{"steps":[["set","City","","Rome"]]}"#, app, wake: { _ in throw CancellationError() })
            XCTFail("expected cancellation")
        } catch is CancellationError {
            XCTAssertEqual(app.performed.count, 1, "the write happened once and was never repeated")
        }
    }
}
