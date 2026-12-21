import Foundation
import XCTest
import PerryBrain
import PerryRuntimes
@testable import Perry

final class UIStepsSafetyTests: XCTestCase {
    private func makeFixture() throws -> (ScreenWorkerService, CuaFakeDriver) {
        let driver = try CuaFakeDriver(stopsDrivers: false)
        try driver.mark("shared-target")
        try driver.mark("press-delay")
        return (driver.install(in: self), driver)
    }

    private func pressCount(in driver: CuaFakeDriver) -> Int {
        driver.calls(named: "press_key").count
    }

    private func steps(_ count: Int) -> JSONValue {
        .object(["steps": .array((0..<count).map { _ in .object(["action": .string("key"), "key": .string("Return")]) })])
    }

    func testStoppingMidBatchRunsNoFurtherSteps() async throws {
        let (service, driver) = try makeFixture()
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        do {
            try await service.withWorker(scope: .foreground, resources: []) { worker in
                lease.set(worker, for: context.runID)
                defer { lease.set(nil, for: context.runID) }
                _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
                let batch = Task { await host.handle(ToolCall(id: "steps", name: "ui.steps", arguments: self.steps(3)), context: context) }
                var attempts = 0
                while self.pressCount(in: driver) == 0, attempts < 300 {
                    attempts += 1
                    try await Task.sleep(for: .milliseconds(10))
                }
                XCTAssertEqual(self.pressCount(in: driver), 1)
                batch.cancel()
                let result = await batch.value
                XCTAssertTrue(result.isError, "\(result)")
            }
        } catch is CancellationError {
        }
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(pressCount(in: driver), 1)
    }

    func testPointerStepsStopWhenTheTargetAppIsNotInFront() async throws {
        let (service, driver) = try makeFixture()
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations, onActuation: { _, _ in }).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let result = await host.handle(ToolCall(id: "steps", name: "ui.steps", arguments: self.steps(2)), context: context)
            XCTAssertTrue(result.isError)
            XCTAssertTrue("\(result)".contains("The app I was using is no longer in front, so I stopped."), "\(result)")
        }
        XCTAssertEqual(pressCount(in: driver), 0)
    }

    func testOverlayClickIsOneWorkerWriteAndNeverMovesTheUsersPointer() async throws {
        let (service, driver) = try makeFixture()
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let shown = LockedCount()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations, onActuation: { _, _ in shown.increment() }).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        let before = CGEvent(source: nil)?.location
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let result = await host.handle(ToolCall(id: "click", name: "ui.click", arguments: .object(["elementID": .string("e1")])), context: context)
            XCTAssertFalse(result.isError, "\(result)")
        }
        XCTAssertEqual(CGEvent(source: nil)?.location, before)
        XCTAssertEqual(shown.value, 1)
        XCTAssertEqual(driver.calls(named: "click").count, 1, "one click request reached the worker")
    }

    func testClickStopsWhenTheObservedWindowIsGone() async throws {
        let (service, driver) = try makeFixture()
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            try driver.mark("window-id", contents: "2")
            let click = await host.handle(ToolCall(id: "click", name: "ui.click", arguments: .object(["elementID": .string("e1")])), context: context)
            XCTAssertTrue(click.isError, "\(click)")
            let batch = await host.handle(ToolCall(id: "steps", name: "ui.steps", arguments: self.steps(2)), context: context)
            XCTAssertTrue(batch.isError, "\(batch)")
        }
        XCTAssertEqual(driver.calls(named: "click").count, 0)
        XCTAssertEqual(pressCount(in: driver), 0)
    }

    func testStoppingAtTheOverlayBeatsTheClick() async throws {
        let (service, driver) = try makeFixture()
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let running = CancellableTask()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations, onActuation: { _, _ in running.cancel() }).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        do {
            try await service.withWorker(scope: .foreground, resources: []) { worker in
                lease.set(worker, for: context.runID)
                defer { lease.set(nil, for: context.runID) }
                _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
                let click = Task { await host.handle(ToolCall(id: "click", name: "ui.click", arguments: .object(["elementID": .string("e1")])), context: context) }
                running.set(click)
                let result = await click.value
                XCTAssertTrue(result.isError, "\(result)")
            }
        } catch is CancellationError {
        }
        XCTAssertEqual(driver.calls(named: "click").count, 0)
    }
}

private final class LockedCount: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0

    var value: Int {
        lock.lock()
        defer { lock.unlock() }
        return count
    }

    func increment() {
        lock.lock()
        count += 1
        lock.unlock()
    }
}

private final class CancellableTask: @unchecked Sendable {
    private let lock = NSLock()
    private var task: Task<ToolResult, Never>?
    private var cancelled = false

    func set(_ task: Task<ToolResult, Never>) {
        lock.lock()
        self.task = task
        let late = cancelled
        lock.unlock()
        if late { task.cancel() }
    }

    func cancel() {
        lock.lock()
        cancelled = true
        let task = task
        lock.unlock()
        task?.cancel()
    }
}
