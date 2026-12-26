import AppKit
import Combine
import PerryOverlay
import SwiftUI

@MainActor
final class NotchStatusController {
    private var window: PerryPanel?
    private var fadeGeneration = 0
    private var host: NSHostingView<NotchPill>?
    private var isRecording = false
    private var backgroundCount = 0
    private var awaitingApproval = 0
    private var conversationVisible = false
    private var listeningForWake = false
    private var voice: VoiceMode.Status?
    private var voiceObservation: AnyCancellable?
    private var voiceLine: String? { voice?.line ?? (voice?.isOn == true ? "Listening" : nil) }
    private var line: (text: String, open: () -> Void)?
    private var lineExpiry: DispatchWorkItem?

    var onOpenConversation: (() -> Void)?
    var onStopListening: (() -> Void)?

    func update(isRecording: Bool, backgroundCount: Int, awaitingApproval: Int = 0) {
        self.isRecording = isRecording
        self.backgroundCount = max(0, backgroundCount)
        self.awaitingApproval = max(0, awaitingApproval)
        present()
    }

    func setListeningForWake(_ listening: Bool) {
        listeningForWake = listening
        present()
    }

    func follow(_ voice: VoiceMode.Status) {
        self.voice = voice
        voiceObservation = voice.$isOn.combineLatest(voice.$line).dropFirst().removeDuplicates { $0 == $1 }
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.present() }
    }

    /// An answer nobody would see otherwise, up for as long as it takes to read.
    func show(_ text: String, open: @escaping () -> Void) {
        line = (text, open)
        lineExpiry?.cancel()
        let expiry = DispatchWorkItem { [weak self] in
            self?.line = nil
            self?.present()
        }
        lineExpiry = expiry
        DispatchQueue.main.asyncAfter(deadline: .now() + VoiceController.readingTime(text), execute: expiry)
        NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested, userInfo: [.announcement: text])
        present()
    }

    func setConversationVisible(_ visible: Bool) {
        conversationVisible = visible
        if visible { line = nil }
        present()
    }

    func hide() {
        guard let window, window.isVisible else { return }
        fadeGeneration += 1
        let generation = fadeGeneration
        NSAnimationContext.runAnimationGroup({ context in
            context.duration = 0.16
            window.animator().alphaValue = 0
        }, completionHandler: { [weak self, weak window] in
            MainActor.assumeIsolated {
                guard self?.fadeGeneration == generation else { return }
                window?.orderOut(nil)
            }
        })
    }

    func repositionIfVisible() {
        guard window?.isVisible == true else { return }
        present()
    }

    private func openConversation() {
        if let line { line.open() } else { onOpenConversation?() }
    }

    nonisolated static func shouldPresent(isRecording: Bool, backgroundCount: Int, awaitingApproval: Int, listeningForWake: Bool = false) -> Bool {
        listeningForWake || isRecording || backgroundCount > 0 || awaitingApproval > 0
    }

    private func present() {
        guard !conversationVisible else {
            hide()
            return
        }
        guard line != nil || Self.shouldPresent(
            isRecording: isRecording,
            backgroundCount: backgroundCount,
            awaitingApproval: awaitingApproval,
            listeningForWake: listeningForWake || voiceLine != nil
        ), let screen = NSScreen.screens.first(where: { $0.safeAreaInsets.top > 0 }) ?? NSScreen.main else {
            hide()
            return
        }
        let geometry = NotchGeometry(screen: screen), notch = geometry.housing
        // Perry's mark takes the top of a screen without a notch too, once there is something to show.
        let top = notch?.height ?? (PerryPreferences.notchStatusEnabled ? max(24, screen.frame.maxY - screen.visibleFrame.maxY) : 0)
        let content = if let line { NotchPill.Content(line: line.text) } else {
            NotchPill.Content(voice: voiceLine ?? (listeningForWake ? "Listening for “Hey Perry”" : nil), isVoiceOn: voice?.isOn == true,
                              isRecording: isRecording, tasks: backgroundCount, reviews: awaitingApproval)
        }
        let pill = NotchPill(content: content, top: top, minWidth: NotchMarkView.width(over: notch), onOpen: { [weak self] in self?.openConversation() },
                             onStop: { [weak self] in self?.onStopListening?() })
        let panel = window ?? PerryPanel(), host = host ?? NSHostingView(rootView: pill)
        host.rootView = pill
        if self.host == nil {
            host.sizingOptions = [.intrinsicContentSize]
            panel.contentView = host
            self.host = host
        }
        let frame = NotchGeometry.panelFrame(size: host.fittingSize, screenFrame: screen.frame, centerX: geometry.centerX)
        window = panel
        fadeGeneration += 1
        let wasVisible = panel.isVisible
        if panel.frame != frame { panel.setFrame(frame, display: true) }
        if !wasVisible {
            panel.alphaValue = 0
            panel.orderFrontRegardless()
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.18
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            panel.animator().alphaValue = 1
        }
    }
}
