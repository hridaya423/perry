import Foundation
import PerryBrain
import os

/// The main brain's first move, asked for while the user was still talking. It stands in for the first request of the run that follows.
final class EarlyTurn: Sendable {
    struct Question: Equatable, Sendable {
        let goal: String
        let threadID: UUID
        let processID: pid_t
        let windowID: Int64
    }

    /// What the window held when the brain was asked.
    let view: NamedStepsTool.View?
    private let events: OSAllocatedUnfairLock<AsyncThrowingStream<ModelEvent, Error>?>

    init(view: NamedStepsTool.View?, events: AsyncThrowingStream<ModelEvent, Error>) {
        self.view = view
        self.events = .init(uncheckedState: events)
    }

    fileprivate func take() -> AsyncThrowingStream<ModelEvent, Error>? {
        events.withLockUnchecked { events in
            defer { events = nil }
            return events
        }
    }
}

struct EarlyTurnProvider: ModelProvider {
    let base: any ModelProvider
    let turn: EarlyTurn

    var id: ProviderID { base.id }
    var displayName: String { base.displayName }
    var capabilities: ModelCapabilities { base.capabilities }
    var executesTools: Bool { base.executesTools }
    func warm() async { await base.warm() }
    func prepare(for request: ModelRequest) async { await base.prepare(for: request) }
    func contextWindow(for tier: ModelTier) async throws -> Int? { try await base.contextWindow(for: tier) }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        // Once something was done, the brain has to hear about it.
        let isFirst = !request.messages.contains { if case .toolResult = $0 { true } else { false } }
        guard let early = turn.take(), isFirst else { return base.stream(request) }
        PerfMark.mark("turn.early")
        return AsyncThrowingStream { continuation in
            let task = Task {
                var hasBegun = false
                do {
                    for try await event in early {
                        hasBegun = true
                        continuation.yield(event)
                    }
                    continuation.finish()
                } catch where !hasBegun && !Task.isCancelled {
                    do {
                        for try await event in base.stream(request) { continuation.yield(event) }
                        continuation.finish()
                    } catch { continuation.finish(throwing: error) }
                } catch { continuation.finish(throwing: error) }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}
