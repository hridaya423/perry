import CoreGraphics
import Foundation
import PerryBrain
import XCTest
@testable import Perry

final class VerifiedPlanTests: XCTestCase {
    private func ctl(
        _ label: String, role: String = "AXButton", value: String? = nil, enabled: Bool = true,
        frame: CGRect = CGRect(x: 0, y: 0, width: 80, height: 24)
    ) -> VerifiedControl {
        VerifiedControl(id: label, role: role, label: label, value: value, enabled: enabled, frame: frame)
    }

    private func field(_ label: String, value: String? = nil) -> VerifiedControl {
        ctl(label, role: "AXTextField", value: value)
    }

    private func plan(_ json: String, _ clock: FakeClock = FakeClock(), evidence: Duration = .seconds(4), total: Duration = .seconds(45)) throws -> VerifiedPlan {
        try VerifiedPlan(wire: JSONValue(parsing: Data(json.utf8)), timing: clock.timing(evidence: evidence, total: total))
    }

    private func run(_ plan: VerifiedPlan, _ app: FakeApp) async throws -> Int {
        try await plan.run(read: { try app.read(valueLabels: $0) }, perform: { try app.perform($0, $1) })
    }

    private func expectFailure(
        _ reason: VerifiedPlanError.Reason, step: Int, verified: Int = 0, sideEffect: Bool = false,
        _ plan: VerifiedPlan, _ app: FakeApp, file: StaticString = #filePath, line: UInt = #line
    ) async {
        do {
            _ = try await run(plan, app)
            XCTFail("expected \(reason)", file: file, line: line)
        } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, reason, file: file, line: line)
            XCTAssertEqual(error.step, step, file: file, line: line)
            XCTAssertEqual(error.verified, verified, file: file, line: line)
            XCTAssertEqual(error.possibleSideEffect, sideEffect, file: file, line: line)
        } catch {
            XCTFail("unexpected error \(error)", file: file, line: line)
        }
    }

    private func step(_ json: String) -> String { #"{"steps":[\#(json)]}"# }

    func testTheExamplePlanRunsInOrderWithoutSleepingOnSuccess() async throws {
        let clock = FakeClock()
        let app = FakeApp([field("City", value: ""), ctl("Next")]) { action, control, screen in
            switch (action, control.label) {
            case (.setValue(let text), "City"): screen = [self.field("City", value: text), self.ctl("Next")]
            case (.click, "Next"): screen = [self.ctl("Summary", role: "AXStaticText")]
            default: XCTFail("unexpected \(action) on \(control.label)")
            }
        }
        let subject = try plan("""
        {"steps":[
          ["set","City","","Paris"],
          ["click","Next","Summary"],
          ["wait","Summary"]]}
        """, clock)
        let count = try await run(subject, app)
        XCTAssertEqual(count, 3)
        XCTAssertEqual(app.readCount, 3)
        XCTAssertEqual(app.performed.map(\.action), [.setValue("Paris"), .click])
        XCTAssertEqual(app.performed.map(\.label), ["City", "Next"])
        XCTAssertEqual(clock.sleeps, [], "evidence was already there, so nothing waited")
    }

    func testOnlyTheProvenBranchMayEditTheWindow() async throws {
        let graph = try plan("""
        {"steps":[["branch","Details","Domestic","Abroad"],
            ["set","City","","London"],["else","Abroad"],
            ["set","City","","Paris"],["end","Details"],["wait","City"],
            ["set","Name","","Sam"]]}
        """)
        for outcome in [["Domestic"], ["Abroad"], ["Domestic", "Abroad"]] {
            let app = FakeApp([ctl("Details")]) { action, target, screen in
                if case .setValue(let text) = action, let index = screen.firstIndex(where: { $0.label == target.label }) {
                    screen[index] = self.field(target.label, value: text)
                } else {
                    screen = outcome.map { self.ctl($0, role: "AXStaticText") } + [self.field("City", value: ""), self.field("Name", value: "")]
                }
            }
            if outcome.count == 2 {
                await expectFailure(.labelAmbiguous, step: 0, sideEffect: true, graph, app)
                XCTAssertEqual(app.performed.map(\.action), [.click])
            } else {
                let count = try await run(graph, app)
                XCTAssertEqual(count, 4)
                XCTAssertEqual(app.performed.map(\.action), [.click, .setValue(outcome == ["Domestic"] ? "London" : "Paris"), .setValue("Sam")])
            }
        }
    }

    func testSensitiveTargetsAreRefusedAtValidation() {
        let clicks = ["Delete", "Send", "Pay now", "Password", "Sign Out", "Empty Trash", "Confirm purchase"].map { #"["click","\#($0)","Done"]"# }
        let fields = ["Password", "New passcode", "Passphrase"].map { #"["set","\#($0)","","x"]"# }
        for json in clicks + fields {
            XCTAssertThrowsError(try plan(step(json)), json) { error in
                XCTAssertEqual((error as? VerifiedPlanError)?.reason, .sensitiveTarget, json)
                XCTAssertEqual((error as? VerifiedPlanError)?.step, 0)
            }
        }
    }

    func testAnAmbiguousLabelStopsBeforeAnyAction() async throws {
        let app = FakeApp([ctl("Next"), ctl("Next")])
        let subject = try plan(step(#"["click","Next","Done"]"#))
        await expectFailure(.labelAmbiguous, step: 0, subject, app)
        XCTAssertEqual(app.performed.count, 0)
    }

    func testAnAmountKeepsItsUnit() {
        for (typed, shown) in [("30", "30%"), ("12", "12 pt"), ("1.5", "1.50"), ("-4", "-4°")] { XCTAssertTrue(VerifiedPlan.isSameAmount(typed, shown), shown) }
        for (typed, shown) in [("30", "300%"), ("30", ""), ("3", "3 of 12"), ("2026", "2026-12-23"), ("7", "Room 7 upstairs"), ("Paris", "Paris ")] { XCTAssertFalse(VerifiedPlan.isSameAmount(typed, shown), shown) }
    }

    func testSetValueOnlyTouchesPlainTextFields() async throws {
        for role in ["AXSecureTextField", "AXTextArea", "AXSearchField", "AXComboBox", "AXButton", "AXStaticText"] {
            let app = FakeApp([ctl("City", role: role, value: "")])
            let subject = try plan(step(#"["set","City","","x"]"#))
            await expectFailure(.wrongRole, step: 0, subject, app)
            XCTAssertEqual(app.performed.count, 0, role)
        }
    }

    func testTheExpectedValuePreconditionIsExact() async throws {
        for current in ["Pari", "paris ", "Paris\u{200B}", "x"] {
            let app = FakeApp([field("City", value: current)])
            let subject = try plan(step(#"["set","City","Paris","Rome"]"#))
            await expectFailure(.valueMismatch, step: 0, subject, app)
            XCTAssertEqual(app.performed.count, 0, current)
        }
    }

    func testAnIgnoredWriteIsNotRetriedAndFailsWithASideEffectFlag() async throws {
        let clock = FakeClock()
        let app = FakeApp([field("City", value: "")])
        let subject = try plan(step(#"["set","City","","Rome"]"#), clock, evidence: .seconds(2))
        await expectFailure(.readbackMismatch, step: 0, sideEffect: true, subject, app)
        XCTAssertEqual(app.performed.count, 1, "no mutation retries")
        XCTAssertLessThanOrEqual(clock.elapsed, .seconds(2))
    }

    func testErrorsNeverCarryRawValuesOrLabels() async throws {
        struct Leaky: Error, CustomStringConvertible { var description: String { "token=sk-live-12345 City" } }
        let app = FakeApp([field("City", value: "")], failing: Leaky())
        let subject = try plan(step(#"["set","City","","4111-1111"]"#))
        do {
            _ = try await run(subject, app)
            XCTFail("expected failure")
        } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, .actionFailed)
            XCTAssertTrue(error.possibleSideEffect)
            let text = [error.description, error.localizedDescription, String(describing: error), String(reflecting: error)].joined()
            for secret in ["sk-live", "4111", "City", "token"] { XCTAssertFalse(text.contains(secret), secret) }
        }
    }

    func testACancelledTaskDoesNotStartAnything() async throws {
        let app = FakeApp([ctl("Next")]) { _, _, screen in screen = [self.ctl("Done")] }
        let subject = try plan(step(#"["click","Next","Done"]"#))
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await self.run(subject, app)
        }
        await expectCancellation(try await task.value)
        XCTAssertEqual(app.performed.count, 0)
    }
}

private func expectCancellation<T>(
    _ body: @autoclosure () async throws -> T, file: StaticString = #filePath, line: UInt = #line
) async {
    do {
        _ = try await body()
        XCTFail("expected cancellation", file: file, line: line)
    } catch is CancellationError {
    } catch {
        XCTFail("expected CancellationError, got \(error)", file: file, line: line)
    }
}

final class FakeClock: @unchecked Sendable {
    private let lock = NSLock()
    private var time = Duration.zero
    private var slept: [Duration] = []
    private let cancelOnSleep: Bool

    init(cancelOnSleep: Bool = false) { self.cancelOnSleep = cancelOnSleep }

    var elapsed: Duration { lock.withLock { time } }
    var sleeps: [Duration] { lock.withLock { slept } }

    func timing(evidence: Duration = .seconds(4), total: Duration = .seconds(45)) -> VerifiedPlan.Timing {
        VerifiedPlan.Timing(
            now: { [self] in elapsed },
            sleep: { [self] duration in
                if cancelOnSleep { throw CancellationError() }
                try Task.checkCancellation()
                lock.withLock {
                    time += duration
                    slept.append(duration)
                }
            },
            evidenceTimeout: evidence, totalTimeout: total
        )
    }
}

final class FakeApp: @unchecked Sendable {
    struct Performed {
        let action: VerifiedAction
        let label: String
        let idWasFromLatestRead: Bool
    }

    typealias Screen = [VerifiedControl]
    private let lock = NSLock()
    private var screen: Screen
    private var reads = 0
    private var log: [Performed] = []
    private var performedOnce = false
    private let onRead: (Int, inout Screen) -> Void
    private let onPerform: (VerifiedAction, VerifiedControl, inout Screen) -> Void
    private let readError: Error?
    private let performError: Error?
    private let failReadsAfterPerform: Error?
    private let cancelsOnFailure: Bool

    init(
        _ screen: Screen,
        onPerform: @escaping (VerifiedAction, VerifiedControl, inout Screen) -> Void = { _, _, _ in },
        onRead: @escaping (Int, inout Screen) -> Void = { _, _ in },
        readError: Error? = nil, failing: Error? = nil, failReadsAfterPerform: Error? = nil, cancelsOnFailure: Bool = false
    ) {
        self.screen = screen
        self.onRead = onRead
        self.onPerform = onPerform
        self.readError = readError
        self.performError = failing
        self.failReadsAfterPerform = failReadsAfterPerform
        self.cancelsOnFailure = cancelsOnFailure
    }

    var performed: [Performed] { lock.withLock { log } }
    var readCount: Int { lock.withLock { reads } }

    func read(valueLabels: Set<String>) throws -> [VerifiedControl] {
        try lock.withLock {
            reads += 1
            if let readError { throw readError }
            if performedOnce, let failReadsAfterPerform { throw failReadsAfterPerform }
            onRead(reads, &screen)
            return screen.map { control in
                VerifiedControl(
                    id: "r\(reads)/\(control.id)", role: control.role, label: control.label,
                    value: valueLabels.contains(control.label) ? control.value : nil,
                    enabled: control.enabled, frame: control.frame
                )
            }
        }
    }

    func perform(_ action: VerifiedAction, _ control: VerifiedControl) throws {
        try lock.withLock {
            log.append(Performed(action: action, label: control.label, idWasFromLatestRead: control.id.hasPrefix("r\(reads)/")))
            performedOnce = true
            if let performError {
                if cancelsOnFailure { withUnsafeCurrentTask { $0?.cancel() } }
                throw performError
            }
            onPerform(action, control, &screen)
        }
    }
}
