import AppKit
import Combine
import UniformTypeIdentifiers
import SwiftUI
import PerryBrain
import PerryCore
import PerryOverlay
import PerryGuide

@MainActor
final class AppController: NSObject, NSApplicationDelegate, ObservableObject {

    private(set) var hotkey: HotkeyController?
    var conversationVoiceObservation: AnyCancellable?
    var markObservation: AnyCancellable?
    private var voicesLoaded: (any NSObjectProtocol)?
    var markClickMonitor: Any?
#if DEBUG
    var overlayDump: AnyCancellable?
#endif
    lazy var subsystems = AppSubsystems(app: self)
    lazy var maintenance = MaintenanceCoordinator(host: self)
    lazy var sessionPanel = SessionPanelPresenter { [unowned self] in
#if DEBUG
        let host = FirstClickHostingView(rootView: PerryDebugTextScale(arguments: ProcessInfo.processInfo.arguments).apply(
            to: CompactConversationView(controller: self)
        ))
#else
        let host = FirstClickHostingView(rootView: CompactConversationView(controller: self))
#endif
        host.sizingOptions = []
        return host
    }
    let intentCards = IntentCardPresenter.shared
    lazy var updateNoticeController = UpdateNoticeController(
        onPresent: { [weak self] in self?.showWhatsNew() },
        onSpeak: { [weak self] text in self?.subsystems.voice.speak(text) }
    )

    let notifier: any AppNotificationClient
    let overrides: LaunchOverrides
    lazy var guideBridge = GuideSessionBridge(host: self)
    lazy var commandRouter = CommandRouter(host: self)
    var talkSessionStarted = false
    var voiceOpenedNotch = false
    var modifierHoldIsSteering = false
    var lastBackgroundCount = 0
    var lastAwaitingApprovalCount = 0
    lazy var onboarding = OnboardingCoordinator(
        home: { [unowned self] in subsystems.homeController },
        showNotch: { [unowned self] in showPanel() }
    )
#if DEBUG
    var debugUnsavedQuitDecision: (() -> Bool)? {
        get { maintenance.debugUnsavedQuitDecision }
        set { maintenance.debugUnsavedQuitDecision = newValue }
    }
#endif
    @Published var sessionStatus = "Press \(PerryPreferences.wakeGesture.keys) when you want Perry."
    @Published var transcriptPreview = ""
    let sessionController: SessionController
    private var sessionStateObservation: AnyCancellable?
    private var overlayRetirement: Task<Void, Never>?
    private var overlayReturn: AnyCancellable?
    var overlayRetirementDelay = Duration.seconds(8)
    var agentRunningObservation: AnyCancellable?

    init(sessionController: SessionController, overrides: LaunchOverrides) {
        self.sessionController = sessionController
        self.overrides = overrides
        notifier = overrides.notifier ?? SystemNotifier()
        super.init()
        observeSessionState()
    }

    override convenience init() {
#if DEBUG
        self.init(sessionController: SessionController(), overrides: .launch(arguments: ProcessInfo.processInfo.arguments))
#else
        self.init(sessionController: SessionController(), overrides: LaunchOverrides())
#endif
    }

    var isTaskActive: Bool {
        if case .executing = sessionState { return true }
        return false
    }
    var executingTaskID: UUID? {
        guard case .executing(let execution) = sessionState else { return nil }
        return execution.taskID
    }
    var sessionState: SessionState { sessionController.state }
    var isIdle: Bool {
        if case .idle = sessionState { return true }
        return false
    }

    private func observeSessionState() {
        sessionController.onTransitionRejected = { [weak self] in
            self?.sessionStatus = "I stopped because something changed unexpectedly. Try again."
        }
        sessionStateObservation = sessionController.$state.sink { [weak self] state in
            guard let self else { return }
            self.subsystems.foreground.handleSessionState(state)
            let previous = self.sessionController.state
            if self.talkSessionStarted {
                if previous.isTalkingSession, !state.isTalkingSession {
                    self.subsystems.talkSession.cancel()
                } else if previous.isAskingSession, !state.isAskingSession {
                    self.subsystems.talkSession.cancelAsk()
                }
            }
            if let cue = SoundPlayer.cue(from: self.sessionController.state, to: state) {
                SoundPlayer.play(cue)
            }
            self.sessionPanel.rest(state.isTalkingSession && !self.sessionPanel.isVisible)
            self.objectWillChange.send()
        }
        NSWorkspace.shared.notificationCenter.addObserver(
            self,
            selector: #selector(handleSystemSleep),
            name: NSWorkspace.willSleepNotification,
            object: nil
        )
    }

    nonisolated static var supportDirectory: URL? {
        if let override = ProcessInfo.processInfo.environment["PERRY_DATA_DIRECTORY"], !override.isEmpty {
            return URL(fileURLWithPath: override, isDirectory: true)
        }
        return try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
            .appendingPathComponent("Perry", isDirectory: true)
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        subsystems.homeController.openHome()
        return false
    }

    private func chooseFirstVoice() {
        voicesLoaded.map(NotificationCenter.default.removeObserver)
        voicesLoaded = nil
        guard PerryPreferences.speechEngine.isEmpty, VoiceController.naturalVoices().isEmpty else { return }
        PerryPreferences.speechEngine = SpeechEngineChoice.kokoro.rawValue
        KokoroInstaller.shared.start()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        PerfMark.mark("launch.delegate_begin")
        AXQuery.limitWaiting()
        NSApp.appearance = NSAppearance(named: .darkAqua)
        NSApp.setActivationPolicy(.accessory)
        NotchPresentation.shared.onPresent = { [weak self] priority in self?.showPanel(activate: priority == .approval || priority == .routine) }
        ProcessInfo.processInfo.disableAutomaticTermination(
            "Perry is a session-ready companion"
        )
#if DEBUG
        if debugHandleEarlyLaunchSurface() { return }
        // A test host must not register hotkeys, open onboarding or recover real tasks beside the tests.
        if ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil { return }
#endif
        subsystems.brain.warmSelectedCodex()
        Keys.readLayout()
        installHotkey()
        if hotkey != nil { PerfMark.mark("launch.hotkey_installed") }
        if let support = subsystems.storageDirectory {
            do {
                try FileManager.default.createDirectory(at: support.appendingPathComponent("workspace", isDirectory: true), withIntermediateDirectories: true)
            } catch {
                subsystems.homeController.homeModel.storageError = "Couldn’t prepare Perry’s work folder. File tasks won’t start until it exists. \(error.localizedDescription)"
            }
        }
        notifier.configure(
            onApprove: { [weak self] taskID, actionID, revision in
                self?.subsystems.backgroundTasks.approve(taskID, expectedActionID: actionID, expectedRevision: revision)
            },
            onDeny: { [weak self] taskID, revision in
                self?.subsystems.backgroundTasks.deny(taskID, expectedRevision: revision)
            },
            onOpen: { [weak self] in
                self?.showBackgroundTasks()
            }
        )
        ensureSupportDirectory()
        subsystems.voice.startInputListeners()
        subsystems.modifierHoldMonitor.start()
#if DEBUG
        if ProcessInfo.processInfo.arguments.contains("--perry-talk-drill") {
            installTalkDrillTrigger()
        }
        if ProcessInfo.processInfo.arguments.contains("--perry-page-drill") {
            installPageDrillTrigger()
        }
        if GuideDrillRecorder.enabled {
            installGuideDrillTrigger()
        }
        if ProcessInfo.processInfo.arguments.contains("--perry-task-drill") {
            installTaskDrillTrigger()
        }
        installOverlayDump()
#endif
        DispatchQueue.main.async { [weak self] in self?.warmSessionSurfaces() }
        KokoroVoice.prepareAfterUpdate()
        markObservation = subsystems.overlayState.$visualGuidanceOverlays
            .scan(([PerryGuidanceOverlay](), [PerryGuidanceOverlay]())) { ($0.1, $1) }
            .filter { $0.1.count > $0.0.count }
            .sink { [weak self] _ in self?.showOverlayForMarks() }
        markClickMonitor = NSEvent.addGlobalMonitorForEvents(matching: .leftMouseDown) { [weak self] _ in
            let point = NSEvent.mouseLocation
            Task { @MainActor in self?.subsystems.overlayState.dismissMarks(at: point) }
        }
        subsystems.notchPresence.start()
        if PerryPreferences.speechEngine.isEmpty {
            voicesLoaded = NotificationCenter.default.addObserver(forName: .perryVoicesLoaded, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.chooseFirstVoice() }
            }
            if VoiceController.voicesAreLoaded { chooseFirstVoice() } else { VoiceController.warmVoiceCatalog() }
        } else if SpeechEngineChoice.current == .kokoro {
            KokoroInstaller.shared.start()
        }
#if DEBUG
        applyDebugLaunchSurface()
#else
        onboarding.runIfNeeded()
#endif
        if let dir = subsystems.storageDirectory, !maintenance.isUnderMaintenance { subsystems.mcp.startAfterLaunch(directory: dir) }
        updateNoticeController.start()
        subsystems.upkeep.start()
        SoundPlayer.warmUp()
        DictationController.warmPermissionCache()
        subsystems.talkSpeechInput.warmUp()
        subsystems.realtimeTalkVoice()?.warmUp()
        if subsystems.brain.modelChoice != .chatGPT {
            Task { [brain = subsystems.brain] in
                if brain.modelChoice == .local { await brain.refresh() }
                guard let decision = try? await brain.route(RouteRequirement(capabilities: [.vision, .streaming], tier: .fast)) else { return }
                await decision.provider.warm()
            }
        }
        if PerryPreferences.keepsListening { subsystems.voiceMode.start(quietly: true) }
        subsystems.voice.refreshWakeWordListener()
        Task(priority: .utility) { @MainActor [weak self] in
            guard let self, !maintenance.isUnderMaintenance else { return }
            subsystems.perryScheduler?.start()
            if subsystems.storageDirectory != nil, ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil {
                await subsystems.localBrain.fetchMissingEngine()
            }
        }
        Task(priority: .utility) { @MainActor [weak self] in
            await self?.subsystems.backgroundTasks.recoverInterruptedAndStartQueued()
        }
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleWipeDataRequested),
            name: .perryWipeDataRequested,
            object: nil
        )
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(screenParametersChanged),
            name: NSApplication.didChangeScreenParametersNotification,
            object: nil
        )
    }

    @objc private func screenParametersChanged() {
        handleScreenLayoutChanged()
    }

    private func ensureSupportDirectory() {
        guard let directory = Self.supportDirectory else { return }
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            if let codexRuntimeHome = RuntimeCatalog.codexRuntimeHome {
                try FileManager.default.createDirectory(at: codexRuntimeHome, withIntermediateDirectories: true)
            }
        } catch {
            sessionStatus = "I couldn’t prepare my data folder."
        }
    }


    private func installHotkey() {
        let gesture = PerryPreferences.wakeGesture
        do {
            guard let registration = gesture.carbonHotkey else { throw HotkeyController.HotkeyError.needsModifier }
            hotkey = try HotkeyController(modifiers: registration.modifiers, keyCode: registration.keyCode) { [weak self] in
                Task { @MainActor in self?.toggleSession() }
            }
        } catch {
            hotkey = nil
            sessionStatus = "I couldn’t set \(gesture.keys). Choose another shortcut in Settings > General."
        }
    }

    func toggleSession() {
        PerfMark.mark("invoke.keydown")
        sessionPanel.keyboardInitiated = true
        defer { sessionPanel.keyboardInitiated = false }
        if isIdle {
            wake()
        } else {
            dismiss()
        }
    }

    func wake(cue: Bool = true) {
        guard isIdle, sessionController.transition({ try sessionController.wake() }) else { return }
        subsystems.voice.refreshWakeWordListener()
        sessionStatus = "Listening for a request."
        transcriptPreview = ""
        subsystems.spatial.clearSelection()
        subsystems.probe.pinInvocationTarget()
        if subsystems.brain.modelChoice == .local { subsystems.localBrain.prewarm() }
        subsystems.brain.warmSelectedCodex()
        PerfMark.mark("wake.pinned")
        subsystems.overlayState.voiceState = .idle
        subsystems.overlayState.taskBubbleText = nil
        subsystems.overlayState.circleSelectSnappedRect = nil
        subsystems.overlayState.circleSelectSnapLabel = nil
        subsystems.overlayManager.showOverlay(onScreens: NSScreen.screens, state: subsystems.overlayState)
        PerfMark.mark("wake.overlay")
        subsystems.spatial.startMonitoring()
        showPanel()
        if cue { SoundPlayer.play(.wake) }
    }

    func dismiss() {
        if subsystems.guideCoordinator.dismissIfActive() { return }
        if sessionController.requestDismissal() == .stopExecution {
            sessionStatus = "Stopping safely…"
            subsystems.voice.cancelInput()
            subsystems.voice.shutUp()
            intentCards.dismiss()
            Task { await self.subsystems.foreground.cancelActiveSupervisor() }
            hidePanel()
            return
        }
        subsystems.foreground.cancelStartTask()
        if case .invoking(let invocation) = sessionState {
            subsystems.foreground.cancelInvocationIfCurrent(invocation.id)
        }
        sessionStatus = "Ready when you are."
        subsystems.probe.clearInvocationTarget()
        subsystems.guideCoordinator.stopClickObservation()
        subsystems.spatial.stopMonitoring()
        subsystems.voice.cancelInput()
        subsystems.voice.shutUp()
        intentCards.dismiss()
        Task { await self.subsystems.foreground.cancelActiveSupervisor() }
        clearSessionSurfaces()
    }

    func showOverlayForMarks() {
        guard !subsystems.overlayManager.isShowingOverlay() else { return }
        subsystems.overlayManager.showOverlay(onScreens: NSScreen.screens, state: subsystems.overlayState)
    }

    func clearSessionSurfaces() {
        subsystems.overlayState.clearGuideOverlays()
        subsystems.overlayManager.fadeOutAndHideOverlay()
        hidePanel()
        subsystems.voice.refreshWakeWordListener()
    }


    func retireOverlayAfterTask() {
        overlayReturn = nil
        overlayRetirement?.cancel()
        overlayRetirement = Task { [weak self, delay = overlayRetirementDelay] in
            var wait = delay
            repeat {
                guard (try? await Task.sleep(for: wait)) != nil else { return }
                wait = min(delay, .milliseconds(500))
            } while self?.overlayIsNeeded == true
            self?.retireOverlay()
        }
    }

    private var overlayIsNeeded: Bool {
        guard Self.isOver(sessionState) else { return true }
        let overlay = subsystems.overlayState
        let background = subsystems.backgroundTasks
        return overlay.voiceState != .idle || subsystems.voice.isSpeaking
            || !overlay.visualGuidanceOverlays.isEmpty || overlay.detectedElementScreenLocation != nil
            || background.runningCount > 0
            || background.records.contains { !$0.isTerminal && $0.checkpoint.isAwaitingApproval }
            || NotchPresentation.shared.entries.contains { $0.priority != .activity }
    }

    private static func isOver(_ state: SessionState) -> Bool {
        switch state {
        case .idle, .reporting, .failed: true
        default: false
        }
    }

    private func retireOverlay() {
        guard subsystems.overlayManager.isShowingOverlay() else { return }
        let overlay = subsystems.overlayState
        subsystems.overlayManager.fadeOutAndHideOverlay()
        overlay.buddyState = .idle
        overlay.agentTaskBubbleText = nil
        overlay.taskBubbleText = nil
        overlayReturn = sessionController.$state.map { !Self.isOver($0) }
            .merge(with: overlay.$voiceState.map { $0 != .idle }, overlay.$buddyState.map { $0 != .idle })
            .first { $0 }
            .sink { [weak self] _ in self?.showOverlayForMarks() }
    }

    @objc private func handleSystemSleep() {
        subsystems.foreground.takeOver()
    }

    func showWhatsNew() {
        subsystems.homeController.openHome(selection: .whatsNew)
    }


    func runOnboarding(force: Bool) {
        onboarding.run(force: force)
    }

    func openOnboardingSettings() {
        openSettings(.brain)
    }

    func updateWakeShortcut(_ gesture: Gesture) throws {
        guard let registration = gesture.carbonHotkey else { throw HotkeyController.HotkeyError.needsModifier }
        if let hotkey {
            try hotkey.update(modifiers: registration.modifiers, keyCode: registration.keyCode)
        } else {
            hotkey = try HotkeyController(modifiers: registration.modifiers, keyCode: registration.keyCode) { [weak self] in
                Task { @MainActor in self?.toggleSession() }
            }
        }
        PerryPreferences.wakeGesture = gesture
        sessionStatus = "Wake shortcut changed to \(gesture.keys)."
    }

}

