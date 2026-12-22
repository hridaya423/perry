import Foundation
import PerryBrain

/// Carries out spoken steps through the ordinary agent loop, so Pause, Stop and corrections apply between them.
/// The first step it can't place goes to the real model, which sees everything already done.
final class SpokenStepsProvider: ModelProvider, @unchecked Sendable {
    enum Next: Sendable {
        case press(QuickPick.Choice)
        case finished
        case stuck
    }

    private struct Unverified: LocalizedError {
        var errorDescription: String? { "I couldn’t verify the action. Check the window before trying again." }
    }

    private let base: any ModelProvider
    private let next: @Sendable () async -> Next
    private let lock = NSLock()
    private var receipts: [String]
    private var pending: QuickPick.Choice?
    private var started = false
    private var handedOver = false

    init(base: any ModelProvider, receipts: [String], next: @escaping @Sendable () async -> Next) {
        self.base = base
        self.receipts = receipts
        self.next = next
    }

    var id: ProviderID { base.id }
    var displayName: String { base.displayName }
    var capabilities: ModelCapabilities { base.capabilities }
    var executesTools: Bool { base.executesTools }
    func warm() async { await base.warm() }
    func contextWindow(for tier: ModelTier) async throws -> Int? { try await base.contextWindow(for: tier) }
    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> { base.stream(request) }

    func stream(
        _ request: ModelRequest, executeTool: @escaping ToolExecutionHandler, overlaps: @escaping ToolOverlapPredicate
    ) -> AsyncThrowingStream<ModelEvent, Error> {
        guard !lock.withLock({ handedOver }) else { return base.stream(request, executeTool: executeTool, overlaps: overlaps) }
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    try await self.run(request, executeTool: executeTool, overlaps: overlaps, to: continuation)
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    private func run(
        _ request: ModelRequest, executeTool: @escaping ToolExecutionHandler, overlaps: @escaping ToolOverlapPredicate,
        to events: AsyncThrowingStream<ModelEvent, Error>.Continuation
    ) async throws {
        var exchanges: [(call: ToolCall, result: ToolResult)] = []
        let (isFirstCall, pending) = lock.withLock {
            defer { started = true }
            return (!started, self.pending)
        }
        if !isFirstCall {
            // Anything but the result of the last press means the user cut in, so the steps no longer hold.
            guard let pending, case .toolResult(pending.call.id, _, let isError)? = request.messages.last else {
                return try await handOver(request, exchanges, executeTool: executeTool, overlaps: overlaps, to: events)
            }
            guard !isError else { throw Unverified() }
            advance(past: pending)
        }
        while true {
            let next = await next()
            try Task.checkCancellation()
            let choice: QuickPick.Choice
            switch next {
            case .press(let found): choice = found
            case .stuck: return try await handOver(request, exchanges, executeTool: executeTool, overlaps: overlaps, to: events)
            case .finished:
                events.yield(.textDelta(lock.withLock { receipts }.joined(separator: " ")))
                events.yield(.done(.endTurn))
                return
            }
            guard executesTools else {
                lock.withLock { self.pending = choice }
                events.yield(.toolCall(choice.call))
                events.yield(.done(.toolUse))
                return
            }
            let result = try await executeTool(choice.call)
            try Task.checkCancellation()
            guard !result.isError else { throw Unverified() }
            exchanges.append((choice.call, result))
            advance(past: choice)
        }
    }

    private func advance(past choice: QuickPick.Choice) {
        lock.withLock {
            receipts.append(choice.receipt)
            pending = nil
        }
    }

    private func handOver(
        _ request: ModelRequest, _ exchanges: [(call: ToolCall, result: ToolResult)],
        executeTool: @escaping ToolExecutionHandler, overlaps: @escaping ToolOverlapPredicate,
        to events: AsyncThrowingStream<ModelEvent, Error>.Continuation
    ) async throws {
        PerfMark.mark("steps.handed_over")
        lock.withLock { handedOver = true }
        var request = request
        request.messages = FirstEvidence.appending(exchanges, to: request.messages, executesTools: executesTools)
        for try await event in base.stream(request, executeTool: executeTool, overlaps: overlaps) { events.yield(event) }
    }
}
