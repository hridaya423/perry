import AppKit
import PerryOverlay
import SwiftUI

@MainActor
final class AnswerPreview {
    private let display: (String) -> Void
    private let interval: Duration
    private var next = ContinuousClock.now
    private var pending: String?
    private var redraw: Task<Void, Never>?

    init(interval: Duration? = nil, display: @escaping (String) -> Void) {
        self.interval = interval ?? .nanoseconds(1_000_000_000 / max(1, NSScreen.main?.maximumFramesPerSecond ?? 60))
        self.display = display
    }

    func submit(_ text: String) {
        guard !Task.isCancelled else { return }
        pending = text
        if ContinuousClock.now >= next {
            flush()
        } else if redraw == nil {
            redraw = Task { [weak self, next] in
                do { try await Task.sleep(until: next, clock: .continuous) } catch { return }
                self?.flush()
            }
        }
    }

    func flush() {
        let text = pending
        pending = nil
        let task = redraw
        redraw = nil
        if let text, !Task.isCancelled {
            next = .now + interval
            display(text)
        }
        task?.cancel()
    }
}

@MainActor
final class SessionPanelPresenter {
    private let makeContent: () -> NSView
    private var panel: NSPanel?
    private var previousFrontmostApplication: NSRunningApplication?
    private var closing: Task<Void, Never>?

    init(makeContent: @escaping () -> NSView) {
        self.makeContent = makeContent
    }

    static let panelIdentifier = NSUserInterfaceItemIdentifier("perry.session")

    let expansion = NotchExpansion()
    var frame: CGRect? { isVisible ? visibleFrame : nil }
    var isVisible: Bool { panel?.isVisible == true && expansion.contentShown }
    var screen: NSScreen?
    var keyboardInitiated = false
    private var visibleFrame: CGRect?
    private var instant: Bool { keyboardInitiated || NSApp.currentEvent?.type == .keyDown }
    private var reduceMotion: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }

    func show(window: NSRect, visible: NSRect, activate: Bool) {
        let panel = ensurePanel()
        rest(false)
        place(window: window, visible: visible)
        panel.contentView?.layoutSubtreeIfNeeded()
        if activate {
            let ownPID = ProcessInfo.processInfo.processIdentifier
            if let frontmost = NSWorkspace.shared.frontmostApplication,
               frontmost.processIdentifier != ownPID {
                previousFrontmostApplication = frontmost
            }
            NSApp.activate(ignoringOtherApps: true)
            panel.makeKeyAndOrderFront(nil)
        } else {
            panel.orderFrontRegardless()
        }
        expand()
        if expansion.peeking { PerfMark.mark("notch.peek_visible") } else { PerfMark.mark("panel.visible") }
    }

    private func expand() {
        closing?.cancel()
        guard !(expansion.open && expansion.contentShown) else { return }
        if instant {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                expansion.open = true
                expansion.contentShown = true
            }
            return
        }
        withAnimation(reduceMotion ? PerryTheme.Motion.reduced : PerryTheme.Motion.open) { expansion.open = true }
        withAnimation(reduceMotion ? PerryTheme.Motion.reduced : PerryTheme.Motion.contentIn) { expansion.contentShown = true }
    }

    func place(window: NSRect, visible: NSRect) {
        visibleFrame = visible
        guard let panel, panel.frame != window else { return }
        panel.setFrame(window, display: true)
    }

    func focusWithoutActivating() {
        guard let panel, isVisible, !panel.isKeyWindow else { return }
        panel.makeKey()
    }

    func rest(_ rests: Bool) {
        if expansion.isResting != rests { expansion.isResting = rests }
    }

    func warm() {
        ensurePanel().displayIfNeeded()
    }

    func hide(completion: @escaping () -> Void = {}) {
        guard let panel, isVisible else { return completion() }
        if instant {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                expansion.contentShown = false
                expansion.open = false
            }
            panel.orderOut(nil)
            completion()
        } else {
            let expansion = expansion, reduceMotion = reduceMotion
            withAnimation(reduceMotion ? PerryTheme.Motion.reduced : PerryTheme.Motion.contentOut) { expansion.contentShown = false }
            // SwiftUI never reports the end of an animation when the view it was on goes away in the same update, as the last step of setup does.
            closing = Task { [weak panel] in
                try? await Task.sleep(for: .seconds(reduceMotion ? PerryTheme.Motion.reducedTime : PerryTheme.Motion.contentOutTime))
                guard !Task.isCancelled else { return }
                withAnimation(reduceMotion ? PerryTheme.Motion.reduced : PerryTheme.Motion.close) { expansion.open = false }
                try? await Task.sleep(for: .seconds(reduceMotion ? PerryTheme.Motion.reducedTime : PerryTheme.Motion.closeTime))
                guard !Task.isCancelled else { return }
                panel?.orderOut(nil)
                completion()
            }
        }
        let ownPID = ProcessInfo.processInfo.processIdentifier
        if NSApp.isActive,
           NSWorkspace.shared.frontmostApplication?.processIdentifier == ownPID,
           let previous = previousFrontmostApplication,
           previous.processIdentifier != ownPID {
            previous.activate()
        }
        previousFrontmostApplication = nil
    }

    private func ensurePanel() -> NSPanel {
        if let panel { return panel }
        let p = PerryPanel(
            frame: NSRect(x: 0, y: 0, width: PerryTheme.Sizing.panelWidth, height: PerryTheme.Sizing.panelHeight),
            canBecomeKey: true
        )
        p.contentView = makeContent()
        p.identifier = Self.panelIdentifier
        p.isFloatingPanel = true
        p.hidesOnDeactivate = false
        p.isMovable = false
        panel = p
        return p
    }
}

extension AppController {
    func presentPrompt(prefill: String, mode: HomeModel.ComposerMode = .now) {
        let model = subsystems.homeController.homeModel
        model.sidebarSelection = nil
        model.updateNewDraft(prefill)
        model.composerMode = mode
        subsystems.talkSession.cancelClick()
        showPanel()
    }

    func showPanel() {
        showPanel(activate: true)
    }

    func showPeek() {
        showPanel(activate: false, peek: true)
    }

    /// The voice view closes with the notch, so the page behind it doesn't show through on the way out.
    private func removeFinishedVoice() {
        if subsystems.talkSession.clickState == .idle { NotchPresentation.shared.remove(Self.voiceEntryID) }
    }

    func showPanel(activate: Bool, peek: Bool = false) {
        removeFinishedVoice()
        sessionPanel.expansion.peeking = peek
        if !peek { subsystems.homeController.stayOnPage() }
        subsystems.probe.pinInvocationTargetIfNeeded()
        subsystems.homeController.prepareConversation(target: subsystems.probe.presentationTarget())
        subsystems.notchPresence.setConversationVisible(true)
        subsystems.notchStatus.setConversationVisible(true)
        if !sessionPanel.isVisible { sessionPanel.screen = NotchGeometry.screenUnderPointer() }
        let layout = notchLayout()
        sessionPanel.show(window: layout.window, visible: layout.visible, activate: activate)
        subsystems.overlayState.panelScreenFrame = sessionPanel.frame
    }

    private func notchLayout() -> (window: NSRect, visible: NSRect) {
        guard let screen = sessionPanel.screen.flatMap({ NSScreen.screens.contains($0) ? $0 : nil }) ?? NotchGeometry.screenUnderPointer() else { return (.zero, .zero) }
        let presentation = NotchPresentation.shared
        let window = NotchLayout.windowFrame(screen: screen.frame, centerX: NotchGeometry(screen: screen).centerX)
        let expansion = sessionPanel.expansion
        let showsPeek = expansion.peeking && subsystems.homeController.homeModel.onboarding == nil
        let size = NotchLayout.size(NotchLayout.mode(presentation, expansion: expansion, selection: subsystems.homeController.homeModel.sidebarSelection, showsPeek: showsPeek), cameraInset: NotchGeometry(screen: screen).cameraInset, screen: screen.frame.size)
        presentation.frame = NotchLayout.visibleFrame(size, in: window)
        return (window, presentation.frame)
    }

    static let voiceEntryID = UUID()

    func presentConversationVoice(_ state: TalkSession.ClickState) {
        let presentation = NotchPresentation.shared
        switch state {
        case .idle:
            if voiceOpenedNotch, presentation.current?.id == Self.voiceEntryID {
                hidePanel()
                if let unheard = subsystems.talkSession.unheardAnswer { comeBack(to: unheard.threadID, answer: unheard.text) }
            } else {
                presentation.remove(Self.voiceEntryID)
            }
            voiceOpenedNotch = false
        case .requestingPermission:
            break
        case .listening, .thinking, .speaking, .failed:
            guard subsystems.homeController.homeModel.onboarding == nil, !presentation.contains(Self.voiceEntryID) || !sessionPanel.isVisible else { break }
            voiceOpenedNotch = !sessionPanel.isVisible
            presentation.present(
                id: Self.voiceEntryID,
                priority: .voice,
                content: NotchListeningView(voice: subsystems.talkSession),
                onDismiss: { [weak self] in self?.subsystems.talkSession.cancelClick() }
            )
            if !sessionPanel.isVisible { showPanel(activate: false) }
            sessionPanel.focusWithoutActivating()
        }
        guard ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil else { return }
        switch state {
        case .requestingPermission:
            break
        case .listening:
            if SpeechEngineChoice.current == .kokoro, KokoroVoice.isInstalled, VoiceController.speechIsAudible() {
                KokoroHelper.shared.warm()
            }
            subsystems.overlayState.buddyState = .listening
            subsystems.overlayState.voiceState = .listening
            subsystems.overlayState.taskBubbleText = nil
        case .thinking:
            subsystems.overlayState.buddyState = .thinking
            subsystems.overlayState.voiceState = .processing
            subsystems.overlayState.taskBubbleText = "Working on your request"
        case .speaking:
            subsystems.overlayState.buddyState = .idle
            subsystems.overlayState.voiceState = .responding
            subsystems.overlayState.taskBubbleText = "Speaking"
        case .idle:
            subsystems.overlayState.voiceState = .idle
            subsystems.overlayState.buddyState = subsystems.talkSession.answer.isEmpty ? .idle : .success
            subsystems.overlayState.taskBubbleText = subsystems.talkSession.answer.isEmpty ? nil : "Answer ready"
            subsystems.overlayState.expireTaskBubble(after: 2.5)
        case .failed:
            subsystems.overlayState.buddyState = .blocked
            subsystems.overlayState.voiceState = .idle
            subsystems.overlayState.taskBubbleText = nil
            showPanel(activate: false)
        }
    }

    func refreshNotchLayout() {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.sessionPanel.isVisible else { return }
            let layout = self.notchLayout()
            self.sessionPanel.place(window: layout.window, visible: layout.visible)
            self.subsystems.overlayState.panelScreenFrame = self.sessionPanel.frame
        }
    }

    func collapseNotch() {
        NotchPresentation.shared.dismissCurrent()
        cancelNotchConfirmations()
        hidePanel()
    }

    func showWorkspace() {
        NotchPresentation.shared.dismissCurrent()
        cancelNotchConfirmations()
        NotchPresentation.shared.showsInteraction = false
        showPanel()
    }

    func handleScreenLayoutChanged() {
        guard !isUnderMaintenance else { return }
        if sessionPanel.isVisible {
            let layout = notchLayout()
            sessionPanel.place(window: layout.window, visible: layout.visible)
        }
        subsystems.overlayState.panelScreenFrame = sessionPanel.frame
        subsystems.notchPresence.screenLayoutChanged()
        subsystems.notchStatus.repositionIfVisible()
    }

    func warmSessionSurfaces() {
        sessionPanel.warm()
        subsystems.overlayManager.warmRenderPipeline(state: subsystems.overlayState)
    }

    func hidePanel() {
        subsystems.talkSession.cancelClick()
        hideSurfaces()
    }

    func endPeek() {
        hideSurfaces()
    }

    private func hideSurfaces() {
        subsystems.overlayState.panelScreenFrame = nil
        sessionPanel.hide { [weak self] in
            self?.removeFinishedVoice()
            self?.sessionPanel.expansion.peekThread = nil
            self?.subsystems.notchPresence.setConversationVisible(false)
            self?.subsystems.notchStatus.setConversationVisible(false)
            self?.subsystems.homeController.leavePage()
        }
    }

    /// Perry is about to work on the screen, so the chat that asked for it gets out of the way.
    func stepAside(from threadID: UUID) -> Bool {
        let model = subsystems.homeController.homeModel
        guard sessionPanel.isVisible, model.sidebarSelection == .thread(threadID), (model.drafts[threadID] ?? "").isEmpty else { return false }
        hideSurfaces()
        return true
    }

    /// A line fits under the notch. Anything longer, or a failure, needs the chat back.
    func comeBack(to threadID: UUID, answer: String?) {
        guard !sessionPanel.isVisible else { return }
        let line = answer?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let line, line.count <= 140, !line.contains("\n"), !TalkSession.asksForReply(line) else {
            subsystems.homeController.homeModel.sidebarSelection = .thread(threadID)
            return showPanel(activate: false)
        }
        guard !line.isEmpty else { return }
        subsystems.notchStatus.show(line) { [weak self] in
            self?.subsystems.homeController.openHome(selection: .thread(threadID))
        }
    }

    func showBackgroundTasks() {
        let home = subsystems.homeController
        home.openHome(selection: home.homeModel.unfinishedTasks.isEmpty ? .chats : .tasks)
    }
}
