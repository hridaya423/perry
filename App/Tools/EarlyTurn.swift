import Foundation
import PerryBrain
import PerryGuide
import os

/// The main brain's first move, asked for while the user was still talking. It stands in for the first request of the run that follows.
final class EarlyTurn: Sendable {
    struct Question: Equatable, Sendable {
        let goal: String
        let done: [EarlySteps.Done]
        let provider: ProviderID
        let chatGPTModel: String?
        let threadID: UUID
        private let observation: GuideObservation

        init(goal: String, done: [EarlySteps.Done], provider: ProviderID, threadID: UUID, observation: GuideObservation) {
            self.goal = goal
            self.done = done
            self.provider = provider
            chatGPTModel = provider == .codex ? PerryPreferences.chatGPTModel : nil
            self.threadID = threadID
            self.observation = observation
        }

        static func == (lhs: Self, rhs: Self) -> Bool {
            let a = lhs.observation, b = rhs.observation
            return lhs.threadID == rhs.threadID && lhs.provider == rhs.provider && lhs.chatGPTModel == rhs.chatGPTModel
                && lhs.goal == rhs.goal && lhs.done == rhs.done
                && a.processID == b.processID && a.windowID == b.windowID
                && (a.observationID == b.observationID || (a.processID != nil && a.windowID != nil))
                && a.windowBounds == b.windowBounds && a.snapshot == b.snapshot
                && a.screenshotMIMEType == b.screenshotMIMEType && a.screenshotData == b.screenshotData
        }
    }

    /// What the brain was told besides the conversation. The rest of the run tells it the same, so a provider can reuse what it has read.
    struct Opening: Sendable {
        let system: String
        let context: [String]
        let images: [AgentCoordinator.FittedImage]
        let now: String
    }

    let opening: Opening
    let request: ModelRequest
    let chatGPT: CodexAppServerProvider?
    private let events: OSAllocatedUnfairLock<AsyncThrowingStream<ModelEvent, Error>?>

    /// Set when the brain runs its tools itself.
    fileprivate let tools: HeldTools?

    init(opening: Opening, request: ModelRequest, events: AsyncThrowingStream<ModelEvent, Error>, tools: HeldTools? = nil, chatGPT: CodexAppServerProvider? = nil) {
        self.opening = opening
        self.request = request
        self.chatGPT = chatGPT
        self.tools = tools
        self.events = .init(uncheckedState: events)
    }

    fileprivate func take() -> AsyncThrowingStream<ModelEvent, Error>? {
        events.withLockUnchecked { events in
            defer { events = nil }
            return events
        }
    }

    deinit { tools?.drop() }
}

/// Keeps every tool call waiting until the user has let go and the run it belongs to has begun.
final class HeldTools: Sendable {
    private let release: AsyncStream<ToolExecutionHandler>.Continuation, handler: Task<ToolExecutionHandler?, Never>
    private let ran = OSAllocatedUnfairLock(initialState: false)
    var haveRun: Bool { ran.withLock { $0 } }

    init() {
        let (handlers, release) = AsyncStream<ToolExecutionHandler>.makeStream()
        self.release = release
        handler = Task { await handlers.first { _ in true } }
    }

    func run(_ call: ToolCall) async throws -> ToolResult {
        guard let handler = await handler.value else { throw CancellationError() }
        try Task.checkCancellation()
        ran.withLock { $0 = true }
        return try await handler(call)
    }

    func run(with handler: @escaping ToolExecutionHandler) { release.yield(handler) }

    /// Calls still waiting fail. Nothing changes once the run has begun.
    func drop() { release.finish() }
}

struct EarlyTurnProvider: ModelProvider {
    let base: any ModelProvider
    let turn: EarlyTurn

    var id: ProviderID { base.id }
    var displayName: String { base.displayName }
    var capabilities: ModelCapabilities { base.capabilities }
    var executesTools: Bool { base.executesTools }
    var streamsToolCalls: Bool { base.streamsToolCalls }
    func warm() async { await base.warm() }
    func prepare(for request: ModelRequest) async { await base.prepare(for: request) }
    func contextWindow(for tier: ModelTier) async throws -> Int? { try await base.contextWindow(for: tier) }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> { replay(request) { base.stream(request) } }

    func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
        replay(request, executeTool) { base.stream(request, executeTool: executeTool) }
    }

    func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler, overlaps: @escaping ToolOverlapPredicate) -> AsyncThrowingStream<ModelEvent, Error> {
        replay(request, executeTool) { base.stream(request, executeTool: executeTool, overlaps: overlaps) }
    }

    private func replay(_ request: ModelRequest, _ executeTool: ToolExecutionHandler? = nil, orAsk ask: @escaping @Sendable () -> AsyncThrowingStream<ModelEvent, Error>) -> AsyncThrowingStream<ModelEvent, Error> {
        // Once something was done, the brain has to hear about it.
        let isFirst = !request.messages.contains { if case .toolResult = $0 { true } else { false } }
        guard !Task.isCancelled else {
            turn.tools?.drop()
            return AsyncThrowingStream { $0.finish(throwing: CancellationError()) }
        }
        guard let early = turn.take(), isFirst, request == turn.request else {
            turn.tools?.drop()
            return ask()
        }
        PerfMark.mark("turn.early")
        if let executeTool { turn.tools?.run(with: executeTool) }
        return AsyncThrowingStream { continuation in
            let task = Task {
                var hasBegun = false
                do {
                    for try await event in early {
                        hasBegun = true
                        continuation.yield(event)
                    }
                    continuation.finish()
                } catch where !hasBegun && !Task.isCancelled && turn.tools?.haveRun != true {
                    do {
                        for try await event in ask() { continuation.yield(event) }
                        continuation.finish()
                    } catch { continuation.finish(throwing: error) }
                } catch { continuation.finish(throwing: error) }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}
