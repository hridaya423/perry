import XCTest
import PerryCore
@testable import PerryBrain

private final class Journal: @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String] = []
    func add(_ entry: String) { lock.withLock { entries.append(entry) } }
    var all: [String] { lock.withLock { entries } }
}

private final class Box<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: Value
    init(_ value: Value) { stored = value }
    var value: Value {
        get { lock.withLock { stored } }
        set { lock.withLock { stored = newValue } }
    }
}

private func eventually(_ seconds: Double = 2, _ condition: @Sendable () -> Bool) async -> Bool {
    let deadline = Date().addingTimeInterval(seconds)
    while Date() < deadline {
        if condition() { return true }
        try? await Task.sleep(nanoseconds: 5_000_000)
    }
    return condition()
}

private final class TailProvider: ModelProvider, @unchecked Sendable {
    let id: ProviderID = "tail"
    let displayName = "Tail"
    let capabilities: ModelCapabilities = [.tools, .streaming]
    private let lock = NSLock()
    private let head: [ModelEvent]
    private let tail: @Sendable (TailProvider) async throws -> Void
    private let journal: Journal
    private var requestLog: [ModelRequest] = []
    var requests: [ModelRequest] { lock.withLock { requestLog } }

    init(head: [ModelEvent], journal: Journal, tail: @escaping @Sendable (TailProvider) async throws -> Void = { _ in }) {
        self.head = head
        self.journal = journal
        self.tail = tail
    }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let turn = lock.withLock { () -> Int in
            requestLog.append(request)
            return requestLog.count
        }
        journal.add("turn:\(turn)")
        return AsyncThrowingStream { continuation in
            let task = Task {
                guard turn == 1 else {
                    continuation.yield(.textDelta("Done"))
                    continuation.yield(.done(.endTurn))
                    continuation.finish()
                    return
                }
                for event in head { continuation.yield(event) }
                do {
                    try await tail(self)
                    journal.add("tail-end")
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    func warm() async {}
}

private final class LoopRef: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: AgentLoop?
    var loop: AgentLoop? {
        get { lock.withLock { stored } }
        set { lock.withLock { stored = newValue } }
    }
}

final class StreamTailOverlapTests: XCTestCase {
    private func writer(_ name: String, journal: Journal, work: @escaping @Sendable () async throws -> Void = {}) -> RecordingExecutor {
        let executor = RecordingExecutor(spec: ToolSpec(name: name, description: name, inputSchema: toolSchema([:]), tier: .yellow))
        executor.body = { call in
            journal.add("start:\(call.id)")
            try await work()
            journal.add("end:\(call.id)")
            return .text(call.id, "ok")
        }
        return executor
    }

    private func reader(_ name: String, journal: Journal) -> RecordingExecutor {
        let executor = RecordingExecutor(spec: ToolSpec(name: name, description: name, inputSchema: toolSchema([:]), tier: .green, readOnly: true))
        executor.body = { call in
            journal.add("start:\(call.id)")
            defer { journal.add("end:\(call.id)") }
            return .text(call.id, "ok")
        }
        return executor
    }

    private func call(_ id: String, _ name: String) -> ModelEvent {
        .toolCall(ToolCall(id: id, name: name, arguments: .object([:])))
    }

    private func run(_ loop: AgentLoop) async -> [AgentLoopEvent] {
        var events: [AgentLoopEvent] = []
        for await event in loop.run(system: "s", messages: [.user([.text("go")])], context: ToolContext(surface: .agent)) { events.append(event) }
        return events
    }

    private func finish(_ events: [AgentLoopEvent]) -> AgentFinish? {
        events.compactMap { event -> AgentFinish? in
            if case .finished(let reason) = event { return reason }
            return nil
        }.last
    }

    private func toolResultIDs(_ request: ModelRequest) -> [String] {
        request.messages.compactMap { message -> String? in
            if case .toolResult(let id, _, _) = message { return id }
            return nil
        }
    }

    func testCommittedWriteRunsWhileTheStreamTailIsOpenAndNextTurnWaitsForTheTail() async {
        let journal = Journal()
        let write = writer("files.write", journal: journal)
        let provider = TailProvider(head: [call("w", "files.write"), .done(.toolUse)], journal: journal) { _ in
            _ = await eventually { journal.all.contains("end:w") }
        }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [write])))
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(journal.all, ["turn:1", "start:w", "end:w", "tail-end", "turn:2"],
                       "the write must finish before the tail does, and the next model turn must wait for the tail")
        XCTAssertEqual(toolResultIDs(provider.requests[1]), ["w"])
    }

    func testAToolCallWithoutAToolUseStopReasonNeverRuns() async {
        for stop in [ModelStopReason.endTurn, .other("content_filter")] {
            let journal = Journal()
            let write = writer("files.write", journal: journal)
            let provider = TailProvider(head: [call("w", "files.write"), .done(stop)], journal: journal)
            let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [write])))
            guard case .failed = finish(events) else { return XCTFail("expected failure for \(stop), got \(String(describing: finish(events)))") }
            XCTAssertEqual(write.callCount, 0)
            XCTAssertEqual(provider.requests.count, 1)
        }
    }

    func testAWriteNeverStartsBeforeTheStopReasonArrives() async {
        let journal = Journal()
        let write = writer("files.write", journal: journal)
        let started = Box(false)
        let provider = TailProvider(head: [call("w", "files.write")], journal: journal) { _ in
            started.value = await eventually(0.15) { write.callCount > 0 }
        }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [write])))
        XCTAssertFalse(started.value)
        guard case .failed = finish(events) else { return XCTFail("a response with no stop reason must fail, got \(String(describing: finish(events)))") }
        XCTAssertEqual(write.callCount, 0)
    }

    func testContentAfterTheCommitIsIgnored() async {
        let journal = Journal()
        let write = writer("files.write", journal: journal)
        let late = writer("files.delete", journal: journal)
        let provider = TailProvider(
            head: [call("w", "files.write"), .done(.toolUse), .textDelta("late"), call("x", "files.delete"), .usage(inputTokens: 1, outputTokens: 1)],
            journal: journal
        )
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [write, late])))
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(late.callCount, 0)
        XCTAssertEqual(provider.requests[1].messages.last, .toolResult(callID: "w", content: [.text("ok")], isError: false))
        XCTAssertFalse(events.contains(.textDelta("late")))
    }

    func testTailFailureAfterCommitIsReportedAndStartsNoFurtherTurn() async {
        let journal = Journal()
        let write = writer("files.write", journal: journal)
        let provider = TailProvider(head: [call("w", "files.write"), .done(.toolUse)], journal: journal) { _ in
            _ = await eventually { journal.all.contains("end:w") }
            throw ModelProviderError(kind: .network, provider: "tail", message: "reset")
        }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [write])))
        guard case .providerError = finish(events) else { return XCTFail("expected providerError, got \(String(describing: finish(events)))") }
        XCTAssertEqual(write.callCount, 1)
        XCTAssertEqual(provider.requests.count, 1)
    }

    func testStopDuringTheTailEndsInterruptedWithoutAnotherTurn() async {
        let journal = Journal()
        let ref = LoopRef()
        let write = writer("files.write", journal: journal)
        let provider = TailProvider(head: [call("w", "files.write"), .done(.toolUse)], journal: journal) { _ in
            _ = await eventually { journal.all.contains("end:w") }
            await ref.loop?.interrupt()
            try await Task.sleep(nanoseconds: 20_000_000_000)
        }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [write]))
        ref.loop = loop
        let events = await run(loop)
        XCTAssertEqual(finish(events), .interrupted)
        XCTAssertEqual(provider.requests.count, 1)
    }

    func testStopCancelsACommittedWriteInFlight() async {
        let journal = Journal()
        let ref = LoopRef()
        let cancelled = Box(false)
        let write = writer("files.write", journal: journal) {
            do { try await Task.sleep(nanoseconds: 20_000_000_000) } catch { cancelled.value = true; throw error }
        }
        let provider = TailProvider(head: [call("w", "files.write"), .done(.toolUse)], journal: journal) { _ in
            _ = await eventually { write.callCount == 1 }
            await ref.loop?.interrupt()
            try await Task.sleep(nanoseconds: 20_000_000_000)
        }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [write]))
        ref.loop = loop
        let events = await run(loop)
        XCTAssertEqual(finish(events), .interrupted)
        XCTAssertTrue(cancelled.value)
        XCTAssertEqual(provider.requests.count, 1)
    }

    func testPauseHoldsTheNextCommittedWriteWhileTheTailIsOpen() async {
        let journal = Journal()
        let ref = LoopRef()
        let first = writer("files.write", journal: journal) { await ref.loop?.pause() }
        let second = writer("files.move", journal: journal)
        let secondRanWhilePaused = Box(true)
        let provider = TailProvider(head: [call("w1", "files.write"), call("w2", "files.move"), .done(.toolUse)], journal: journal) { _ in
            _ = await eventually { journal.all.contains("end:w1") }
            try? await Task.sleep(nanoseconds: 100_000_000)
            secondRanWhilePaused.value = second.callCount > 0
            await ref.loop?.resume()
            _ = await eventually { journal.all.contains("end:w2") }
        }
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: [first, second]))
        ref.loop = loop
        let events = await run(loop)
        XCTAssertFalse(secondRanWhilePaused.value, "pause must hold a call that was committed while the tail was still open")
        XCTAssertEqual(finish(events), .completed)
        XCTAssertEqual(journal.all, ["turn:1", "start:w1", "end:w1", "start:w2", "end:w2", "tail-end", "turn:2"])
    }

    func testEarlyReadsSettleBeforeACommittedWriteAndResultsKeepCallOrder() async {
        let journal = Journal()
        let read = reader("files.read", journal: journal)
        let write = writer("files.write", journal: journal)
        let provider = TailProvider(head: [call("r", "files.read"), call("w", "files.write"), .done(.toolUse)], journal: journal) { _ in
            _ = await eventually { journal.all.contains("end:w") }
        }
        let events = await run(AgentLoop(provider: provider, host: PerryToolHost(executors: [read, write])))
        XCTAssertEqual(finish(events), .completed)
        let log = journal.all
        XCTAssertLessThan(log.firstIndex(of: "end:r") ?? .max, log.firstIndex(of: "start:w") ?? -1)
        XCTAssertEqual(toolResultIDs(provider.requests[1]), ["r", "w"])
        let finished = events.compactMap { event -> String? in
            if case .toolCallFinished(let result) = event { return result.callID }
            return nil
        }
        XCTAssertEqual(finished, ["r", "w"])
    }
}
