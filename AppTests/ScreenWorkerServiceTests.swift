import XCTest
@testable import Perry

@MainActor
final class ScreenWorkerServiceTests: XCTestCase {

    func testConflictingApplicationClaimsBlockInitialAndDynamicClaims() async throws {
        let service = ScreenWorkerService()
        let resource: Set<BackgroundTaskResource> = [.application("com.example.Editor")]
        let parked = parkedWorker(service: service, resources: resource)
        addTeardownBlock { parked.task.cancel() }
        let parkedStartedResult = await XCTWaiter.fulfillment(of: [parked.started], timeout: 1)
        XCTAssertEqual(parkedStartedResult, .completed)

        do {
            _ = try await service.withWorker(scope: .background, resources: resource) { _ in
                XCTFail("conflicting initial claim should not invoke the operation")
            }
            XCTFail("conflicting initial claim should fail")
        } catch let error as ScreenWorkerError {
            XCTAssertEqual(error, .resourceBusy)
        }

        parked.task.cancel()
        assertCancellation(await finish(parked.task))

        let secondParked = parkedWorker(service: service, resources: resource)
        addTeardownBlock { secondParked.task.cancel() }
        let secondParkedStartedResult = await XCTWaiter.fulfillment(of: [secondParked.started], timeout: 1)
        XCTAssertEqual(secondParkedStartedResult, .completed)
        let dynamic = try await service.withWorker(scope: .background, resources: []) { handle in
            do {
                try await handle.claimResources([.application("com.example.editor")])
                return false
            } catch let error as ScreenWorkerError {
                return error == .resourceBusy
            }
        }
        XCTAssertTrue(dynamic)
        secondParked.task.cancel()
        assertCancellation(await finish(secondParked.task))

        let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: file) }
        do {
            try await service.withWorker(scope: .background, resources: resource, wait: true) { _ in
                let prior = (try? Data(contentsOf: file)) ?? Data()
                try (prior + Data([1])).write(to: file)
                if prior.isEmpty { throw ScreenWorkerError.resourceBusy }
            }
            XCTFail("A failure after writing must reach the caller")
        } catch ScreenWorkerError.resourceBusy {}
        XCTAssertEqual(try Data(contentsOf: file), Data([1]))
    }

    func testForegroundCanUseAnotherAppWhileBackgroundWorkersAreFull() async throws {
        let service = ScreenWorkerService()
        let jobs = (0..<ScreenWorkerScope.background.capacity).map {
            parkedWorker(service: service, resources: [.application("com.example.Job\($0)")])
        }
        defer { for job in jobs { job.task.cancel() } }
        let started = await XCTWaiter.fulfillment(of: jobs.map(\.started), timeout: 1)
        XCTAssertEqual(started, .completed)
        let lease = ForegroundWorkerLease(), id = UUID()
        do {
            try await lease.withRun(id, workers: service) {
                let worker = try XCTUnwrap(lease.worker(for: id))
                try await worker.claimResources([.application("com.example.Editor")])
                do {
                    try await worker.claimResources([.application("com.example.Job0")])
                    XCTFail("An interactive request cannot take a background job's app")
                } catch ScreenWorkerError.resourceBusy {}
            }
        } catch {
            XCTFail("A fresh interactive run failed while its target was available: \(error)")
        }
        for job in jobs {
            job.task.cancel()
            assertCancellation(await finish(job.task))
        }
    }

    func testWorkspaceClaimsBlockAncestorsAndDescendantsButPermitSiblings() async throws {
        let service = ScreenWorkerService()
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("perry-claims-\(UUID())")
        let workspace = root.appendingPathComponent("task")
        try await service.withWorker(scope: .foreground, resources: [.workspace(workspace.path)]) { _ in
            for conflict in [root, workspace.appendingPathComponent("output")] {
                do {
                    try await service.withWorker(scope: .background, resources: [.workspace(conflict.path)]) { _ in
                        XCTFail("An overlapping workspace entered its operation")
                    }
                    XCTFail("An overlapping workspace was admitted")
                } catch let error as ScreenWorkerError {
                    XCTAssertEqual(error, .resourceBusy)
                }
            }
            let sibling = root.appendingPathComponent("task-2")
            let entered = try await service.withWorker(scope: .background, resources: [.workspace(sibling.path)]) { _ in
                true
            }
            XCTAssertTrue(entered)
        }
        let reclaimed = try await service.withWorker(scope: .background, resources: [.workspace(root.path)]) { _ in
            true
        }
        XCTAssertTrue(reclaimed)
    }

    func testWithWorkersStoppedBlocksAdmissionDuringClosureAndReopensAfter() async throws {
        let service = ScreenWorkerService()
        let parked = parkedWorker(service: service, resources: [])
        addTeardownBlock { parked.task.cancel() }
        let parkedStartedResult = await XCTWaiter.fulfillment(of: [parked.started], timeout: 1)
        XCTAssertEqual(parkedStartedResult, .completed)
        let closureEntered = expectation(description: "maintenance entered")
        let closureGate = TestContinuationGate()
        let maintenance = Task {
            try await service.withWorkersStopped {
                closureEntered.fulfill()
                await closureGate.wait()
            }
        }
        addTeardownBlock {
            maintenance.cancel()
            await closureGate.release()
            parked.task.cancel()
        }
        let closureEnteredResult = await XCTWaiter.fulfillment(of: [closureEntered], timeout: 1)
        XCTAssertEqual(closureEnteredResult, .completed)

        do {
            _ = try await service.withWorker(scope: .background, resources: []) { _ in
                XCTFail("admission should be closed during maintenance")
            }
            XCTFail("admission should be closed during maintenance")
        } catch let error as ScreenWorkerError {
            XCTAssertEqual(error, .admissionClosed)
        }

        await closureGate.release()
        assertSuccess(await finish(maintenance))
        let reopened = try await service.withWorker(scope: .background, resources: []) { _ in
            return true
        }
        XCTAssertTrue(reopened)
    }

    func testUncooperativeOperationSurfacesStopFailureButFreesClaims() async throws {
        let service = ScreenWorkerService()
        let resource: Set<BackgroundTaskResource> = [.application("com.example.Uncooperative")]
        let started = expectation(description: "uncooperative operation started")
        let gate = TestContinuationGate()
        let task = Task {
            try await service.withWorker(scope: .background, resources: resource) { _ in
                started.fulfill()
                await gate.wait()
            }
        }
        addTeardownBlock { task.cancel(); await gate.release() }
        let startedResult = await XCTWaiter.fulfillment(of: [started], timeout: 1)
        XCTAssertEqual(startedResult, .completed)
        task.cancel()

        assertFailure(await finish(task), equals: .operationDidNotStop)

        let reclaimed = try await service.withWorker(scope: .background, resources: resource) { _ in
            return true
        }
        XCTAssertTrue(reclaimed)
        await gate.release()
        _ = await finish(task)
    }

    private func parkedWorker(
        service: ScreenWorkerService,
        resources: Set<BackgroundTaskResource>
    ) -> (task: Task<Void, Error>, started: XCTestExpectation) {
        let started = expectation(description: "worker started")
        let task = Task {
            try await service.withWorker(scope: .background, resources: resources) { _ in
                started.fulfill()
                try await Task.sleep(for: .seconds(10))
            }
        }
        return (task, started)
    }

    private func finish(_ task: Task<Void, Error>) async -> Result<Void, Error> {
        let completed = expectation(description: "task completed")
        let waiter = Task {
            let result = await task.result
            completed.fulfill()
            return result
        }
        let completionResult = await XCTWaiter.fulfillment(of: [completed], timeout: 1)
        XCTAssertEqual(completionResult, .completed)
        guard completionResult == .completed else {
            return .failure(ScreenWorkerTestError.timeout)
        }
        return await waiter.value
    }

    private func assertCancellation(_ result: Result<Void, Error>) {
        guard case .failure(let error) = result else {
            XCTFail("expected CancellationError")
            return
        }
        XCTAssertTrue(error is CancellationError, "unexpected error: \(error)")
    }

    private func assertSuccess(_ result: Result<Void, Error>) {
        guard case .success = result else {
            XCTFail("unexpected task failure: \(String(describing: result))")
            return
        }
    }

    private func assertFailure(_ result: Result<Void, Error>, equals expected: ScreenWorkerError) {
        guard case .failure(let error) = result else {
            XCTFail("expected \(expected)")
            return
        }
        XCTAssertEqual(error as? ScreenWorkerError, expected)
    }
}

private enum ScreenWorkerTestError: Error {
    case timeout
}

private actor TestContinuationGate {
    private var waiter: CheckedContinuation<Void, Never>?
    private var released = false

    func wait() async {
        if released { return }
        await withCheckedContinuation { continuation in
            waiter = continuation
        }
    }

    func release() {
        released = true
        waiter?.resume()
        waiter = nil
    }
}
