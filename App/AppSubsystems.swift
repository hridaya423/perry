import AppKit
import Combine
import Foundation
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay
import PerryRuntimes
import SwiftUI

@MainActor
final class AppSubsystems {
    unowned let app: AppController

    init(app: AppController) {
        self.app = app
        brain.toolScopes = toolScopes
        brain.bundledLocal = { [unowned self] in self.localBrain.provider }
        brain.redactionVaults = storageDirectory.map { directory in
            RedactionVaults {
                let profile = MemoryFiles(directory: directory.appendingPathComponent("memory", isDirectory: true)).profileField("Name")
                return [profile].compactMap { $0 } + PronunciationStore(directory: directory).entries().map(\.written)
            }
        }
    }

    let toolScopes = MCPScopeRelay()

    let overlayState = PerryCursorState()

    let brain = BrainController()

    let foregroundWorkerLease = ForegroundWorkerLease()


    lazy var toolHost = AppToolHost.make(
        overlayState: self.overlayState,
        workers: self.workers,
        lease: self.foregroundWorkerLease,
        supportDirectory: self.storageDirectory,
        perryStore: self.perryStore,
        work: self.perryWork,
        openSettings: { [weak app = app] in app?.openSettings($0) }
    )

    private var perryWork: PerryWork {
        PerryWork(
            tasks: { [unowned self] in self.backgroundTasks.records },
            note: { [unowned self] in self.backgroundTasks.message(for: $0) },
            startTask: { [unowned self] in self.backgroundTasks.queue(goal: $0) },
            pauseTask: { [unowned self] in self.backgroundTasks.pause($0) },
            resumeTask: { [unowned self] in self.backgroundTasks.resume($0) },
            stopTask: { [unowned self] in self.backgroundTasks.cancel($0) },
            routines: { [unowned self] in self.routineLibrary.routines() },
            runRoutine: { [unowned self] routine in self.afterThisTurn { self.routineLibrary.run(routine) } },
            deleteRoutine: { [unowned self] in self.routineLibrary.remove($0) },
            recordRoutine: { [unowned self] in self.afterThisTurn { Task { await self.routineLibrary.beginRecording() } } }
        )
    }

    /// A routine needs the screen, which the turn that asked for it still holds.
    private func afterThisTurn(_ start: @escaping @MainActor () -> Void) {
        Task { @MainActor [weak self] in
            for _ in 0..<150 {
                try? await Task.sleep(for: .milliseconds(200))
                guard let self else { return }
                if self.app.isIdle, self.agentCoordinator.runningThreads.isEmpty { return start() }
            }
        }
    }


    lazy var localBrain: LocalBrain = {
        let storage = self.storageDirectory ?? FileManager.default.temporaryDirectory.appendingPathComponent("Perry", isDirectory: true)
        let local = LocalBrain(installer: LocalEngineInstaller(directory: storage.appendingPathComponent("LocalEngine", isDirectory: true)), modelsDirectory: storage.appendingPathComponent("Models", isDirectory: true))
        local.startWatchingMemoryPressure()
        return local
    }()

    lazy var perryStore: PerryStore? = self.storageDirectory.map {
        PerryStore(directory: $0.appendingPathComponent("perrys", isDirectory: true))
    }


    lazy var perryScheduler: PerrySchedulerController? = {
        guard let perryStore else { return nil }
        let scheduler = PerrySchedulerController(
            store: perryStore,
            coordinator: self.agentCoordinator,
            isBusy: { [unowned self] in self.foreground.supervisorActive }
        )
        scheduler.onPerrysChanged = { [unowned self] perrys in
            self.homeController.updatePerrys(perrys)
        }
        return scheduler
    }()


    lazy var mcp = MCPSocketLifecycle(
        makeSocket: { directory in
            PerryMCPSocket(host: self.toolHost, directory: directory, workers: self.workers, workerLease: self.foregroundWorkerLease)
        },
        mayStart: { [unowned app = app] in app.maintenance.isIdle },
        reportFailure: { [unowned app = app] in app.sessionStatus = $0 },
        scopes: self.toolScopes
    )

    lazy var overlayManager = OverlayWindowManager()

    let workers = ScreenWorkerService()

    lazy var spatial: SpatialSelectionController = SpatialSelectionController(
        overlayState: self.overlayState,
        workers: self.workers,
        targetHint: { [unowned self] in self.probe.currentTargetHint() },
        speak: { [unowned self] in self.voice.deliverVoiceReply($0) },
        setStatus: { [unowned app = app] in app.sessionStatus = $0 }
    )

    var storageDirectory: URL? {
        app.overrides.storageDirectory ?? AppController.supportDirectory
    }

    lazy var activityLog = ActivityLog(storageDirectory: self.storageDirectory)

    lazy var memoryStore = MemoryStore(storageDirectory: self.storageDirectory)

    lazy var transcriptStore = TranscriptStore(directory: self.storageDirectory)

    lazy var guideCoordinator = GuideSessionCoordinator(
        sessionController: app.sessionController,
        workers: self.workers,
        transcriptStore: self.transcriptStore,
        memoryStore: self.memoryStore,
        output: app.guideBridge,
        context: app.guideBridge,
        fullGuideCaptureLoader: app.overrides.fullGuideCaptureLoader,
        fullGuideContinuationBarrier: app.overrides.fullGuideContinuationBarrier,
        guidePlannerProvider: { [weak app = app] guide in
            guard let app else { return nil }
            return app.overrides.guidePlanner ?? self.brain.makeGuidePlanner(storageDirectory: self.storageDirectory) { [unowned self] provider, request in
                try await self.agentCoordinator.prepareGuideRequest(
                    threadID: guide.threadID, runID: guide.id, provider: provider, request: request
                )
            }
        },
        executionOwner: self.agentCoordinator
    )

    lazy var talkCapture = TalkObservationCapture(
        workers: self.workers,
        targetHint: { [unowned app = app] in app.guideBridge.guideTargetHint() },
        appBundleID: { [unowned app = app] in app.guideBridge.guideAppBundleID(for: $0) }
    )

    lazy var talkSkillLibrary = AppSkillLibrary(storageDirectory: self.storageDirectory)

    lazy var talkSpeechInput: SFSpeechInput = {
        let input = SFSpeechInput()
        input.preferences = { [unowned self] in (try? self.voice.currentDictationPreferences()) ?? .default }
        return input
    }()

    private var realtimeTalkVoiceInstance: RealtimeTalkVoice?
    func realtimeTalkVoice() -> RealtimeTalkVoice? {
        if let realtimeTalkVoiceInstance { return realtimeTalkVoiceInstance }
        guard let built = RealtimeTalkVoice.configured(
            fallbackInput: talkSpeechInput,
            fallbackOutput: talkOutput
        ) else { return nil }
        realtimeTalkVoiceInstance = built
        return built
    }

    lazy var talkOutput = SharedTalkOutput(voice: self.voice)

    private var lastPreparation: (model: BrainController.ModelChoice, browser: Bool, at: ContinuousClock.Instant)?

    private func prepareTalk() async {
        guard !Task.isCancelled else { return }
        let browser = PerryPreferences.browserIsConnected && app.guideBridge.guideTargetHint().bundleID.map(ChromeEndpoint.isBrowser) == true
        let model = brain.modelChoice
        if let lastPreparation, lastPreparation.model == model, lastPreparation.browser == browser,
           .now - lastPreparation.at < .seconds(15) { return }
        let started = ContinuousClock.now
        lastPreparation = (model, browser, started)
        let ready = await within(.seconds(3)) { @MainActor [weak self] () -> Bool? in
            guard let self, !Task.isCancelled else { return nil }
            async let vision = WindowEyes.prewarm()
            async let planner: Void = self.preparePlanner(browser: browser)
            guard let route = try? await self.brain.route(RouteRequirement(capabilities: [.vision, .streaming], tier: .fast)),
                  !Task.isCancelled, self.brain.modelChoice == model else { return nil }
            if browser { await route.provider.prepare(for: BrowserPlan.request()) }
            else { await self.agentCoordinator.prepareSpokenTask(using: route.provider) }
            _ = await (vision, planner)
            return true
        }
        if ready == nil, lastPreparation?.at == started { lastPreparation = nil }
    }

    private func preparePlanner(browser: Bool) async {
        guard !browser, let planner = await brain.planner(), !Task.isCancelled else { return }
        await planner.prepare(for: OnePlan.request())
    }

    lazy var talkSession: TalkSession = {
        app.talkSessionStarted = true
        let session = TalkSession(
            sessionController: app.sessionController,
            overlayState: self.overlayState,
            output: app.guideBridge,
            services: TalkSession.Services(
                makeInput: {
#if DEBUG
                    if let lab = TalkLabInput.makeInput(arguments: ProcessInfo.processInfo.arguments) {
                        return lab
                    }
#endif
                    let input: any TalkSpeechInput = self.realtimeTalkVoice()?.input ?? self.talkSpeechInput
                    return input
                },
                output: TalkSpeechOutputRouter(
                    realtime: { self.realtimeTalkVoice()?.output },
                    fallback: self.talkOutput
                ),
                capture: { [unowned self] in try await self.talkCapture.capture() },
                picture: { await LocalTalkObserver.addingPicture(to: $0) },
                acceptInput: { [unowned self] in self.homeController.acceptInput($0, threadID: $1, contextKey: $2) },
                targetHint: { [unowned app = app] in app.guideBridge.guideTargetHint() },
                circledArea: { [unowned self] in self.spatial.selection?.axRect },
                run: { [unowned self] input, spatial in
                    self.homeController.runSpokenTurn(input, spatial: spatial, coordinator: self.agentCoordinator)
                },
                waitForConversation: { [unowned self] threadID in
                    await self.agentCoordinator.waitForCompletion(threadID: threadID)
                },
                guide: { [unowned self] input, spatial, full in
                    let id = input.threadID
                    self.homeController.homeModel.sidebarSelection = .thread(id)
                    self.homeController.homeModel.conversationTargets[id] = spatial.target
                    self.guideCoordinator.startGuiding(goal: input.request.text, threadID: id, targetHint: spatial.target, full: full, waitingInput: input.request)
                },
                warm: { [weak self] in await self?.prepareTalk() },
                skill: { [unowned self] observation in
                    self.talkSkillLibrary.promptContext(for: observation.snapshot.appBundleID)
                },
                prepareInput: { [unowned self] in
                    if self.realtimeTalkVoice() == nil { self.talkSpeechInput.prepare() }
                },
                preparePlan: { [unowned self] command, context, threadID, runID in
                    await self.agentCoordinator.prepareSpeechPlan(command, context: context, threadID: threadID, runID: runID)
                },
                rehearse: { [unowned self] heard, hint in
                    guard VerifiedPlanTool.enabled else { return }
                    await QuickPick.rehearse(heard, hint: hint, provider: self.brain.quickProvider(), eyes: self.brain.quickEyes())
                },
                planBrowser: { [unowned self] goal, hint in
                    await self.agentCoordinator.rehearseBrowser(goal, target: hint)
                },
                planAhead: { [unowned self] goal, hint, isFinal, mayHold in
                    guard VerifiedPlanTool.enabled else { return false }
                    let quick = self.brain.quickProvider()
                    if mayHold, quick == nil, self.brain.modelChoice == .chatGPT, AgentCoordinator.canHoldChatGPT(goal),
                       let codex = await self.brain.planner() as? CodexAppServerProvider, await codex.canHoldToolCalls() {
                        if OnePlan.compound(goal) { return false }
                        return await OnePlan.rehearse(goal, hint: hint, provider: nil, memory: PerryPreferences.remembersPlans ? self.planMemory : nil, preferToolTurn: true)
                    }
                    let planner = if let quick { quick } else if isFinal || PerryPreferences.actsWhileTalking { await self.brain.planner() } else { nil as (any ModelProvider)? }
                    if isFinal, OnePlan.plansAheadOnly(planner) { return false }
                    return await OnePlan.rehearse(goal, hint: hint, provider: planner, memory: PerryPreferences.remembersPlans ? self.planMemory : nil)
                },
                askAhead: { [unowned self] goal, done, observation, firstPause in
                    guard PerryPreferences.actsWhileTalking else { return }
                    let threadID = self.homeController.spokenThread(for: .init(observation.processID, observation.windowID))
                    await self.agentCoordinator.askAhead(goal, after: done, observation: observation, skill: self.talkSkillLibrary.promptContext(for: observation.snapshot.appBundleID), threadID: threadID, firstPause: firstPause)
                },
                discardAhead: { [unowned self] in self.agentCoordinator.discardAhead() },
                lookFor: { step, hint in
                    guard VerifiedPlanTool.enabled else { return nil }
                    return await QuickPick.lookFor(step, hint: hint)
                },
                actEarly: { [unowned self] step, screenIsChanging in
                    guard PerryPreferences.actsWhileTalking else { return .notFound }
                    return await self.agentCoordinator.performEarly(step, screenIsChanging: screenIsChanging)
                },
                stopLookingEarly: { [unowned self] in self.agentCoordinator.stopLookingEarly() },
                readAhead: { await WindowLook.look(screenIsChanging: $0) },
                repin: { [unowned self] in self.probe.pinInvocationTarget() },
                makeClickInput: { [unowned self] onTranscript, onPartial, onLevel, onFailure in
                    let input = DictationController(onTranscript: onTranscript, onPartial: onPartial, onLevel: onLevel, onFailure: onFailure)
                    input.configure((try? self.voice.currentDictationPreferences()) ?? .default)
                    return input
                },
                stop: { [unowned self] threadID in self.agentCoordinator.stop(threadID: threadID) },
                clickOutput: self.talkOutput,
                hasSteerableTasks: { [unowned self] in
                    self.foreground.steerCandidate != nil || !self.backgroundTasks.steerCandidates.isEmpty
                },
                steer: { [unowned self] text, pointer in self.taskSteering.handle(text, pointer: pointer) }
            )
        )
        app.conversationVoiceObservation = session.$clickState.removeDuplicates().dropFirst()
            .receive(on: DispatchQueue.main)
            .sink { [weak app = app] state in app?.presentConversationVoice(state) }
        return session
    }()

    let voiceStatus = VoiceMode.Status()

    lazy var voiceMode = VoiceMode(talk: talkSession, hooks: VoiceMode.Hooks(
        makeInput: { [unowned self] in
#if DEBUG
            if let lab = TalkLabInput.makeInput(arguments: ProcessInfo.processInfo.arguments) { return lab }
#endif
            return self.talkSpeechInput
        },
        canListen: { [unowned self, weak app = app] in
            guard let app, !app.maintenance.isUnderMaintenance, self.talkSession.clickState == .idle, !self.voice.isTakingDictation else { return false }
            switch app.sessionState {
            case .idle, .talking, .reporting, .failed, .invoking, .asking, .executing: return true
            // A guide listens for its own words.
            case .guiding: return false
            }
        },
        pin: { [unowned self] in self.probe.pinInvocationTarget() },
        isSpeaking: { [unowned self] in self.voice.isSpeaking },
        hush: { [unowned self] in self.talkOutput.shutUp() },
        steer: { [unowned self, weak app = app] text in
            guard case .talking(let talk)? = app?.sessionState, let id = talk.threadID, self.agentCoordinator.runningThreads.contains(id) else { return false }
            self.agentCoordinator.steer(text, threadID: id)
            return true
        },
        direct: { [weak app = app] in
            guard let app else { return nil }
            switch app.sessionState {
            case .asking: return { app.commandRouter.route(commandText: $0) }
            case .executing(let execution): return { app.commandRouter.route(commandText: $0, voiceTaskScope: execution.taskID) }
            default: return nil
            }
        },
        changed: { [unowned self] isOn in
            self.isInVoiceMode = isOn
            PerryPreferences.keepsListening = isOn
            self.voice.refreshWakeWordListener()
        },
        cue: { SoundPlayer.play($0 ? .wake : .done) },
        failed: { [weak app = app] error in
            let isDenied = if case DictationController.DictationError.permissionDenied = error { true } else { false }
            app?.guideBridge.guideReportFailure(
                (error as? LocalizedError)?.errorDescription ?? "I couldn’t start listening. Check your microphone.",
                recovery: isDenied ? .privacy(.microphone) : .settings(.voice)
            )
        }
    ), status: voiceStatus)

    private var isPressedInVoiceMode = false
    private var isInVoiceMode = false

    lazy var modifierHoldMonitor = ModifierHoldMonitor(
        onHoldStart: { [weak app = app] in
            self.isPressedInVoiceMode = false
            guard let app, !app.maintenance.isUnderMaintenance else { return }
            if self.talkSession.clickState == .listening {
                self.talkSession.sendNow()
                return
            }
            self.isPressedInVoiceMode = self.voiceStatus.isOn
            if self.isPressedInVoiceMode { return self.voiceMode.pressed() }
            self.talkSession.cancelClick()
            self.probe.pinInvocationTarget()
            if app.isTaskActive {
                app.modifierHoldIsSteering = true
                self.voice.beginDictation(steering: true)
                return
            }
            self.talkSession.keyDown()
        },
        onHoldCommit: { [weak app = app] in
            guard app?.modifierHoldIsSteering == false, !self.isPressedInVoiceMode else { return }
            self.talkSession.holdCommitted()
            if self.brain.modelChoice == .local { self.localBrain.prewarm() }
        },
        onHoldEnd: { [weak app = app] in
            guard let app else { return }
            if self.isPressedInVoiceMode { return self.voiceMode.released() }
            if app.modifierHoldIsSteering {
                app.modifierHoldIsSteering = false
                self.voice.finishDictation()
            } else {
                self.talkSession.keyUp()
            }
        },
        onHoldCancel: { [weak app = app] in
            guard let app, !self.isPressedInVoiceMode else { return }
            if app.modifierHoldIsSteering {
                app.modifierHoldIsSteering = false
                self.voice.cancelInput()
            } else {
                self.talkSession.holdCancelled()
            }
        },
        onHoldTap: { [weak app = app] in
            guard let app, !self.isPressedInVoiceMode else { return }
            if app.modifierHoldIsSteering {
                app.modifierHoldIsSteering = false
                self.voice.cancelInput()
            } else if self.talkSession.phase == .listening {
                self.talkSession.holdCancelled()
                self.voiceMode.start()
            }
        },
        onComposer: { [weak app = app] in app?.toggleSession() }
    )

    lazy var voice = VoiceController(
        overlayState: self.overlayState,
        workers: self.workers,
        notifier: app.notifier,
        supportDirectory: { [unowned self] in self.storageDirectory },
        hooks: VoiceController.Hooks(
            setStatus: { [weak app = app] status in app?.sessionStatus = status },
            setTranscriptPreview: { [weak app = app] text in app?.transcriptPreview = text },
            dispatch: { [weak app = app] text, taskScope in app?.commandRouter.route(commandText: text, voiceTaskScope: taskScope) },
            wake: { [weak app = app] in app?.wake(cue: false) },
            sessionIsIdle: { [unowned self, weak app = app] in app?.isIdle == true && !self.isInVoiceMode },
            wakeListeningChanged: { [unowned self] listening in self.notchStatus.setListeningForWake(listening) },
            executingTaskID: { [weak app = app] in app?.executingTaskID },
            observeForSteering: { [unowned self] in try? await self.talkCapture.capture() }
        )
    )

    lazy var executionFinalizer = ExecutionFinalizer(
        transcriptStore: self.transcriptStore,
        memoryStore: self.memoryStore,
        notifier: app.notifier,
        beforeTranscriptAppend: app.overrides.finalizationPersistenceBarrier
    )

    lazy var runtimes = RuntimeCatalog(setupLoader: app.overrides.runtimeSetupLoader)

    lazy var probe: EnvironmentProbe = EnvironmentProbe(
        workers: self.workers,
        memoryStore: self.memoryStore,
        spatialSelection: { [unowned self] in self.spatial.selection },
        storageDirectory: { [unowned self] in self.storageDirectory },
        permissionSnapshotLoader: app.overrides.permissionSnapshotLoader,
        screenContextLoader: app.overrides.screenContextLoader
    )

    lazy var foreground: ForegroundTaskController = {
        let hooks = ForegroundTaskController.Hooks(
            setStatus: { [weak app = app] status in app?.sessionStatus = status },
            setTranscriptPreview: { [weak app = app] text in app?.transcriptPreview = text },
            isErasureInProgress: { [weak app = app] in app?.maintenance.isErasureInProgress ?? false },
            requestOnboarding: { [weak app = app] in app?.runOnboarding(force: true) },
            hidePanel: { [weak app = app] in app?.hidePanel() },
            dismissIntentCard: { [weak app = app] in app?.intentCards.dismiss() },
            stopSpatialMonitoring: { [unowned self] in self.spatial.stopMonitoring() },
            stopGuideObservation: { [unowned self] in self.guideCoordinator.stopClickObservation() },
            makeConfirmer: { [weak app = app] in app?.makeConfirmer() ?? InteractiveConfirmer(controller: nil) },
            routineVerified: { [unowned self] id in self.routineLibrary.recordVerifiedRun(id) },
            taskFinished: { [weak app = app] in app?.retireOverlayAfterTask() }
        )
        return ForegroundTaskController(
            sessionController: app.sessionController,
            workers: self.workers,
            probe: self.probe,
            voice: self.voice,
            activityLog: self.activityLog,
            executionFinalizer: self.executionFinalizer,
            overlayState: self.overlayState,
            workspaceCoordinator: self.backgroundTaskCoordinator,
            hooks: hooks,
            agentCoordinator: self.agentCoordinator,
            workerLease: self.foregroundWorkerLease,
            finalizationBarrier: app.overrides.finalizationBarrier,
            confirmer: app.overrides.confirmer,
            askUser: app.overrides.askUser,
            typedVerifier: app.overrides.typedVerifier
        )
    }()

    lazy var backgroundTaskCoordinator = app.overrides.taskCoordinator ?? TaskCoordinator(storageDirectory: self.storageDirectory)

    lazy var backgroundTaskRunner = ResumableTaskRunner(
        coordinator: self.backgroundTaskCoordinator,
        notifier: app.notifier,
        activityLog: self.activityLog
    )

    lazy var notchStatus: NotchStatusController = {
        let controller = NotchStatusController()
        controller.onOpenConversation = { [weak app = app] in app?.showPanel() }
        controller.onStopListening = { [unowned self] in self.voiceMode.stop() }
        controller.follow(self.voiceStatus)
        return controller
    }()

    lazy var homeThreadStore = ThreadStore(
        directory: (self.storageDirectory ?? URL(fileURLWithPath: NSTemporaryDirectory()))
            .appendingPathComponent("Threads", isDirectory: true)
    )

    lazy var toolConsent = ToolConsentStore(directory: AppController.supportDirectory)

    lazy var conversationLearner: ConversationLearner = {
        let memory = self.memoryStore
        self.homeController.homeModel.onForgetMemory = { record in Task { _ = await memory.forget(record.id) } }
        return ConversationLearner(
            complete: { [unowned self] in try await self.brain.completeOnDevice($0) },
            threads: self.homeThreadStore, memory: memory,
            remembered: { [unowned self] id, records in self.homeController.homeModel.remembered[id, default: []] += records },
            titled: { [unowned self] in Task { await self.homeController.refreshThreads() } }
        )
    }()

    lazy var planMemory = PlanMemory(directory: self.storageDirectory)
    lazy var upkeep = Upkeep(
        threads: self.homeThreadStore, transcripts: self.transcriptStore, activity: self.activityLog, memory: self.memoryStore,
        trash: self.storageDirectory?.appendingPathComponent("workspace/.trash", isDirectory: true)
    )

    lazy var agentCoordinator = AgentCoordinator(
        provider: { [unowned app = app] requirement in
            try await self.brain.route(requirement).provider
        },
        helper: { [brain = self.brain] in await brain.helper() },
        quickProvider: { self.brain.quickProvider() },
        planner: { await self.brain.planner() },
        quickEyes: { self.brain.quickEyes() },
        planMemory: { PerryPreferences.remembersPlans ? self.planMemory : nil },
        host: self.toolHost, threads: self.homeThreadStore, consent: self.toolConsent,
        perrys: self.perryStore,
        workers: self.workers, workerLease: self.foregroundWorkerLease,
        memoryContext: { [memoryStore = self.memoryStore] question in
            let config = await memoryStore.currentConfiguration()
            guard config.enabled else { return (false, nil) }
            async let profile = Self.profileForPrompt(in: AppController.supportDirectory)
            async let records = memoryStore.promptContext(appBundleID: nil, query: question)
            let text = await [profile, records].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: "\n\n")
            return (true, text.isEmpty ? nil : text)
        },
        promptEnvironment: {
            let permissions = await PerryPermissionSnapshot.probe()
            return PromptEnvironment(
                accessibility: permissions.accessibility,
                screenRecording: permissions.screenRecording.isUsable
            )
        },
        onTurnCompleted: { [unowned self] id, question, answer in
            self.conversationLearner.turnCompleted(threadID: id, question: question, answer: answer)
        }
    )

    @concurrent private static func profileForPrompt(in directory: URL?) async -> String? {
        directory.map { MemoryFiles(directory: $0.appendingPathComponent("memory", isDirectory: true)).promptBlock() }
    }

    lazy var notchPresence: NotchPresence = {
        let presence = NotchPresence(home: self.homeController)
        presence.onPreviewConversation = { [weak app = app] in app?.showPeek() }
        presence.previewFrame = { [weak app = app] in app?.sessionPanel.frame }
        presence.onEndPreview = { [weak app = app] in
            let presentation = NotchPresentation.shared
            guard let app, app.sessionPanel.isVisible, app.sessionPanel.expansion.peeking, app.sessionPanel.expansion.peekThread == nil,
                  !(presentation.showsInteraction && (presentation.current?.priority ?? .activity) != .activity) else { return false }
            app.endPeek()
            return true
        }
        presence.onFocusPeek = { [weak app = app] in app?.sessionPanel.focusWithoutActivating() }
        presence.moodObservation = overlayState.$voiceState.combineLatest(overlayState.$buddyState)
            .map { NotchMarkMood(PerryMood(voice: $0, buddy: $1)) }
            .removeDuplicates()
            .sink { [weak presence] in presence?.mark.setMood($0) }
        presence.onDismissConversation = { [weak app = app] in
            guard let app, app.sessionPanel.isVisible else { return false }
            app.collapseNotch()
            return true
        }
        return presence
    }()

    lazy var homeController: HomeController = {
        let controller = HomeController()
        controller.threadStore = self.homeThreadStore
        controller.captureTarget = { [unowned self] in self.probe.presentationTarget() }
        controller.answerProvider = { [weak app = app] input, target, onPartial in
            guard let app else { return .failed("Perry is shutting down.") }
            let threadID = input.threadID
            let prompt = input.request.text
            switch GuideIntentParser.parse(prompt) {
            case .guide:
                return await app.commandRouter.runHomeGuide(input: input, target: target, full: false, onPartial: onPartial)
            case .showEverything:
                return await app.commandRouter.runHomeGuide(input: input, target: target, full: true, onPartial: onPartial)
            default: break
            }
            var text = ""
            var finish: AgentFinish = .interrupted
            var steppedAside = false
            for await event in self.agentCoordinator.run(threadID: threadID, goal: prompt, runID: input.request.id, target: target, waitingInputID: input.request.id) {
                switch event {
                case .textDelta(let delta):
                    text += delta
                    onPartial(text)
                case .draw(let command): self.overlayState.apply(command)
                case .toolCallStarted(let call) where !steppedAside && ForegroundTaskController.isGUITool(call.name):
                    steppedAside = app.stepAside(from: threadID)
                case .finished(let outcome): finish = outcome
                default: break
                }
            }
            if finish == .completed { app.onboarding.noteTalkTurnCompleted() }
            if steppedAside { app.comeBack(to: threadID, answer: finish == .completed ? text : nil) }
            return finish
        }
        controller.onStop = { [unowned self] id in self.agentCoordinator.stop(threadID: id) }
        self.agentCoordinator.prepareWhileTyping(in: controller.homeModel) { [unowned self] in self.brain.modelChoice == .claudeCode }
        controller.onOpenConversation = { [weak app = app] in app?.showPanel() }
        app.agentRunningObservation = controller.bindWorkingThreads(self.agentCoordinator.$runningThreads)
        controller.perryListProvider = { [unowned self] in
            await self.perryStore?.list() ?? []
        }
        controller.configure(deps: HomeModel.Deps(
            controller: app,
            brain: self.brain,
            transcriptStore: self.transcriptStore,
            activityLog: self.activityLog,
            undoableEntryIDs: { [backgroundTasks = self.backgroundTasks] in
                await self.backgroundTasks.reloadRecords()
                return Set(self.backgroundTasks.records.compactMap { record -> UUID? in
                    guard !self.backgroundTasks.undoableDescriptions(for: record).isEmpty else { return nil }
                    if case .executable(let plan) = record.plan { return plan.planID }
                    return UUID(uuidString: record.id.rawValue)
                })
            },
            backgroundTasks: self.backgroundTasks
        ))
        return controller
    }()

    lazy var routineLibrary = RoutineLibraryController(
        store: RoutineStore(storageDirectory: self.storageDirectory),
        workers: self.workers,
        context: app.guideBridge,
        setStatus: { [weak app = app] status in app?.sessionStatus = status },
        speak: { [unowned self] text in self.voice.speak(text) },
        runRoutine: { [unowned self] routine, parameters in self.foreground.startRoutine(routine, parameters: parameters) },
        onRecordingChanged: { [weak app = app] recording in
            self.notchStatus.update(
                isRecording: recording,
                backgroundCount: app?.lastBackgroundCount ?? 0,
                awaitingApproval: app?.lastAwaitingApprovalCount ?? 0
            )
        },
        showRing: { [weak self] frame in self?.showRecognizedControlRing(frame) },
        providerCompleter: { [unowned self] in
            { prompt in try await self.brain.completeText(prompt) }
        }
    )

    private func showRecognizedControlRing(_ frame: AXElementFrame) {
        let rect = AXCoordinateConverter.appKitRect(
            axX: frame.x, axY: frame.y, width: frame.width, height: frame.height,
            primaryScreenMaxY: Double(NSScreen.screens.first?.frame.maxY ?? 0)
        )
        let ring = PerryGuidanceOverlay.ellipse(rect: rect.insetBy(dx: -6, dy: -6), accentHex: InkColor.onDarkHex, lineWidth: 3, fillOpacity: 0, duration: 1.2)
        overlayState.visualGuidanceOverlays.append(ring)
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(1.5))
            self?.overlayState.visualGuidanceOverlays.removeAll { $0.id == ring.id }
        }
    }

    lazy var backgroundTaskContextStore = BackgroundTaskContextStore(storageDirectory: self.storageDirectory)

    lazy var taskSteering = TaskSteering(actions: TaskSteering.Actions(
        candidates: { [unowned self] in
            (self.foreground.steerCandidate.map { [$0] } ?? []) + self.backgroundTasks.steerCandidates
        },
        deliver: { [unowned self] id, instruction, context in
            if id == ForegroundTaskController.steerID {
                self.foreground.steer(instruction, context: context)
            } else {
                self.backgroundTasks.steer(TaskID(rawValue: id), instruction: instruction, context: context)
            }
        },
        say: { [unowned self, weak app = app] message in
            Task { @MainActor in
                app?.sessionStatus = message
                self.voice.speak(message)
            }
        }
    ))

    lazy var backgroundTasks: BackgroundTaskController = {
        let hooks = BackgroundTaskController.Hooks(
            setStatus: { [weak app = app] status in app?.sessionStatus = status },
            isErasureInProgress: { [weak app = app] in app?.maintenance.isErasureInProgress ?? false },
            requestOnboarding: { [weak app = app] in app?.runOnboarding(force: true) },
            statusCountsChanged: { [weak app = app] _, active, awaiting in
                app?.lastBackgroundCount = active
                app?.lastAwaitingApprovalCount = awaiting
                self.notchStatus.update(
                    isRecording: self.routineLibrary.isRecording,
                    backgroundCount: active,
                    awaitingApproval: awaiting
                )
            },
            reportCorrection: { [weak app = app] message in
                app?.sessionStatus = message
                self.voice.speak(message)
            },
            finished: { line in
                await self.homeController.refreshThreads()
                guard let line else { return }
                self.notchStatus.show(line) { [weak app = self.app] in app?.showBackgroundTasks() }
            }
        )
        return BackgroundTaskController(
            workers: self.workers,
            coordinator: self.backgroundTaskCoordinator,
            runner: self.backgroundTaskRunner,
            contextStore: self.backgroundTaskContextStore,
            transcriptStore: self.transcriptStore,
            notifier: app.notifier,
            agentCoordinator: self.agentCoordinator,
            storageDirectory: { [weak app = app] in app?.overrides.storageDirectory },
            hooks: hooks
        )
    }()

    lazy var erasurePaths = PerryErasurePaths(supportDirectory: self.storageDirectory)

    lazy var completeErasure = CompleteErasureCoordinator(
        erasers: PerryLiveErasureErasers.make(
            paths: self.erasurePaths,
            taskCoordinator: self.backgroundTaskCoordinator,
            backgroundTaskContextStore: self.backgroundTaskContextStore,
            activityLog: self.activityLog,
            transcriptStore: self.transcriptStore,
            memoryStore: self.memoryStore,
            planMemory: self.planMemory
        ),
        ownedDataSweeper: PerryOwnedRootSweeper(
            roots: self.erasurePaths.completeErasureRoots
        )
    )
}
