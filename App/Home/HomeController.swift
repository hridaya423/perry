import AppKit
import Combine
import SwiftUI
import PerryBrain
import PerryGuide
import PerryOverlay

@MainActor
final class HomeController {
    struct AcceptedInput {
        let threadID: UUID
        let request: PerryThread.WaitingInput
        let saved: Task<Void, Error>
    }

    private var acceptsInput = true
    private var work: [UUID: (task: Task<Void, Never>, cancelOnMaintenance: Bool)] = [:]
    private var inputSaveTask: Task<Void, Error>?
    private var refreshTask: Task<Void, Never>?
    private let talkContextStore = TalkContextStore()
    private var nextThreadID = UUID()
    private var cancellables = Set<AnyCancellable>()
    private var pendingDrafts: [UUID: String] = [:]
    private var draftFlushScheduled = false

    func joinInputSaves() async {
        _ = await inputSaveTask?.result
    }

    func joinPendingWrites(timeout: Duration = .seconds(2)) async {
        let drafts = [welcomeDraftSaveTask, draftSaveTask, recoveryWriteTask].compactMap { $0 }
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            var resumed = false
            var timer: Task<Void, Never>?
            let finish: @MainActor () -> Void = {
                guard !resumed else { return }
                resumed = true
                timer?.cancel()
                continuation.resume()
            }
            Task { @MainActor in
                await self.flushDrafts()
                await self.joinInputSaves()
                for task in drafts { await task.value }
                finish()
            }
            timer = Task { @MainActor in
                try? await Task.sleep(for: timeout)
                finish()
            }
        }
    }

    let homeModel = HomeModel()
    private var welcomeDraftEdited = false
    private var welcomeDraftLoaded = false
    private var welcomeDraftSaveTask: Task<Void, Never>?
    private var recoveryWriteTask: Task<Void, Never>?
    private var draftSaveTask: Task<Void, Never>?

    /// Coalesces keystrokes for one draft instead of rewriting the conversation per character.
    private func queueDraft(_ draft: String, for id: UUID) {
        guard acceptsInput else { return }
        pendingDrafts[id] = draft
        guard !draftFlushScheduled else { return }
        draftFlushScheduled = true
        let previous = draftSaveTask
        draftSaveTask = Task { @MainActor in
            await previous?.value
            try? await Task.sleep(for: .milliseconds(300))
            await self.flushDrafts()
        }
    }

    func flushDrafts() async {
        guard !pendingDrafts.isEmpty else {
            draftFlushScheduled = false
            return
        }
        guard let store = threadStore else {
            pendingDrafts.removeAll()
            draftFlushScheduled = false
            return
        }
        while !pendingDrafts.isEmpty {
            let batch = Array(pendingDrafts)
            pendingDrafts.removeAll(keepingCapacity: true)
            for (index, entry) in batch.enumerated() {
                do {
                    try await store.setDraft(entry.value, for: entry.key)
                } catch {
                    for remaining in batch[index...] where pendingDrafts[remaining.key] == nil {
                        pendingDrafts[remaining.key] = remaining.value
                    }
                    draftFlushScheduled = false
                    homeModel.storageError = "Couldn’t save your draft. Keep Perry open and try again. \(error.localizedDescription)"
                    return
                }
            }
        }
        draftFlushScheduled = false
        homeModel.storageError = nil
    }

    var threadStore: ThreadStore?
    var captureTarget: (() -> ScreenTargetHint?)?
    var answerProvider: ((AcceptedInput, ScreenTargetHint?, @MainActor @Sendable (String) -> Void) async -> AgentFinish)?
    var onStop: ((UUID) -> Void)?
    var onOpenConversation: (() -> Void)?

    func bindWorkingThreads(_ publisher: some Publisher<Set<UUID>, Never>) -> AnyCancellable {
        publisher
            .receive(on: DispatchQueue.main)
            .sink { [weak self] threads in
                guard let self else { return }
                self.homeModel.workingThreads = threads
                self.performWork { await self.refreshThreads() }
            }
    }

    func closeAdmission() {
        acceptsInput = false
        for item in work.values where item.cancelOnMaintenance { item.task.cancel() }
    }

    func joinAll() async {
        for item in work.values { await item.task.value }
        await flushDrafts()
        await joinInputSaves()
    }

    func reopenAdmission() {
        acceptsInput = true
        homeModel.sendQueuedFollowUps()
    }

    func reloadAfterErasure() async {
        _ = await threadStore?.reload()
        pendingDrafts.removeAll()
        draftFlushScheduled = false
        draftSaveTask?.cancel()
        draftSaveTask = nil
        homeModel.drafts = [:]
        homeModel.clearQueues()
        homeModel.pendingQuestions = [:]
        homeModel.streamingAnswers = [:]
        homeModel.threadErrors = [:]
        homeModel.storageError = nil
        homeModel.unsavedInputs = []
        homeModel.savingInputs = []
        homeModel.workingThreads = []
        homeModel.stoppingThreads = []
        homeModel.conversationPositions = [:]
        homeModel.conversationTargets = [:]
        homeModel.newConversationTarget = nil
        homeModel.newConversationDraft = ""
        homeModel.sidebarSelection = nil
        welcomeDraftLoaded = false
        welcomeDraftEdited = false
        await restoreWelcomeDraft()
        await refreshThreads()
        homeModel.perrys = await perryListProvider?() ?? []
        homeModel.routines = routineListProvider?() ?? []
        homeModel.suggestions = []
    }

    @discardableResult
    private func performWork(cancelOnMaintenance: Bool = false, isUrgent: Bool = false, _ operation: @escaping @MainActor () async -> Void) -> Task<Void, Never>? {
        guard acceptsInput else { return nil }
        let id = UUID()
        var isDone = false
        let run = { @MainActor in
            defer { (isDone, self.work[id]) = (true, nil) }
            await operation()
        }
        let task = isUrgent ? Task.now(run) : Task { await run() }
        if !isDone { work[id] = (task, cancelOnMaintenance) }
        return task
    }

    func updatePerrys(_ perrys: [Perry]) {
        guard homeModel.perrys != perrys else { return }
        homeModel.perrys = perrys
    }

    var perryListProvider: (() async -> [Perry])?

    var suggestionController: SuggestionController?

    var routineListProvider: (() -> [LearnedRoutine])?
    var onRoutineRun: ((LearnedRoutine) -> Void)?
    var onRoutineRemove: ((LearnedRoutine) -> Void)?

    func updateSuggestions(_ cards: [SuggestionCard]) {
        homeModel.suggestions = cards
    }

    func refreshRoutines() {
        homeModel.routines = routineListProvider?() ?? []
    }

    func configure(deps: HomeModel.Deps) {
        homeModel.deps = deps
    }

    func openHome(selection: HomeModel.Selection? = nil) {
        guard acceptsInput else { return }
        if homeModel.newConversationDraft.isEmpty || homeModel.newConversationTarget == nil {
            homeModel.newConversationTarget = captureTarget?()
        }
        if let selection { homeModel.sidebarSelection = selection }
        refreshRoutines()
        performWork {
            await self.restoreWelcomeDraft()
            await self.refreshThreads()
            if let perryListProvider = self.perryListProvider {
                self.homeModel.perrys = await perryListProvider()
            }
        }
        NotchPresentation.shared.showsInteraction = false
        onOpenConversation?()
        PerfMark.mark("notch.workspace.opened")
    }

    func closeHome() {
        homeModel.deps.controller?.collapseNotch()
        if !pendingDrafts.isEmpty {
            Task { @MainActor in await self.flushDrafts() }
        }
    }

    init() {
        homeModel.onRetryInputSave = { [weak self] id in
            guard let self, self.acceptsInput, !self.homeModel.savingInputs.contains(id),
                  let input = self.homeModel.unsavedInputs.first(where: { $0.id == id }) else { return }
            _ = self.saveInput(input.request, to: input.threadID)
        }
        homeModel.onDiscardUnsavedInput = { [weak self] id in
            guard let self, self.acceptsInput, !self.homeModel.savingInputs.contains(id) else { return }
            self.homeModel.unsavedInputs.removeAll { $0.id == id }
        }
        homeModel.onNewDraftChanged = { [weak self] text in
            guard let self, self.acceptsInput else { return }
            self.welcomeDraftEdited = true
            self.welcomeDraftSaveTask?.cancel()
            self.welcomeDraftSaveTask = self.performWork {
                do {
                    try await Task.sleep(for: .milliseconds(400))
                    try await self.threadStore?.setWelcomeDraft(text)
                } catch is CancellationError {
                } catch {
                    self.homeModel.storageError = "Couldn’t save your draft. Keep Perry open and try again. \(error.localizedDescription)"
                }
            }
        }
        homeModel.onRestoreWaitingInput = { [weak self] id, inputID in
            guard let self, self.acceptsInput,
                  let thread = self.homeModel.threads.first(where: { $0.id == id }),
                  self.homeModel.draft(for: thread).isEmpty,
                  thread.pendingTurn == nil,
                  !self.homeModel.workingThreads.contains(id),
                  let input = thread.waitingInputs?.first(where: { $0.id == inputID }) else { return }
            self.homeModel.drafts[id] = input.text
            let previousWrite = self.recoveryWriteTask
            self.recoveryWriteTask = self.performWork {
                await previousWrite?.value
                do {
                    guard let store = self.threadStore else { throw CocoaError(.fileReadUnknown) }
                    try await store.restoreWaitingInput(inputID, from: id)
                    self.homeModel.storageError = nil
                    await self.refreshThreads()
                } catch { self.homeModel.storageError = "Couldn’t put that message back. It’s still listed here. \(error.localizedDescription)" }
            }
        }
        homeModel.onRemoveWaitingInput = { [weak self] id, inputID in
            guard let self, self.acceptsInput else { return }
            let previousWrite = self.recoveryWriteTask
            self.recoveryWriteTask = self.performWork {
                await previousWrite?.value
                _ = await self.inputSaveTask?.result
                do {
                    guard let store = self.threadStore else { throw CocoaError(.fileReadUnknown) }
                    try await store.removeWaitingInput(inputID, from: id)
                    self.homeModel.storageError = nil
                    await self.refreshThreads()
                } catch { self.homeModel.storageError = "Couldn’t remove that message. Try again. \(error.localizedDescription)" }
            }
        }
        homeModel.onResolveInterrupted = { [weak self] id in
            guard let self, self.acceptsInput, !self.homeModel.workingThreads.contains(id) else { return }
            self.performWork {
                guard let store = self.threadStore, let pending = await store.thread(id: id)?.pendingTurn else { return }
                do {
                    try await store.finishTurn(
                        to: id, runID: pending.id, answer: self.homeModel.streamingAnswers[id] ?? "",
                        outcome: .interrupted, failureReason: "You reviewed this task. I haven’t confirmed its changes."
                    )
                    self.homeModel.streamingAnswers[id] = nil
                    await self.refreshThreads()
                } catch {
                    self.homeModel.storageError = "Couldn’t mark this task as reviewed. Try again. \(error.localizedDescription)"
                }
            }
        }
        homeModel.onStop = { [weak self] id in
            guard let self, self.acceptsInput,
                  self.homeModel.pendingQuestions[id] != nil || self.homeModel.workingThreads.contains(id),
                  self.homeModel.stoppingThreads.insert(id).inserted else { return }
            if !self.pendingDrafts.isEmpty {
                Task { @MainActor in await self.flushDrafts() }
            }
            self.onStop?(id)
        }
        homeModel.onStartConversation = { [weak self] text in
            guard let self, self.acceptsInput, !self.homeModel.isCreatingConversation,
                  !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
            let mode = self.homeModel.composerMode
            if mode != .ask, let controller = self.homeModel.deps.controller {
                let goal = text.trimmingCharacters(in: .whitespacesAndNewlines)
                if mode != .background, self.startIsBlocked(by: controller) {
                    self.homeModel.composerNotice = "I’m still working on something. Stop it first, or wait."
                    return
                }
                self.homeModel.composerNotice = nil
                self.homeModel.composerMode = .ask
                self.homeModel.updateNewDraft("")
                switch mode {
                case .guide: controller.startGuiding(goal: goal)
                case .task: controller.subsystems.foreground.start(goal: goal)
                case .background: controller.subsystems.backgroundTasks.queue(goal: goal)
                case .ask: break
                }
                return
            }
            self.homeModel.isCreatingConversation = true
            let target = self.homeModel.newConversationTarget
            let input = self.acceptInput(text, threadID: UUID())
            self.homeModel.conversationTargets[input.threadID] = target
            self.submitHomeInput(input, target: target, welcomeDraft: text)
        }
        homeModel.onQueueFollowUp = { [weak self] threadID, request in
            guard let self, self.acceptsInput else { return }
            self.stageQueuedFollowUp(request, to: threadID)
        }
        homeModel.onSend = { [weak self] threadID, text, waitingInputID in
            guard let self, self.acceptsInput else { return false }
            let target = self.homeModel.conversationTargets[threadID]
            let input = self.acceptInput(text, threadID: threadID, waitingInputID: waitingInputID)
            self.homeModel.conversationTargets[input.threadID] = target
            self.submitHomeInput(input, target: target)
            return true
        }

        homeModel.$sidebarSelection
            .dropFirst()
            .sink { [weak self] _ in
                guard let self, self.acceptsInput, !self.pendingDrafts.isEmpty else { return }
                Task { @MainActor in await self.flushDrafts() }
            }
            .store(in: &cancellables)
        homeModel.onDraftChanged = { [weak self] id, draft in
            guard let self, self.acceptsInput else { return }
            self.queueDraft(draft, for: id)
        }
        homeModel.onSuggestionAct = { [weak self] card in
            guard let self, self.acceptsInput else { return }
            self.performWork {
                guard let store = self.threadStore else {
                    self.homeModel.storageError = "Conversation storage is unavailable. The suggestion is still here."
                    return
                }
                let threadID = UUID()
                do {
                    try await store.upsert(PerryThread(id: threadID, title: card.title, sourceServiceID: card.sourceServiceID, draft: card.body))
                    await self.refreshThreads()
                    self.homeModel.sidebarSelection = .thread(threadID)
                    self.suggestionController?.act(on: card) { card in
                        self.homeModel.send(threadID: threadID, text: card.body)
                    }
                } catch {
                    self.homeModel.storageError = "Couldn’t start a conversation from that suggestion. It’s still here. \(error.localizedDescription)"
                }
            }
        }
        homeModel.onSuggestionAdjust = { [weak self] card in
            guard let self, self.acceptsInput else { return }
            self.suggestionController?.adjust(card)
        }
        homeModel.onSuggestionDismiss = { [weak self] card in
            guard let self, self.acceptsInput else { return }
            self.suggestionController?.dismiss(card)
        }
        homeModel.onRoutineRun = { [weak self] routine in
            guard let self, self.acceptsInput else { return }
            self.onRoutineRun?(routine)
        }
        homeModel.onRoutineRemove = { [weak self] routine in
            guard let self, self.acceptsInput else { return }
            self.onRoutineRemove?(routine)
            self.refreshRoutines()
        }
        homeModel.onPerrySelected = { [weak self] perry in
            guard let self, self.acceptsInput, let uuid = UUID(uuidString: perry.threadID) else { return }
            self.performWork {
                if await self.threadStore?.thread(id: uuid) == nil {
                    do {
                        try await self.threadStore?.upsert(
                            PerryThread(id: uuid, title: perry.name, perryID: perry.id.uuidString)
                        )
                    } catch {
                        self.homeModel.storageError = "Couldn’t open a conversation with \(perry.name). Try again. \(error.localizedDescription)"
                        return
                    }
                }
                await self.refreshThreads()
                self.homeModel.sidebarSelection = .thread(uuid)
            }
        }
    }

    private func startIsBlocked(by controller: AppController) -> Bool {
        switch controller.sessionController.state {
        case .guiding, .asking, .talking, .executing: return true
        default:
            let foreground = controller.subsystems.foreground
            return foreground.supervisorActive || foreground.startIsInFlight
        }
    }

    private func submitHomeInput(_ input: AcceptedInput, target: ScreenTargetHint?, welcomeDraft: String? = nil) {
        let threadID = input.threadID
        homeModel.pendingQuestions[threadID] = .init(
            text: input.request.text, turnIndex: homeModel.threads.first { $0.id == threadID }?.turns.count ?? 0,
            inputID: input.request.id
        )
        homeModel.threadErrors[threadID] = nil
        if welcomeDraft != nil {
            performWork {
                _ = await input.saved.result
                self.homeModel.isCreatingConversation = false
            }
        }
        performWork(cancelOnMaintenance: true) {
            let finish = await self.presentRun(threadID: threadID, text: input.request.text) { onPartial in
                do {
                    try await input.saved.value
                    try Task.checkCancellation()
                    guard self.acceptsInput, !self.homeModel.stoppingThreads.contains(threadID) else { return .interrupted }
                    if let welcomeDraft, self.homeModel.newConversationDraft == welcomeDraft {
                        self.homeModel.updateNewDraft("")
                    }
                    return await self.answerProvider?(input, target, onPartial)
                        ?? .failed(PromptAssembler.noBrainAnswer)
                } catch is CancellationError {
                    return .interrupted
                } catch {
                    return .failed("Couldn’t save your message. Open Messages not saved to recover it.")
                }
            }
            if finish == .interrupted {
                try? await self.threadStore?.restoreWaitingInput(input.request.id, from: threadID)
                await self.refreshThreads()
            }
        }
    }

    /// The conversation that words spoken over this window will go to.
    func spokenThread(for key: TalkContextKey) -> UUID {
        talkContextStore.thread(for: key).flatMap { id in homeModel.threads.contains { $0.id == id } ? id : nil } ?? nextThreadID
    }

    func acceptInput(_ text: String, threadID requestedThreadID: UUID? = nil, contextKey: TalkContextKey? = nil, waitingInputID: UUID? = nil) -> AcceptedInput {
        guard acceptsInput else {
            return AcceptedInput(threadID: requestedThreadID ?? UUID(), request: .init(text: text), saved: Task { throw CancellationError() })
        }
        let threadID: UUID
        if TalkContextStore.isResetPhrase(text) {
            if let contextKey { talkContextStore.reset(contextKey) }
            threadID = UUID()
        } else if let requestedThreadID {
            threadID = requestedThreadID
        } else if let contextKey {
            if let mapped = talkContextStore.thread(for: contextKey),
               homeModel.threads.contains(where: { $0.id == mapped }) {
                threadID = mapped
            } else {
                threadID = nextThreadID
                nextThreadID = UUID()
            }
        } else if case .thread(let selected) = homeModel.sidebarSelection {
            threadID = selected
        } else {
            threadID = UUID()
        }
        if let contextKey { talkContextStore.record(contextKey, threadID: threadID) }
        let request = PerryThread.WaitingInput(id: waitingInputID ?? UUID(), text: text)
        PerfMark.mark("home.question.sent")
        let saved = saveInput(request, to: threadID)
        if !homeModel.threads.contains(where: { $0.id == threadID }) {
            var thread = PerryThread(id: threadID)
            thread.title = ThreadStore.derivedTitle(from: text)
            homeModel.threads.insert(thread, at: 0)
        }
        if waitingInputID == nil {
            homeModel.sidebarSelection = .thread(threadID)
        }
        return AcceptedInput(threadID: threadID, request: request, saved: saved)
    }

    private func saveInput(_ request: PerryThread.WaitingInput, to threadID: UUID) -> Task<Void, Error> {
        let isRetry = homeModel.unsavedInputs.contains { $0.id == request.id }
        let previousSave = inputSaveTask
        if !isRetry, pendingDrafts.isEmpty, let store = threadStore {
            // The main thread is redrawing now, and whoever waits for this save is about to act for the user.
            let saved = Task.detached(priority: .userInitiated) {
                _ = await previousSave?.result
                do { try await store.stageInput(request, to: threadID) } catch {
                    await self.retainUnsavedInput(request, threadID: threadID, error: error)
                    throw error
                }
                Task { @MainActor in self.refreshSoon() }
            }
            inputSaveTask = saved
            return saved
        }
        homeModel.savingInputs.insert(request.id)
        let saved = Task { @MainActor in
            _ = await previousSave?.result
            defer { self.homeModel.savingInputs.remove(request.id) }
            await self.flushDrafts()
            do {
                guard let store = self.threadStore else { throw CocoaError(.fileWriteUnknown) }
                if isRetry { _ = await store.reload() }
                try await store.stageInput(request, to: threadID)
                self.homeModel.unsavedInputs.removeAll { $0.id == request.id }
                if isRetry {
                    await self.refreshThreads()
                    self.homeModel.sidebarSelection = .thread(threadID)
                } else {
                    // Redrawing the list holds the main thread, and whoever waits for this save is about to press something.
                    self.refreshSoon()
                }
            } catch {
                self.retainUnsavedInput(request, threadID: threadID, error: error)
                throw error
            }
        }
        inputSaveTask = saved
        return saved
    }

    private func refreshSoon() {
        refreshTask?.cancel()
        refreshTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            self.refreshTask = nil
            await self.refreshThreads()
        }
    }

    private func stageQueuedFollowUp(_ request: PerryThread.WaitingInput, to threadID: UUID) {
        let previousSave = inputSaveTask
        inputSaveTask = Task<Void, Error> { @MainActor in
            _ = await previousSave?.result
            await self.flushDrafts()
            do {
                guard let store = self.threadStore else { throw CocoaError(.fileWriteUnknown) }
                try await store.stageInput(request, to: threadID)
                await self.refreshThreads()
            } catch {
                self.homeModel.storageError = "Couldn’t save your queued message. Keep Perry open until it sends. \(error.localizedDescription)"
            }
        }
    }

    private func retainUnsavedInput(_ request: PerryThread.WaitingInput, threadID: UUID, error: Error) {
        if let index = homeModel.unsavedInputs.firstIndex(where: { $0.id == request.id }) {
            homeModel.unsavedInputs[index].error = error.localizedDescription
        } else {
            homeModel.unsavedInputs.append(.init(threadID: threadID, request: request, error: error.localizedDescription))
        }
    }

    func runSpokenTurn(_ input: AcceptedInput, spatial: AgentCoordinator.SpatialContext?, coordinator: AgentCoordinator) -> (threadID: UUID, events: AsyncStream<AgentLoopEvent>, completion: Task<Void, Never>?) {
        let threadID = input.threadID
        let text = input.request.text
        guard acceptsInput else {
            return (threadID, AsyncStream { $0.yield(.finished(.interrupted)); $0.finish() }, nil)
        }
        guard homeModel.pendingQuestions[threadID] == nil, !coordinator.runningThreads.contains(threadID) else {
            return (threadID, AsyncStream { continuation in
                continuation.yield(.finished(.failed("This conversation is still working. Stop it or wait before asking another question.")))
                continuation.finish()
            }, nil)
        }
        homeModel.pendingQuestions[threadID] = .init(
            text: text, turnIndex: homeModel.threads.first { $0.id == threadID }?.turns.count ?? 0,
            inputID: input.request.id
        )
        let target = spatial?.target ?? homeModel.conversationTargets[threadID] ?? homeModel.newConversationTarget
        if homeModel.sidebarSelection != .thread(threadID) { homeModel.sidebarSelection = .thread(threadID) }
        homeModel.conversationTargets[threadID] = target
        let (events, continuation) = AsyncStream<AgentLoopEvent>.makeStream()
        let task = performWork(cancelOnMaintenance: true, isUrgent: true) {
            do {
                try await input.saved.value
            } catch {
                self.homeModel.turnEnded(threadID: threadID, finish: .failed(error.localizedDescription))
                self.homeModel.stoppingThreads.remove(threadID)
                self.homeModel.pendingQuestions[threadID] = nil
                continuation.yield(.finished(.failed(self.homeModel.storageError ?? error.localizedDescription)))
                continuation.finish()
                return
            }
            let finish = await self.presentRun(threadID: threadID, text: text) { onPartial in
                var answer = ""
                var finish: AgentFinish = .interrupted
                for await event in coordinator.run(threadID: threadID, goal: text, kind: .talk(spatial), runID: input.request.id, target: target, waitingInputID: input.request.id) {
                    switch event {
                    case .textDelta(let delta):
                        answer += delta
                        onPartial(answer)
                    case .finished(let outcome):
                        finish = outcome
                        continue
                    default: break
                    }
                    continuation.yield(event)
                }
                return finish
            }
            if finish == .interrupted {
                try? await self.threadStore?.restoreWaitingInput(input.request.id, from: threadID)
                await self.refreshThreads()
            }
            continuation.yield(.finished(finish))
            continuation.finish()
        }
        continuation.onTermination = { _ in task?.cancel() }
        return (threadID, events, task)
    }

    private func presentRun(
        threadID: UUID, text: String,
        operation: (@escaping @MainActor @Sendable (String) -> Void) async -> AgentFinish
    ) async -> AgentFinish {
        guard !Task.isCancelled, !homeModel.stoppingThreads.contains(threadID) else {
            homeModel.threadErrors[threadID] = "I stopped before starting. Your message is still here."
            homeModel.turnEnded(threadID: threadID, finish: .interrupted)
            homeModel.stoppingThreads.remove(threadID)
            homeModel.pendingQuestions[threadID] = nil
            await refreshThreads()
            return .interrupted
        }
        homeModel.threadErrors[threadID] = nil
        var markedFirstText = false
        let preview = AnswerPreview { [weak self] partial in
            guard let self, !self.homeModel.stoppingThreads.contains(threadID) else { return }
            self.homeModel.streamingAnswers[threadID] = partial
        }
        let finish = await operation { partial in
            if !markedFirstText, !partial.isEmpty {
                markedFirstText = true
                PerfMark.mark("home.answer.first_text")
            }
            preview.submit(partial)
        }
        preview.flush()
        if !markedFirstText, finish == .completed {
            PerfMark.mark("home.answer.first_text")
        }
        homeModel.threadErrors[threadID] = finish.failureReason
        if finish == .completed, homeModel.drafts[threadID] == text { homeModel.drafts[threadID] = nil }
        await refreshThreads()
        homeModel.turnEnded(threadID: threadID, finish: finish)
        homeModel.stoppingThreads.remove(threadID)
        homeModel.pendingQuestions[threadID] = nil
        if homeModel.threads.first(where: { $0.id == threadID })?.pendingTurn == nil {
            homeModel.streamingAnswers[threadID] = nil
        }
        await refreshThreads()
        return finish
    }

    func prepareConversation(target: ScreenTargetHint?) {
        guard acceptsInput else { return }
        if homeModel.newConversationDraft.isEmpty || homeModel.newConversationTarget == nil {
            homeModel.newConversationTarget = target
        }
        performWork {
            await self.restoreWelcomeDraft()
            await self.refreshThreads()
        }
    }

    @MainActor
    private func restoreWelcomeDraft() async {
        guard !welcomeDraftLoaded else { return }
        welcomeDraftLoaded = true
        do {
            let saved = try await threadStore?.welcomeDraft() ?? ""
            if !welcomeDraftEdited { homeModel.newConversationDraft = saved }
        } catch {
            homeModel.storageError = "Couldn’t open your unsent draft. Its file has been preserved. \(error.localizedDescription)"
        }
    }

    func refreshThreads() async {
        refreshTask?.cancel()
        refreshTask = nil
        var threads = await threadStore?.list() ?? []
        var hidden = Set(homeModel.queuedFollowUps.values.joined().map(\.id))
        hidden.formUnion(homeModel.pendingQuestions.values.compactMap(\.inputID))
        if !hidden.isEmpty {
            for index in threads.indices { threads[index].waitingInputs?.removeAll { hidden.contains($0.id) } }
        }
        homeModel.threads = threads
        if let issue = await threadStore?.readIssues().first {
            homeModel.storageError = "Some conversations couldn’t be opened. Their original files are preserved at \(issue.file.path). \(issue.message)"
        }
    }
}

extension Task where Success == Void, Failure == Never {
    /// Starts before returning. A task that is only queued waits behind whatever the main thread is drawing.
    @MainActor static func now(_ operation: @escaping @MainActor () async -> Void) -> Task {
        if #available(macOS 26, *) { return .immediate { await operation() } }
        return Task { await operation() }
    }
}
