import Foundation
import os

public enum AgentFinish: Sendable, Equatable {
    case completed, interrupted, paused, providerError(String), failed(String)
}

public enum AgentLoopEvent: Sendable, Equatable {
    case textDelta(String)
    case draw(DrawCommand)
    case toolCallStarted(ToolCall)
    case toolCallFinished(ToolResult)
    case note(String)
    case finished(AgentFinish)
}

public actor AgentLoop {
    public typealias Fallback = @Sendable () async throws -> (provider: any ModelProvider, system: String, messages: [ModelMessage])
    private var provider: (any ModelProvider)?
    private var fallback: Fallback?
    private let host: PerryToolHost
    private var initialToolNames: Set<String>?
    private static let maxConcurrentReads = 6

    private var steerQueue: [String] = []
    private var permits: [ObjectIdentifier: DispatchPermit] = [:]
    private func revokeDispatches() {
        for permit in permits.values { permit.revoke() }
        permits.removeAll()
    }

    private var steerCount = 0
    private var dispatching = 0
    private var cutModelCall: (@Sendable () -> Void)?
    private var hasCutDraft = false
    private var drafted: Drafted?
    /// Calls that a provider running its own tools has asked to run, so what is read of them later starts nothing.
    private var claimedCalls: Set<String> = []
    private var nativeExchanges: [(call: ToolCall, result: ToolResult)] = []
    private var pauseRequested = false
    private var interrupted = false
    private var pauseWaiters: [CheckedContinuation<Void, Never>] = []
    private var loopTask: Task<Void, Never>?
    private var runningEarly: [Task<ToolResult, Error>] = []
    private var toolCallCount = 0
    private var sameAnswers: (call: String, content: [ModelContentPart], times: Int)?
    /// Nothing else ends a task that the model never ends. Waiting for something can take many looks, so this is far more than any task needs.
    private static let mostSameAnswers = 200
    /// What was looked at since the last thing done, and how often a look showed the same again.
    private var looks: Set<String> = [], looksAgain = 0
    private var answerTail: Character?
    private var toolCallsAtLastText = 0
    private var menuCache = ToolMenu.Cache()
    private var menu: ToolMenu?
    private var ahead: Reply?
    private var previewed: ToolResult?
    /// Another brain for when this one gets nowhere. Used at most once in a run.
    public typealias Helper = @Sendable () async -> (provider: any ModelProvider, tier: ModelTier)?
    private var helper: Helper?
    /// How often a result said that the model is getting nowhere, and how often that was before the helper came in.
    private var timesStuck = 0, timesHeeded = 0
    /// Set once no more tools run, and the model only has to say how far it got.
    private var isLastWord = false, timesRefused = 0
    private static let mostTimesStuck = 5
    /// What is still wrong with a sentence that would end the task, in words for the model.
    public typealias Doubt = @Sendable (_ answer: String) async -> String?

    /// A model call that has been sent. What it answers waits in here until somebody reads it.
    private struct Reply {
        let request: ModelRequest
        let events: AsyncThrowingStream<ModelEvent, Error>
        let cancel: @Sendable () -> Void
        private let begun = OSAllocatedUnfairLock(initialState: false)

        var hasBegun: Bool { begun.withLock { $0 } }

        init(to request: ModelRequest, from stream: AsyncThrowingStream<ModelEvent, Error>) {
            let (events, relay) = AsyncThrowingStream<ModelEvent, Error>.makeStream()
            let pump = Task { [begun] in
                defer { begun.withLock { $0 = true } }
                do {
                    for try await event in stream {
                        relay.yield(event)
                        begun.withLock { $0 = true }
                    }
                    relay.finish()
                } catch {
                    relay.finish(throwing: error)
                }
            }
            relay.onTermination = { _ in pump.cancel() }
            (self.request, self.events) = (request, events)
            cancel = {
                relay.finish()
                pump.cancel()
            }
        }
    }

    /// A call started from what the model has written of it so far.
    private struct Drafted {
        let id: String, draft: ToolDraft, name: String
        var run: Task<ToolResult, Error>?
        /// The provider has sent the whole call, and waits for this run's result.
        var isClaimed = false
        var isReported = false
    }

    public init(provider: any ModelProvider, host: PerryToolHost, paused: Bool = false,
                initialToolNames: Set<String>? = nil, steers: [String] = [], helper: Helper? = nil) {
        self.initialToolNames = steers.isEmpty ? initialToolNames : nil
        steerQueue = steers
        self.provider = CachedContextWindowProvider(provider)
        self.host = host
        self.helper = helper
        pauseRequested = paused
    }

    /// Runs one foreground tool with the usual dispatch permit. Only a turn that still needs help opens a model.
    public init(host: PerryToolHost, fallback: @escaping Fallback) {
        self.host = host
        self.fallback = fallback
    }

    /// Cancels the model call in flight and drops its unstarted tool calls. A tool already being dispatched finishes first.
    public func steer(_ text: String) {
        initialToolNames = nil
        steerQueue.append(text)
        revokeDispatches()
        steerCount += 1
        dropAhead()
        cutSupersededModelCall()
    }
    public func pause() {
        revokeDispatches()
        pauseRequested = true
        dropAhead()
    }
    public func resume() {
        pauseRequested = false
        wakePauseWaiters()
    }
    /// Terminal: an interrupted loop never runs another tool or model turn, even if the stop arrives before `run` has attached its task.
    public func interrupt() {
        revokeDispatches()
        interrupted = true
        pauseRequested = false
        steerQueue.removeAll()
        dropAhead()
        loopTask?.cancel()
        cancelRunningEarly()
        wakePauseWaiters()
    }

    /// A provider that runs tools itself does so inside its model call, so that call stays open until no tool is dispatching.
    private func cutSupersededModelCall() {
        // A call that is only being written has not been asked for yet, so cutting it off loses nothing the provider waits for.
        let isOnlyDrafting = drafted?.run != nil && drafted?.isClaimed == false && dispatching == 1
        guard let provider, !steerQueue.isEmpty || provider.executesTools && isHandingOver, !provider.executesTools || dispatching == 0 || isOnlyDrafting else { return }
        cutModelCall?()
        cutModelCall = nil
    }

    /// The steps have ended before the model finished writing them, so what it is still writing would come to nothing.
    private func cutDraft(_ draft: ToolDraft) {
        guard draft.state.isOpen, let cut = cutModelCall else { return }
        (cutModelCall, hasCutDraft) = (nil, true)
        cut()
    }

    private func dropAhead() {
        ahead?.cancel()
        ahead = nil
        previewed = nil
    }

    /// The last tool is still making sure of its result, and this is what comes next if nothing changes.
    private func askAhead(_ request: ModelRequest) {
        guard let provider, !Task.isCancelled, !interrupted, !pauseRequested, steerQueue.isEmpty, ahead?.request != request else { return }
        ahead?.cancel()
        ahead = Reply(to: request, from: provider.stream(request, executeTool: { call in .text(call.id, Self.supersededResult, isError: true) }, overlaps: { _ in false }))
    }

    private func takeAhead(for request: ModelRequest) -> Reply? {
        guard let reply = ahead, reply.request == request else { dropAhead(); return nil }
        (ahead, previewed) = (nil, nil)
        return reply
    }

    /// Whether the model has been told this already and hasn't begun to answer.
    private func isPondering(_ result: ToolResult) -> Bool {
        previewed == result && !interrupted && !pauseRequested && ahead?.hasBegun != true
    }

    private func takeHelper() async -> (provider: any ModelProvider, tier: ModelTier)? {
        guard let found = helper else { return nil }
        helper = nil
        return await found()
    }

    private var isHandingOver: Bool { helper != nil && timesStuck > timesHeeded }

    private func cancelRunningEarly() {
        let reads = runningEarly
        runningEarly.removeAll()
        for read in reads { read.cancel() }
    }

    public private(set) var verifiedReceipt: String?
    public typealias PreparedCall = (call: ToolCall, receipt: String)
    /// Returns what to tell the user when a call has finished their whole request. `isFirst` is true for the run's first call.
    public typealias CompletionReceipt = @Sendable (_ call: ToolCall, _ result: ToolResult, _ isFirst: Bool) async -> String?

    public nonisolated func run(
        system: String,
        messages: [ModelMessage],
        context: ToolContext,
        tier: ModelTier = .deep,
        prepared: PreparedCall? = nil,
        receipt: CompletionReceipt? = nil,
        doubt: Doubt? = nil
    ) -> AsyncStream<AgentLoopEvent> {
        AsyncStream { continuation in
            let task = Task { await self.loop(system: system, messages: messages, context: context, tier: tier, prepared: prepared, receipt: receipt, doubt: doubt, sink: continuation) }
            Task { await self.attach(task) }
            // The steps under way are tasks of their own, so cancelling this one alone would let them go on.
            continuation.onTermination = { end in
                task.cancel()
                if case .cancelled = end { Task { await self.interrupt() } }
            }
        }
    }

    private func attach(_ task: Task<Void, Never>) {
        loopTask = task
        if interrupted { task.cancel() }
    }

    private static func usable(_ offered: [ToolSpec], by provider: any ModelProvider) -> [ToolSpec] {
        offered.filter { provider.capabilities.isSuperset(of: $0.requiredCapabilities) }.map { $0.told(to: provider.capabilities) }
    }

    /// How a task's first request will open, for `ModelProvider.prepare(for:)` to get ready before the task is known.
    public static func opening(system: String, host: PerryToolHost, surface: ToolSurface, provider: any ModelProvider, tier: ModelTier) -> ModelRequest {
        let tools = usable(host.specs(for: surface), by: provider)
        return ModelRequest(system: system, messages: [.user([.text("")])], tools: ToolMenu(tools)?.offered ?? tools, tier: tier)
    }

    /// The request a run with these messages opens with, for asking it before the run begins.
    public static func firstRequest(
        system: String, messages: [ModelMessage], host: PerryToolHost, surface: ToolSurface, provider: any ModelProvider, tier: ModelTier, conversationKey: String
    ) async throws -> ModelRequest {
        let available = usable(host.specs(for: surface), by: provider), tools = ToolMenu(available)?.offered ?? available
        var request = try await ModelRequest(
            system: system, messages: messages, tools: tools, tier: tier, maxOutputTokens: maxOutputTokens, conversationKey: conversationKey,
            minimalReasoning: !tools.isEmpty && !provider.executesTools
        ).reservingOutput(in: provider.contextWindow(for: tier))
        request.needsAuthErrorBody = false
        return request
    }

    /// Most steps are plain to see, and thinking about them first only keeps the user waiting. Once something went wrong it is worth it.
    static func hasTrouble(_ messages: [ModelMessage]) -> Bool {
        if case .user([.text(takeOver)])? = messages.last { return true }
        for message in messages.reversed() {
            guard case .toolResult(_, _, let isError) = message else { break }
            if isError { return true }
        }
        return isRepeating(messages)
    }

    /// Whether the latest calls are ones that were made a moment ago, for the same request.
    static func isRepeating(_ messages: [ModelMessage]) -> Bool {
        var made = [[ToolCall]]()
        for message in messages.reversed() {
            if case .user = message { break }
            if case .assistant(_, let calls) = message { made.append(calls) }
            if made.count > 3 { break }
        }
        func steps(_ calls: [ToolCall]) -> [String] { calls.map { "\($0.name) \($0.arguments)" } }
        return made.first.map { last in made.dropFirst().contains { steps($0) == steps(last) } } == true
    }

    private static func noteRepeats(_ messages: inout [ModelMessage]) {
        guard isRepeating(messages), case .toolResult(let id, let content, let isError)? = messages.last else { return }
        messages[messages.count - 1] = .toolResult(callID: id, content: content + [.text(repeatedResult)], isError: isError)
    }

    private static let repeatedResult = "You already ran exactly these steps. If they changed nothing this time either, don't run them again: do it another way, go on without it, or tell the user how far it got."

    /// Room for about 2,000 words in one step, and some thinking before it.
    private static let maxOutputTokens = 8192

    private func request(system: String, messages: [ModelMessage], context: ToolContext, tier: ModelTier, provider: any ModelProvider) -> ModelRequest {
        let tools = Self.usable(host.specs(for: context.surface), by: provider)
        return ModelRequest(system: system, messages: messages, tools: menuCache.menu(for: tools)?.offered ?? tools, tier: tier, maxOutputTokens: Self.maxOutputTokens, conversationKey: context.threadID)
    }

    public func prepareConversation(
        thread: PerryThread, question: String, runID: UUID, store: ThreadStore,
        system: String, context: ToolContext, tier: ModelTier, currentParts: [ModelContentPart]
    ) async throws -> PreparedConversation {
        guard let provider else { throw CancellationError() }
        let base = request(system: system, messages: [.user(currentParts)], context: context, tier: tier, provider: provider)
        return try await ConversationContext.prepareDeferringSummary(
            thread: thread, question: question, runID: runID, store: store, provider: provider, baseRequest: base
        )
    }

    private func loop(
        system: String,
        messages: [ModelMessage],
        context: ToolContext,
        tier: ModelTier,
        prepared: PreparedCall?,
        receipt: CompletionReceipt?,
        doubt: Doubt?,
        sink: AsyncStream<AgentLoopEvent>.Continuation
    ) async {
        var system = system, messages = messages, tier = tier
        toolCallCount = 0
        claimedCalls = []
        (timesStuck, timesHeeded, isLastWord, timesRefused) = (0, 0, false, 0)
        sameAnswers = nil
        (looks, looksAgain) = ([], 0)
        verifiedReceipt = nil
        answerTail = nil
        toolCallsAtLastText = 0
        let offered = host.specs(for: context.surface)
        var available = provider.map { Self.usable(offered, by: $0) } ?? []
        var availableNames = Set(available.map(\.name))
        if fallback != nil, let prepared, offered.contains(where: { $0.name == prepared.call.name && $0.tier == .yellow }) {
            availableNames = [prepared.call.name]
        }
        let surfaceToolNames = Set(offered.map(\.name))

        func finish(_ reason: AgentFinish) {
            dropAhead()
            cancelRunningEarly()
            sink.yield(.finished(reason))
            sink.finish()
        }

        if let prepared, !context.unattended, !pauseRequested, steerQueue.isEmpty,
           availableNames.contains(prepared.call.name) {
            do {
                let result = try await executeTool(prepared.call, context: context, allowedTools: availableNames, epoch: steerCount, sink: sink)
                guard !interrupted, !Task.isCancelled else { finish(.interrupted); return }
                if !result.isError && steerQueue.isEmpty && !pauseRequested {
                    verifiedReceipt = prepared.receipt
                    sink.yield(.textDelta(prepared.receipt))
                    finish(.completed)
                    return
                }
                messages.append(.assistant(text: "", toolCalls: [prepared.call]))
                messages.append(.toolResult(callID: result.callID, content: result.content + (result.isError ? [.text(Self.unproven)] : []), isError: result.isError))
            } catch let stopped as ToolExecutionStopped {
                finish(stopped.reason)
                return
            } catch {
                finish(.interrupted)
                return
            }
        }

        var timesRanOut = 0
        var timesDropped = 0, cutText = ""
        var mayDoubt = true, timesDoubted = 0
        var hasPushed = false
        var mayPush = !context.unattended && initialToolNames == nil && surfaceToolNames.contains("ui.do")
        while true {
            if Task.isCancelled || interrupted { finish(.interrupted); return }
            if pauseRequested {
                sink.yield(.note("paused after \(toolCallCount) tool calls"))
                await suspendUntilResumed()
                if Task.isCancelled || interrupted { finish(.interrupted); return }
                sink.yield(.note("resumed"))
            }
            if let fallback {
                self.fallback = nil
                do {
                    let opening = try await fallback()
                    try Task.checkCancellation()
                    let selected = CachedContextWindowProvider(opening.provider)
                    provider = selected
                    available = Self.usable(offered, by: selected)
                    availableNames = Set(available.map(\.name))
                    system = opening.system
                    messages.insert(contentsOf: opening.messages, at: 0)
                    continue
                } catch {
                    finish(interrupted || Task.isCancelled || error is CancellationError ? .interrupted : .providerError(error.localizedDescription))
                    return
                }
            }
            for steer in drainSteers() {
                messages.append(.user([.text(steer)]))
                sink.yield(.note("steer: \(steer)"))
            }
            if timesStuck > timesHeeded {
                if let helper = await takeHelper() {
                    (provider, tier) = (CachedContextWindowProvider(helper.provider), helper.tier)
                    available = Self.usable(offered, by: helper.provider)
                    availableNames = Set(available.map(\.name))
                    sink.yield(.note("handed over to \(helper.provider.displayName)"))
                    messages.append(.user([.text(Self.takeOver)]))
                    timesStuck = 0
                } else if timesStuck >= Self.mostTimesStuck, !isLastWord {
                    isLastWord = true
                    messages.append(.user([.text(Self.lastWord)]))
                }
                timesHeeded = timesStuck
            }
            if timesRefused > 2 { finish(.failed("I kept getting the same result, so I stopped. Check what is done already before you ask again.")); return }
            if Task.isCancelled || interrupted { finish(.interrupted); return }
            guard let provider else { finish(.failed("No model is available to continue.")); return }
            let epoch = steerCount
            nativeExchanges.removeAll()

            menu = initialToolNames == nil ? menuCache.menu(for: available) : nil
            let tools = initialToolNames.map { names in available.filter { names.contains($0.name) } } ?? menu?.offered ?? available
            let allowedTools = initialToolNames == nil ? availableNames.union(menu == nil ? [] : [ToolMenu.name]) : Set(tools.map(\.name))
            var text = ""
            var calls: [ToolCall] = []
            var early: [Task<ToolResult, Error>] = []
            var earlyOpen = true
            drafted = nil
            var stopReason: ModelStopReason?
            var executed = false
            // The start of an answer waits until it is clear that Perry isn't giving up, and all of it while part of the task may be left.
            func isUnsure() async -> Bool { !isLastWord && timesDoubted < Self.mostDoubts && toolCallCount > 0 ? await doubt?("") != nil : false }
            var mayAnswerEarly = await isUnsure()
            var waits: Bool { mayPush || mayAnswerEarly || hasPushed && helper != nil }
            var held: String? = waits ? "" : nil
            var refusalConfirmed = false
            var isHeldAsCall = false
            var callsBeforeHeld = toolCallCount
            let (previews, preview) = AsyncStream<ToolResult>.makeStream(bufferingPolicy: .bufferingNewest(1))
            defer { preview.finish() }

            let request = { [timesRanOut, tier, system] (messages: [ModelMessage]) async throws -> ModelRequest in
                var request = try ModelRequest(
                    system: system, messages: messages, tools: tools, tier: tier, maxOutputTokens: Self.maxOutputTokens, conversationKey: context.threadID,
                    minimalReasoning: !tools.isEmpty && !context.unattended && !provider.executesTools && (timesRanOut > 0 || !Self.hasTrouble(messages))
                ).reservingOutput(in: await provider.contextWindow(for: tier))
                request.needsAuthErrorBody = false
                return request
            }

            func release() {
                if let text = held, !text.isEmpty { sink.yield(.textDelta(separated(text))) }
                held = nil
                refusalConfirmed = false
            }

            func keepTurn() {
                if !nativeExchanges.isEmpty {
                    messages.append(.assistant(text: text, toolCalls: nativeExchanges.map(\.call)))
                    for exchange in nativeExchanges {
                        messages.append(.toolResult(callID: exchange.result.callID, content: exchange.result.content, isError: exchange.result.isError))
                    }
                } else if !text.isEmpty {
                    messages.append(.assistant(text: text, toolCalls: []))
                }
            }

            /// The model was cut off in the middle of a call that had already started. What it did stays on record.
            func endDraft() async -> Bool {
                guard let current = drafted, let run = current.run else {
                    drafted = nil
                    return false
                }
                current.draft.close(nil)
                if Task.isCancelled || interrupted { run.cancel() }
                let result = try? await run.value
                let isClaimed = drafted?.id != current.id || drafted?.isClaimed == true
                if let result { report(result, sink: sink) }
                if drafted?.id == current.id { drafted = nil }
                // A claimed call is on record with the other calls the provider made.
                guard let result, !isClaimed else { return false }
                // A provider that runs tools itself is told nothing but words about what came before.
                let said = provider.executesTools ? [text, "Already done: " + Self.words(of: result)].filter { !$0.isEmpty }.joined(separator: "\n") : text
                messages.append(.assistant(text: said, toolCalls: [current.draft.call(id: current.id, name: current.name)]))
                messages.append(.toolResult(callID: current.id, content: result.content, isError: result.isError))
                return true
            }

            func quit(_ reason: AgentFinish) async {
                _ = await endDraft()
                finish(reason)
            }

            func runCalls() async -> AgentFinish? {
                messages.append(.assistant(text: text, toolCalls: calls))
                let asking = calls.count == 1 && !context.unattended && !provider.executesTools ? Task { [messages] in
                    for await result in previews {
                        self.previewed = result
                        var messages = messages
                        messages.append(.toolResult(callID: result.callID, content: result.content, isError: result.isError))
                        Self.noteRepeats(&messages)
                        Self.trimStaleObservations(&messages)
                        guard let next = try? await request(messages) else { return }
                        self.askAhead(next)
                    }
                } : nil
                defer { asking?.cancel() }
                var reads = early
                var answered = 0
                func settle(_ count: Int) async throws {
                    for read in reads.prefix(count) {
                        let result = try await read.value
                        sink.yield(.toolCallFinished(result))
                        try Task.checkCancellation()
                        if interrupted { throw CancellationError() }
                        messages.append(.toolResult(callID: result.callID, content: result.content, isError: result.isError))
                        answered += 1
                    }
                    reads.removeFirst(min(count, reads.count))
                }
                do {
                    for call in calls.dropFirst(early.count).map(unwrapped) {
                        let begun = drafted?.id == call.id ? drafted?.run : nil
                        if steerCount != epoch, begun == nil { break }
                        if allowedTools.contains(call.name), host.canRunWithoutConsentOrSideEffects(call, context: context) {
                            if reads.count >= Self.maxConcurrentReads { try await settle(1) }
                            reads.append(startEarly(call, context: context, allowedTools: allowedTools, epoch: epoch, sink: sink))
                        } else {
                            try await settle(reads.count)
                            var context = context
                            context.sawLatestResult = call.id == calls.first?.id
                            context.preview = { preview.yield($0) }
                            context.isPondering = { [weak self] in await self?.isPondering($0) == true }
                            let result: ToolResult
                            if let begun {
                                drafted = nil
                                result = try await withTaskCancellationHandler { try await begun.value } onCancel: { begun.cancel() }
                                sink.yield(.toolCallFinished(result))
                                try Task.checkCancellation()
                                if interrupted { throw CancellationError() }
                            } else {
                                result = try await executeTool(call, context: context, allowedTools: allowedTools, epoch: epoch, sink: sink)
                            }
                            if let receipt, calls.count == 1, !result.isError,
                               !pauseRequested, steerQueue.isEmpty,
                               let text = await receipt(call, result, toolCallCount == 1) {
                                try Task.checkCancellation()
                                if interrupted { throw CancellationError() }
                                if !pauseRequested, steerQueue.isEmpty {
                                    verifiedReceipt = text
                                    sink.yield(.textDelta(separated(text)))
                                    return .completed
                                }
                            }
                            messages.append(.toolResult(callID: result.callID, content: result.content, isError: result.isError))
                            answered += 1
                        }
                    }
                    try await settle(reads.count)
                } catch is Superseded {
                    cancelRunningEarly()
                } catch let stopped as ToolExecutionStopped {
                    return stopped.reason
                } catch {
                    return .interrupted
                }
                for call in calls.dropFirst(answered) {
                    messages.append(.toolResult(callID: call.id, content: [.text(Self.supersededResult)], isError: true))
                }
                runningEarly.removeAll()
                Self.noteRepeats(&messages)
                return nil
            }

            if !provider.capabilities.contains(.vision) { Self.describePictures(in: &messages) }
            do {
                Self.trimStaleObservations(&messages)
                let request = try await request(messages)
                try Task.checkCancellation()
                if steerCount != epoch { continue }
                let host = self.host
                let nativeReceipt = provider.id == .codex && provider.executesTools && !context.unattended ? receipt : nil
                let menu = menu
                let reply = takeAhead(for: request) ?? Reply(to: request, from: provider.stream(request, executeTool: { call in
                    var context = context
                    context.sawLatestResult = ToolContext.arrivedAfterLatestResult
                    do {
                        return try await self.nativeCall(menu?.unwrap(call) ?? call, context: context, allowedTools: allowedTools, epoch: epoch, sink: sink, nativeReceipt: nativeReceipt)
                    } catch is Superseded {
                        // A thrown error would end the provider's turn and cancel any action it is still dispatching.
                        return .text(call.id, Self.supersededResult, isError: true)
                    }
                }, overlaps: { call in
                    let call = menu?.unwrap(call) ?? call
                    return allowedTools.contains(call.name) && host.canRunWithoutConsentOrSideEffects(call, context: context)
                }))
                (cutModelCall, hasCutDraft) = (reply.cancel, false)
                defer {
                    cutModelCall = nil
                    reply.cancel()
                }
                events: for try await event in reply.events {
                    if Task.isCancelled { await quit(.interrupted); return }
                    if steerCount != epoch, !provider.executesTools || dispatching == 0 { break }
                    if stopReason != nil { continue }
                    switch event {
                    case .textDelta(let delta):
                        text += delta
                        if toolCallCount != callsBeforeHeld {
                            release()
                            callsBeforeHeld = toolCallCount
                            mayAnswerEarly = await isUnsure()
                            held = waits ? "" : nil
                        }
                        let mayBeCall = !provider.executesTools && WrittenCall.isBegun(in: text)
                        if held == nil, mayBeCall, text == delta { (held, isHeldAsCall) = ("", true) }
                        if held != nil {
                            held?.append(delta)
                            if !mayBeCall, let held,
                               isHeldAsCall || !mayAnswerEarly && !refusalConfirmed && GivingUp.isRuledOut(held, confirmed: &refusalConfirmed) {
                                release()
                            }
                        } else {
                            sink.yield(.textDelta(separated(delta)))
                        }
                    case .toolCallPart(let id, let name, let json):
                        let mayStart = provider.executesTools ? provider.streamsToolCalls && !claimedCalls.contains(id) && dispatching == 0 : calls.isEmpty
                        if drafted == nil, mayStart, allowedTools.contains(name), let list = host.draftedList(of: name, context: context) {
                            drafted = Drafted(id: id, draft: ToolDraft(list: list), name: name)
                        }
                        guard calls.isEmpty, drafted?.id == id, drafted?.isClaimed == false, let draft = drafted?.draft else { break }
                        draft.append(json)
                        guard drafted?.run == nil, draft.hasWork else { break }
                        release()
                        var context = context
                        (context.sawLatestResult, context.draft) = (true, draft)
                        if !provider.executesTools {
                            context.preview = { preview.yield($0) }
                            context.isPondering = { [weak self] in await self?.isPondering($0) == true }
                        }
                        let run = startEarly(draft.call(id: id, name: name), context: context, allowedTools: allowedTools, epoch: epoch, sink: sink)
                        drafted?.run = run
                        // A provider that runs its own tools still needs its reply: the call comes back through it.
                        guard !provider.executesTools else { break }
                        Task { [weak self] in
                            _ = try? await run.value
                            // On a fast host the end is a moment away, and a connection that is cut has to be made again.
                            try? await Task.sleep(for: .milliseconds(150))
                            await self?.cutDraft(draft)
                        }
                    case .toolCall(let call):
                        guard !provider.executesTools else { break }
                        release()
                        calls.append(call)
                        if drafted?.id == call.id, drafted?.run != nil {
                            drafted?.draft.close(call)
                            earlyOpen = false
                        }
                        let call = unwrapped(call)
                        if earlyOpen {
                            if early.count < Self.maxConcurrentReads, allowedTools.contains(call.name),
                               host.canRunWithoutConsentOrSideEffects(call, context: context) {
                                early.append(startEarly(call, context: context, allowedTools: allowedTools, epoch: epoch, sink: sink))
                            } else {
                                earlyOpen = false
                            }
                        }
                    case .done(.cancelled): await quit(.interrupted); return
                    case .done(.maxTokens):
                        // All of it can go on thinking, or on a text longer than one reply holds. Either can go on in another reply.
                        timesRanOut = text.isEmpty && calls.isEmpty && nativeExchanges.isEmpty ? timesRanOut + 1 : 1
                        guard timesRanOut < 4 else {
                            await quit(.failed("The model used up its whole reply on thinking, four times in a row. Try again, or choose another model in Settings."))
                            return
                        }
                        guard text.isEmpty || !calls.isEmpty || text != cutText else {
                            await quit(.failed("The model’s answer was cut off, and it began the same one again. Try again, or choose another model in Settings."))
                            return
                        }
                        cutText = text
                        stopReason = .maxTokens
                        if !calls.isEmpty {
                            if let reason = await runCalls() { finish(reason); return }
                            executed = true
                        }
                    case .done(.toolUse) where !calls.isEmpty:
                        stopReason = .toolUse
                        if let reason = await runCalls() { finish(reason); return }
                        executed = true
                    case .done(let reason): stopReason = reason
                    case .toolCallDropped(let id):
                        guard drafted?.id == id, drafted?.isClaimed == false else { break }
                        if drafted?.run != nil { break events }
                        drafted = nil
                    case .usage: break
                    }
                }
            } catch let completion as VerifiedToolCompletion {
                if Task.isCancelled || interrupted { finish(.interrupted); return }
                if pauseRequested || !steerQueue.isEmpty {
                    messages.append(.assistant(text: text, toolCalls: [completion.call]))
                    let result = completion.result
                    messages.append(.toolResult(callID: result.callID, content: result.content, isError: false))
                    continue
                }
                verifiedReceipt = completion.text
                sink.yield(.textDelta(separated(completion.text)))
                finish(.completed)
                return
            } catch let stopped as ToolExecutionStopped {
                finish(stopped.reason)
                return
            } catch {
                if Task.isCancelled || interrupted { await quit(.interrupted); return }
                if steerCount == epoch {
                    let isDroppedMidCall = provider.executesTools && drafted?.run != nil && drafted?.isClaimed == false
                    let wasDrafted = await endDraft()
                    if wasDrafted { executed = true }
                    if error is CancellationError { finish(.interrupted); return }
                    // A lost connection is no exception: asking again would not tell the provider what that call had done.
                    if isDroppedMidCall { release(); finish(.providerError(Self.droppedCall)); return }
                    // A connection drops now and then, and nothing of this turn is lost by asking again.
                    if let error = error as? ModelProviderError, wasDrafted || !executed && nativeExchanges.isEmpty,
                       let wait = Self.pause(after: error, times: timesDropped, isUnderWay: toolCallCount > 0) {
                        timesDropped += 1
                        if !wasDrafted {
                            cancelRunningEarly()
                            release()
                            keepTurn()
                            if error.kind == .malformed || !text.isEmpty { messages.append(.user([.text(Self.brokenOff)])) }
                        }
                        try? await Task.sleep(for: wait)
                        if Task.isCancelled || interrupted { finish(.interrupted); return }
                        continue
                    }
                    let detail = (error as? ModelProviderError).map(Self.describe) ?? error.localizedDescription
                    finish(.providerError(executed ? "The model connection failed after tools ran. Check their results before retrying. " + detail : detail))
                    return
                }
            }

            if Task.isCancelled || interrupted { await quit(.interrupted); return }
            // Asking again would not tell a provider that runs its own tools what this call had done, so it could do it twice.
            if provider.executesTools, steerCount == epoch, !isHandingOver || stopReason != nil, drafted?.run != nil, drafted?.isClaimed == false {
                _ = await endDraft()
                release()
                finish(.providerError(Self.droppedCall))
                return
            }
            timesDropped = 0
            if executed {
                timesRanOut = min(timesRanOut, 1)
                continue
            }
            if steerCount != epoch || provider.executesTools && isHandingOver && stopReason == nil {
                let wasDrafted = await endDraft()
                cancelRunningEarly()
                if !wasDrafted { keepTurn() }
                continue
            }
            if stopReason == .maxTokens {
                let wasDrafted = await endDraft()
                release()
                if !wasDrafted, !text.isEmpty || !nativeExchanges.isEmpty {
                    keepTurn()
                    messages.append(.user([.text(Self.goOn)]))
                }
                continue
            }
            let wasCut = hasCutDraft
            if await endDraft() {
                stopReason = nil
                if wasCut { continue }
            }
            if calls.isEmpty, stopReason == .endTurn, !provider.executesTools, allowedTools.contains(WrittenCall.tool), let call = WrittenCall.read(text) {
                (calls, text, held) = ([call], "", nil)
                if let reason = await runCalls() { finish(reason); return }
                continue
            }
            if mayPush, calls.isEmpty, stopReason == .endTurn, let held, GivingUp.isIn(held), !GivingUp.isForTheUser(messages) {
                mayPush = false
                keepTurn()
                messages.append(.user([.text(GivingUp.push)]))
                hasPushed = true
                continue
            }
            if hasPushed, helper != nil, calls.isEmpty, stopReason == .endTurn, GivingUp.isIn(held ?? text), !GivingUp.isForTheUser(messages) {
                keepTurn()
                timesStuck += 1
                continue
            }
            if mayAnswerEarly, calls.isEmpty, stopReason == .endTurn, let answer = held, !GivingUp.isIn(answer), let reason = await doubt?(answer) {
                timesDoubted += 1
                keepTurn()
                messages.append(.user([.text(reason)]))
                continue
            }
            release()
            guard calls.isEmpty, stopReason == .endTurn else {
                finish(.failed("The model stopped before completing its response. Review any earlier changes before retrying."))
                return
            }
            if toolCallCount == 0 {
                let isInvented = Self.looksFabricatedToolTranscript(text, toolNames: surfaceToolNames), isAsking = context.unattended && Self.looksLikeUserQuestion(text)
                if isInvented || isAsking, mayDoubt {
                    mayDoubt = false
                    keepTurn()
                    messages.append(.user([.text(isInvented ? Self.nothingRan : Self.nobodyIsThere)]))
                    continue
                }
                if Self.looksLikeToolTranscript(text, toolNames: surfaceToolNames) {
                    finish(.failed("The answer describes actions Perry did not run, so nothing happened. Try again, or choose a different model in Settings."))
                    return
                }
                if isAsking {
                    finish(.failed("This Perry asked for confirmation during a scheduled run, and nobody was there to answer. Rewrite its job so it can act on its own, or choose a model that can use tools in Settings."))
                    return
                }
            }
            finish(.completed)
            return
        }
    }

    /// Keep pictures from the latest comparison. Older text can still answer a question, so trim it
    /// in batches only when it grows too long, preserving the provider's cached prefix.
    static func trimStaleObservations(_ messages: inout [ModelMessage]) {
        var screens = Set<String>()
        var observed = [Int]()
        for (index, message) in messages.enumerated() {
            switch message {
            case .assistant(_, let calls):
                screens = Set(calls.compactMap { call in
                    let name = call.name == ToolMenu.name ? call.arguments["tool"]?.stringValue ?? "" : call.name
                    return name.hasPrefix("screen.") || name.hasPrefix("ui.") || name == "browser.screenshot" ? call.id : nil
                })
            case .toolResult(let id, let content, _) where screens.contains(id):
                if content.contains(where: { if case .image = $0 { true } else { false } }) || text(in: content).utf8.count > staleHead * 2 {
                    observed.append(index)
                }
            case .user: screens.removeAll()
            default: break
            }
        }
        func isWords(_ index: Int) -> Bool {
            guard case .toolResult(_, let content, _) = messages[index] else { return false }
            return !text(in: content).hasPrefix("{")
        }
        var bytes = 0, kept = Set<Int>()
        let sizes = observed.map { index in if case .toolResult(_, let content, _) = messages[index] { text(in: content).utf8.count } else { 0 } }
        let limit = sizes.reduce(0, +) > mostScreens ? mostScreens / 2 : mostScreens
        for (index, size) in zip(observed, sizes).reversed() {
            bytes += size
            guard bytes <= limit else { break }
            if isWords(index) { kept.insert(index) }
        }
        let fresh = ModelMessage.freshObservationImages(in: messages)
        for (age, index) in observed.reversed().enumerated().dropFirst() {
            guard case .toolResult(let callID, let content, let isError) = messages[index] else { continue }
            let old = text(in: content)
            guard age > 1, !kept.contains(index) else {
                if fresh.contains(index) { continue }
                let kept = content.filter { if case .image = $0 { false } else { true } }
                if kept.count < content.count { messages[index] = .toolResult(callID: callID, content: kept.isEmpty ? [.text("[Older picture removed.]")] : kept, isError: isError) }
                continue
            }
            let pictures = fresh.contains(index) ? content.filter { if case .image = $0 { true } else { false } } : []
            let note = pictures.isEmpty ? "Older screen removed." : "Screen text shortened."
            let summary = "\(old.prefix(staleHead))\n[\(note) Its element ids are stale.]"
            messages[index] = .toolResult(callID: callID, content: [.text(summary)] + pictures, isError: isError)
        }
    }

    private static let staleHead = 400, mostScreens = 100_000

    private static func text(in content: [ModelContentPart]) -> String {
        content.lazy.compactMap { if case .text(let text) = $0 { return text }; return nil }.first ?? ""
    }

    /// Whether it says that something was done, as a plain answer about files can too.
    static func looksFabricatedToolTranscript(_ text: String, toolNames: Set<String>) -> Bool {
        let claimPattern = #"(?i)\b(created|wrote|written|saved|deleted|renamed|moved|copied|sent)\b[^.\n]{0,40}\b(file|folder|document|note|message|email|task)\b|\b(files?|folders?|documents?|notes?)\s+(\S+\s+)?(was\s+|were\s+|are\s+|has been\s+|have been\s+|now\s+)?(created|written|saved|deleted|renamed|moved|copied|sent)\b|\b(each|every|all|both|these|those|\d+)\s+files?\s+(now\s+)?(contain|hold|include)s?\b"#
        return text.range(of: claimPattern, options: .regularExpression) != nil || looksLikeToolTranscript(text, toolNames: toolNames)
    }

    static func looksLikeToolTranscript(_ text: String, toolNames: Set<String>) -> Bool {
        if text.range(of: #"(?m)^\s*\[(Observation|Action)\s*:"#, options: .regularExpression) != nil {
            return true
        }
        if text.range(of: #"(?im)^\s*\[\s*[A-Za-z]+\.[A-Za-z]+\s*\]\s*$"#, options: .regularExpression) != nil {
            return true
        }
        if text.range(of: #"(?i)\baction (was |is )?(not )?(completed|done|approved|denied|declined)\b"#, options: .regularExpression) != nil {
            return true
        }
        if text.range(of: #"(?i)\bapproval (was |is )?(not )?(given|granted|denied|declined)\b|\b(not|wasn'?t) approved\b"#, options: .regularExpression) != nil {
            return true
        }
        for name in toolNames where name.contains(".") {
            let lineStart = "(?im)^\\s*(?:[-*•]\\s*)?" + NSRegularExpression.escapedPattern(for: name) + "\\b"
            if text.range(of: lineStart, options: .regularExpression) != nil { return true }
            let callSyntax = "(?i)" + NSRegularExpression.escapedPattern(for: name) + "\\s*\\("
            if text.range(of: callSyntax, options: .regularExpression) != nil { return true }
        }
        return false
    }

    static func looksLikeUserQuestion(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasSuffix("?") { return true }
        return trimmed.range(
            of: #"(?i)\b(do you want (me )?to|please confirm|shall i|would you like me to|let me know if|awaiting (your )?(approval|confirmation|input|response)|waiting for (your )?(approval|confirmation|input|response|reply))\b"#,
            options: .regularExpression
        ) != nil
    }

    /// A model that sees no pictures can still do the rest of the task.
    private static func describePictures(in messages: inout [ModelMessage]) {
        func described(_ parts: [ModelContentPart]) -> [ModelContentPart] {
            parts.map { if case .image = $0 { .text("[A picture, which you can't see. Go by the names and words instead.]") } else { $0 } }
        }
        for (index, message) in messages.enumerated() {
            switch message {
            case .user(let parts): messages[index] = .user(described(parts))
            case .toolResult(let id, let parts, let isError): messages[index] = .toolResult(callID: id, content: described(parts), isError: isError)
            case .context(let parts): messages[index] = .context(described(parts))
            case .assistant: break
            }
        }
    }

    public static let unproven = "Perry tried this first, by itself, and couldn't prove that it worked. It may have gone through all the same, so look before doing it again. Then finish what the user asked."
    private static let goOn = "Your reply was cut off because it was too long. Go on from exactly where it stopped, without repeating any of it."
    private static let brokenOff = "Your reply broke off, and nothing in it was done. If it was a tool call, send that call again, whole and as valid JSON. If it was your answer, go on from exactly where it stopped, without repeating any of it."
    private static let mostDoubts = 3
    private static let takeOver = "You take over here from another model that was getting nowhere, so don't go on as it did. First work out from the last picture and names why its steps came to nothing. Then finish what the user asked another way: a menu, a shortcut, a search box, or another part of the window. If one part truly can't be done, do the rest and say in one sentence what stopped you."
    private static let lastWord = "Stop here. No tool will run any more. Tell the user in one or two sentences what is done, what isn't, and what stopped you."
    private static let nothingRan = "No tool has run yet, so nothing has been done. If the user asked for something to be done, do it now with the tools. If they only asked a question, answer it again in one sentence."
    private static let nobodyIsThere = "Nobody is there to answer a question. Decide it yourself from what was asked, do the work with the tools, and then say what you did."

    private struct Superseded: Error {}
    private static let supersededResult = "Not run: the user sent a correction first."
    private static let lostCall = "Not run: an earlier call broke off after some of it was done."
    private static let droppedCall = "The model dropped a call after Perry had started on it. Check what is done before you ask again."

    private static func words(of result: ToolResult) -> String {
        result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: " ")
    }

    private struct ToolExecutionStopped: Error {
        let reason: AgentFinish
    }

    struct VerifiedToolCompletion: Error {
        let call: ToolCall
        let result: ToolResult
        let text: String
    }

    private func executeTool(
        _ call: ToolCall,
        context: ToolContext,
        allowedTools: Set<String>,
        epoch: Int,
        sink: AsyncStream<AgentLoopEvent>.Continuation,
        nativeReceipt: CompletionReceipt? = nil
    ) async throws -> ToolResult {
        let result = try await runTool(call, context: context, allowedTools: allowedTools, epoch: epoch, sink: sink)
        sink.yield(.toolCallFinished(result))
        try Task.checkCancellation()
        let count = toolCallCount
        if let nativeReceipt, !result.isError, result.callID == call.id,
           dispatching == 0, !interrupted, !pauseRequested, steerQueue.isEmpty,
           let text = await nativeReceipt(call, result, count == 1) {
            try Task.checkCancellation()
            if interrupted { throw CancellationError() }
            if toolCallCount == count, dispatching == 0, !pauseRequested, steerQueue.isEmpty {
                throw VerifiedToolCompletion(call: call, result: result, text: text)
            }
        }
        return result
    }

    /// A call from a provider that runs tools itself. One that was started while it was being written is not run again.
    private func nativeCall(
        _ call: ToolCall, context: ToolContext, allowedTools: Set<String>, epoch: Int,
        sink: AsyncStream<AgentLoopEvent>.Continuation, nativeReceipt: CompletionReceipt?
    ) async throws -> ToolResult {
        claimedCalls.insert(call.id)
        if let current = drafted, !current.isClaimed {
            if let run = current.run {
                // Another call in its place means this one was lost, and the provider does not know what it did.
                guard current.id == call.id else {
                    cutModelCall?()
                    cutModelCall = nil
                    return .text(call.id, Self.lostCall, isError: true)
                }
                drafted?.isClaimed = true
                current.draft.close(call)
                let result = try await withTaskCancellationHandler { try await run.value } onCancel: { run.cancel() }
                if let index = nativeExchanges.lastIndex(where: { $0.call.id == call.id }) { nativeExchanges[index].call = call }
                report(result, sink: sink)
                if drafted?.id == call.id { drafted = nil }
                try Task.checkCancellation()
                return result
            }
            drafted = nil
        }
        return try await executeTool(call, context: context, allowedTools: allowedTools, epoch: epoch, sink: sink, nativeReceipt: nativeReceipt)
    }

    private func report(_ result: ToolResult, sink: AsyncStream<AgentLoopEvent>.Continuation) {
        guard drafted?.id == result.callID, drafted?.isReported == false else { return }
        drafted?.isReported = true
        sink.yield(.toolCallFinished(result))
    }

    /// Starts a call without waiting for the model to finish streaming: a read, or an action the model is still writing. Admission and pause checks
    /// run exactly as for a serial call; `toolCallFinished` is left to the caller so results surface in call order.
    private func startEarly(
        _ call: ToolCall,
        context: ToolContext,
        allowedTools: Set<String>,
        epoch: Int,
        sink: AsyncStream<AgentLoopEvent>.Continuation
    ) -> Task<ToolResult, Error> {
        let task = Task {
            let result = try await self.runTool(call, context: context, allowedTools: allowedTools, epoch: epoch, sink: sink)
            // An action that ran is reported even when the task was stopped meanwhile.
            if context.draft == nil { try Task.checkCancellation() }
            return result
        }
        runningEarly.append(task)
        return task
    }

    private func runTool(
        _ call: ToolCall,
        context: ToolContext,
        allowedTools: Set<String>,
        epoch: Int,
        sink: AsyncStream<AgentLoopEvent>.Continuation
    ) async throws -> ToolResult {
        try Task.checkCancellation()
        if interrupted { throw CancellationError() }
        if call.name == ToolMenu.name, let help = menu?.help(for: call) {
            toolCallCount += 1
            return .text(call.id, help)
        }
        guard allowedTools.contains(call.name) else {
            toolCallCount += 1
            return .text(call.id, "There is no tool called \(call.name) here, so nothing was done. There is: \(allowedTools.sorted().joined(separator: ", ")).", isError: true)
        }
        if isLastWord {
            timesRefused += 1
            return .text(call.id, Self.lastWord, isError: true)
        }
        if pauseRequested {
            sink.yield(.note("paused after \(toolCallCount) tool calls"))
            await suspendUntilResumed()
            try Task.checkCancellation()
            if interrupted { throw CancellationError() }
            sink.yield(.note("resumed"))
        }
        guard steerCount == epoch else { throw Superseded() }
        toolCallCount += 1
        sink.yield(.toolCallStarted(call))
        var context = context
        let permit = DispatchPermit()
        permits[ObjectIdentifier(permit)] = permit
        context.permit = permit
        context.checkContinuation = { [weak self] in
            guard permit.active else { throw CancellationError() }
            guard let self else { throw CancellationError() }
            try await self.checkContinuation(epoch: epoch)
        }
        dispatching += 1
        var result = await withTaskCancellationHandler {
            await host.handle(call, context: context)
        } onCancel: { permit.revoke() }
        permit.revoke()
        permits[ObjectIdentifier(permit)] = nil
        dispatching -= 1
        if result.needsReconciliation {
            sink.yield(.toolCallFinished(result))
            try Task.checkCancellation()
            guard !interrupted else { throw CancellationError() }
            throw ToolExecutionStopped(reason: .failed("I sent the action but couldn’t confirm the result. Check the app before trying again."))
        }
        if result.isError, let help = menu?.help(for: call), let fault = PerryToolHost.validate(call.arguments, against: host.spec(named: call.name)?.inputSchema ?? .null) {
            result = .text(call.id, "\(fault)\n\(help)", isError: true)
        }
        if provider?.executesTools == true { nativeExchanges.append((call, result)) }
        let asked = "\(call.name) \(call.arguments)"
        if host.spec(named: call.name)?.readOnly != true {
            (looks, looksAgain) = ([], 0)
        } else if !looks.insert("\(asked) \(Self.shown(result))").inserted {
            looksAgain += 1
            if looksAgain % 3 == 0 {
                result.isStuck = true
                result.content.insert(.text(Self.lookedAgain), at: 0)
            }
        }
        if result.isStuck { timesStuck += 1 }
        if result.isOver { (helper, timesStuck) = (nil, max(timesStuck + 1, Self.mostTimesStuck)) }
        cutSupersededModelCall()
        sameAnswers = (asked, result.content, sameAnswers.map { $0.call == asked && $0.content == result.content } == true ? (sameAnswers?.times ?? 0) + 1 : 1)
        if let times = sameAnswers?.times, times >= Self.mostSameAnswers {
            throw ToolExecutionStopped(reason: .failed("The model sent the same step \(times) times in a row and got the same answer each time, so I stopped it."))
        }
        return result
    }

    static let lookedAgain = "You have looked at the same things again and again since you last did something, and they show nothing new. What you are after is somewhere else. If it goes by a name, ui.do with the step open <that name> finds the app or the site it belongs to. If you have what you need already, do the next step or give the user the answer.\n\n"

    /// How long ago it was differs each time.
    private static func shown(_ result: ToolResult) -> Int {
        var hasher = Hasher()
        for part in result.content {
            switch part {
            case .text(let text): hasher.combine(withoutElapsedTime(text))
            case .image(let data, _): hasher.combine(data)
            }
        }
        return hasher.finalize()
    }

    private static func withoutElapsedTime(_ text: String) -> String {
        var kept = text.startIndex
        var output = ""
        // Searching from every digit retries the entire run when the suffix is missing.
        for suffix in text.ranges(of: " s after your last step") {
            var start = suffix.lowerBound
            while start > kept {
                let previous = text.index(before: start)
                let character = text[previous]
                if character.isASCII {
                    guard character == "." || character.isWholeNumber else { break }
                } else if text[previous..<start].wholeMatch(of: #/[\d.]/#) == nil {
                    break
                }
                start = previous
            }
            guard start < suffix.lowerBound else { continue }
            output += text[kept..<start]
            kept = suffix.upperBound
        }
        guard kept != text.startIndex else { return text }
        output += text[kept...]
        return output
    }

    private func unwrapped(_ call: ToolCall) -> ToolCall { menu?.unwrap(call) ?? call }

    private func checkContinuation(epoch: Int) throws {
        try Task.checkCancellation()
        guard !interrupted, !pauseRequested, steerCount == epoch else { throw CancellationError() }
    }

    private func suspendUntilResumed() async {
        while pauseRequested, !interrupted, !Task.isCancelled {
            await withTaskCancellationHandler {
                await withCheckedContinuation { (waiter: CheckedContinuation<Void, Never>) in
                    if pauseRequested, !interrupted, !Task.isCancelled {
                        pauseWaiters.append(waiter)
                    } else {
                        waiter.resume()
                    }
                }
            } onCancel: {
                Task { await self.wakePauseWaiters() }
            }
        }
    }

    private func wakePauseWaiters() {
        let waiters = pauseWaiters
        pauseWaiters.removeAll()
        for waiter in waiters { waiter.resume() }
    }

    private func drainSteers() -> [String] {
        let steers = steerQueue
        steerQueue.removeAll()
        return steers
    }

    private func separated(_ delta: String) -> String {
        guard let first = delta.first, let last = delta.last else { return delta }
        let afterTool = toolCallCount > toolCallsAtLastText && answerTail.map { !$0.isNewline } == true && !first.isNewline
        toolCallsAtLastText = toolCallCount
        answerTail = last
        return afterTool ? "\n\n" + delta : delta
    }

    /// Nil when asking again won't help. A task that has begun is worth a longer wait.
    static func pause(after error: ModelProviderError, times: Int, isUnderWay: Bool) -> Duration? {
        let waits: [Duration] = isUnderWay ? [.milliseconds(500), .seconds(2), .seconds(5), .seconds(10)] : [.milliseconds(400)]
        guard waits.indices.contains(times) else { return nil }
        switch error.kind {
        case .network, .malformed, .http(408), .http(500...599): return waits[times]
        case .rateLimited(let resetAt?):
            let left = resetAt.timeIntervalSinceNow
            return isUnderWay && left < 60 ? max(.seconds(left), waits[times]) : nil
        case .rateLimited(nil): return isUnderWay ? waits[times] : nil
        default: return nil
        }
    }

    public static func describe(_ error: ModelProviderError) -> String {
        let name = error.provider.displayName
        switch error.kind {
        case .rateLimited(let resetAt):
            let reset = resetAt.map { " until \(Self.timeFormatter.string(from: $0))" } ?? ""
            return "\(name) is out of requests\(reset). Try again later, or choose another brain in Settings > Brain."
        case .unauthenticated where error.provider == .codex:
            return "\(name) isn’t signed in. Connect it in Settings > Brain."
        case .unauthenticated:
            return "\(name) didn’t accept your key. Check it in Settings > Brain."
        case .network:
            return "I can’t reach \(name). Check your internet connection."
        case .http(let status) where status >= 500:
            return "\(name) had a server problem (error \(status)). Try again in a moment."
        case .http(let status):
            return "\(name) turned this request down (error \(status)). Try again, or choose another brain in Settings > Brain."
        default:
            return error.localizedDescription
        }
    }

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .none
        f.timeStyle = .short
        return f
    }()
}

/// Reads each tier's context window once per run. `prepareConversation`, the loop and summary maintenance all ask for
/// it, and a local server answers with an HTTP probe.
private final class CachedContextWindowProvider: ModelProvider, @unchecked Sendable {
    private let base: any ModelProvider
    private let lock = NSLock()
    private var windows: [ModelTier: Task<Int?, Error>] = [:]

    init(_ base: any ModelProvider) { self.base = base }

    var id: ProviderID { base.id }
    var displayName: String { base.displayName }
    var capabilities: ModelCapabilities { base.capabilities }
    var executesTools: Bool { base.executesTools }
    var streamsToolCalls: Bool { base.streamsToolCalls }

    func warm() async { await base.warm() }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        base.stream(request)
    }

    func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
        base.stream(request, executeTool: executeTool)
    }

    func stream(
        _ request: ModelRequest,
        executeTool: @escaping ToolExecutionHandler,
        overlaps: @escaping ToolOverlapPredicate
    ) -> AsyncThrowingStream<ModelEvent, Error> {
        base.stream(request, executeTool: executeTool, overlaps: overlaps)
    }

    func contextWindow(for tier: ModelTier) async throws -> Int? {
        let base = base
        let task = lock.withLock { () -> Task<Int?, Error> in
            if let existing = windows[tier] { return existing }
            let created = Task { try await base.contextWindow(for: tier) }
            windows[tier] = created
            return created
        }
        let window: Int?
        do {
            window = try await task.value
        } catch {
            lock.withLock { windows[tier] = nil }
            throw error
        }
        try Task.checkCancellation()
        return window
    }
}

/// Now and then a model writes its steps out as its answer instead of calling the tool with them. They are run, and never read to the user.
enum WrittenCall {
    static let tool = "ui.do"

    private static let prefixPattern = #/\s*(?:`{0,3}(?:json)?\s*)?\{?\s*"?(?:s|st|ste|step|steps"?\s*(?:[:=].*)?)?/#.dotMatchesNewlines()

    static func isBegun(in text: String) -> Bool {
        text.wholeMatch(of: prefixPattern) != nil
    }

    static func read(_ text: String) -> ToolCall? {
        guard let list = text.wholeMatch(of: #/\s*(?:```(?:json)?\s*)?\{?\s*"?steps"?\s*[:=]\s*(\[.*\])\s*\}?\s*(?:```)?\s*/#.dotMatchesNewlines())?.1,
              let steps = try? JSONValue(parsing: Data(list.utf8)), let all = steps.arrayValue, !all.isEmpty, all.allSatisfy({ $0.stringValue != nil }) else { return nil }
        return ToolCall(id: "written-\(UUID().uuidString)", name: tool, arguments: .object(["steps": steps]))
    }
}

/// "I can't tell from this window" is not an answer while there are tools left to find out with. The user never sees it:
/// the model is sent back once, and whatever it says next stands.
public enum GivingUp {
    static let push = """
    That is not an answer yet, and the user has not seen it. You can look at the window with screen.observe, open any app, \
    menu or page, and act there. Find it out or do it now, then answer. If it truly can't be done, say what is in the way in one sentence.
    """
    private static let pattern = #/(?i)\b(?:I|but|so|and) (?:can(?:no|['’])t|could(?:n['’]t| not)|(?:was |am )?unable to|do(?:n['’]t| not) (?:see|have))\b|\bI['’]m unable to\b|\b(?:is|are|was)(?:n['’]t| not) (?:\w+ )?(?:shown|showing|visible|listed|displayed|given|readable)\b|\b(?:doesn['’]t|does not|don['’]t|do not) (?:show|say|list|include)\b|\b(?:does|do)(?:n['’]t| not) (?:have|support|offer|allow)\b|\bno (?:way|option|button|command|setting|such)\b|\b(?:I['’]ll|I will|let me|I need to) (?:check|look|open|find|need|try)\b/#

    /// What a tool says when macOS, and not the app, is waiting for the user.
    public static let onlyTheUser = "only they may answer it"

    static func isForTheUser(_ messages: [ModelMessage]) -> Bool {
        for case .toolResult(_, let content, _) in messages.reversed() {
            return content.contains { if case .text(let text) = $0 { text.contains(onlyTheUser) } else { false } }
        }
        return false
    }

    static func isIn(_ text: String) -> Bool { text.firstMatch(of: pattern) != nil }

    /// The first sentence is in, and it isn't giving up.
    static func isRuledOut(_ start: String, confirmed: inout Bool) -> Bool {
        guard start.utf8.count > 240 || start.firstMatch(of: #/[.!?…:][”"')]*\s|\n/#) != nil else { return false }
        guard let match = start.firstMatch(of: pattern) else { return true }
        // Appending can undo a trailing word boundary, even across an apostrophe.
        // A space inside the stream fixes both the preceding grapheme and the boundary.
        confirmed = start[match.range.upperBound...].first == " "
        return false
    }
}
