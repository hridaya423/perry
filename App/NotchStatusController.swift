import AppKit
import Combine
import PerryOverlay

@MainActor
final class NotchStatusController {
    private var window: PerryPanel?
    private var fadeGeneration = 0
    private var stack: NSStackView?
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

    private let wakeIcon = NSImageView()
    private let wakeLabel = NSTextField(labelWithString: "")
    private let wakeSeparator = NSTextField(labelWithString: "·")
    private let stopIcon = NSImageView()
    private let dot = NSView()
    private let recordingLabel = NSTextField(labelWithString: "Recording")
    private let separator = NSTextField(labelWithString: "·")
    private let gear = NSImageView()
    private let countLabel = NSTextField(labelWithString: "")
    private let separator2 = NSTextField(labelWithString: "·")
    private let reviewIcon = NSImageView()
    private let reviewLabel = NSTextField(labelWithString: "")
    private let lineLabel = NSTextField(wrappingLabelWithString: "")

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

    @objc private func clicked(_ click: NSClickGestureRecognizer) {
        if !stopIcon.isHidden, stopIcon.bounds.insetBy(dx: -8, dy: -8).contains(click.location(in: stopIcon)) {
            onStopListening?()
        } else {
            openConversation()
        }
    }

    @discardableResult
    private func openConversation() -> Bool {
        if let line {
            line.open()
            return true
        }
        guard let onOpenConversation else { return false }
        onOpenConversation()
        return true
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
        let panel = window ?? Self.makePanel(controller: self)
        guard let stack else {
            hide()
            return
        }
        let recording = line == nil && isRecording
        let tasks = line == nil ? backgroundCount : 0
        let reviews = line == nil ? awaitingApproval : 0
        let waking = line == nil && (listeningForWake || voiceLine != nil)
        lineLabel.isHidden = line == nil
        lineLabel.stringValue = line?.text ?? ""
        wakeIcon.isHidden = !waking
        wakeLabel.isHidden = !waking
        wakeLabel.stringValue = voiceLine ?? "Listening for “Hey Perry”"
        stopIcon.isHidden = !waking || voice?.isOn != true
        wakeIcon.contentTintColor = voiceLine != nil && voice?.isOn != true ? .secondaryLabelColor : NSColor(PerryTheme.Colors.accent)
        wakeSeparator.isHidden = !(waking && (recording || tasks > 0 || reviews > 0))
        dot.isHidden = !recording
        recordingLabel.isHidden = !recording
        separator.isHidden = !(recording && (tasks > 0 || reviews > 0))
        gear.isHidden = tasks == 0
        countLabel.isHidden = tasks == 0
        countLabel.stringValue = tasks == 1 ? "1 task" : "\(tasks) tasks"
        separator2.isHidden = !(reviews > 0 && (recording || tasks > 0))
        reviewIcon.isHidden = reviews == 0
        reviewLabel.isHidden = reviews == 0
        reviewLabel.stringValue = reviews == 1 ? "1 needs review" : "\(reviews) need review"
        var parts: [String] = []
        if let line { parts.append(line.text) }
        if waking { parts.append(voiceLine ?? "Listening for Hey Perry") }
        if recording { parts.append("Recording a demonstration") }
        if tasks > 0 { parts.append("\(tasks) background \(tasks == 1 ? "task" : "tasks")") }
        if reviews > 0 { parts.append("\(reviews) awaiting approval") }
        panel.contentView?.setAccessibilityLabel(parts.joined(separator: ", "))

        stack.edgeInsets = NSEdgeInsets(top: screen.safeAreaInsets.top + 7, left: 16, bottom: 9, right: 16)
        let size = CGSize(width: max(220, stack.fittingSize.width), height: stack.fittingSize.height)
        let frame = NotchGeometry.panelFrame(size: size, screenFrame: screen.frame, centerX: NotchGeometry(screen: screen).centerX)
        panel.contentView?.layer?.cornerRadius = 14
        panel.contentView?.layer?.maskedCorners = [.layerMinXMinYCorner, .layerMaxXMinYCorner]
        window = panel
        fadeGeneration += 1
        let wasVisible = panel.isVisible
        if !wasVisible {
            panel.setFrame(frame, display: true)
            panel.alphaValue = 0
            panel.orderFrontRegardless()
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.18
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            if wasVisible, panel.frame != frame { panel.animator().setFrame(frame, display: true) }
            panel.animator().alphaValue = 1
        }
    }

    private static func makePanel(controller: NotchStatusController) -> PerryPanel {
        let panel = PerryPanel()

        let font = NSFont.systemFont(ofSize: 11, weight: .medium)
        controller.dot.wantsLayer = true
        controller.dot.layer?.backgroundColor = NSColor(PerryTheme.Colors.danger).cgColor
        controller.dot.layer?.cornerRadius = 3.5
        controller.dot.translatesAutoresizingMaskIntoConstraints = false
        controller.dot.widthAnchor.constraint(equalToConstant: 7).isActive = true
        controller.dot.heightAnchor.constraint(equalToConstant: 7).isActive = true
        for label in [controller.wakeLabel, controller.wakeSeparator, controller.recordingLabel, controller.separator, controller.countLabel, controller.separator2, controller.reviewLabel] {
            label.font = font
            label.textColor = .labelColor
        }
        controller.lineLabel.font = .systemFont(ofSize: 13, weight: .medium)
        controller.lineLabel.textColor = .labelColor
        controller.lineLabel.isSelectable = false
        controller.lineLabel.preferredMaxLayoutWidth = 380
        controller.separator.textColor = .secondaryLabelColor
        controller.wakeSeparator.textColor = .secondaryLabelColor
        controller.wakeIcon.image = NSImage(systemSymbolName: "waveform", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 11, weight: .semibold))
        controller.wakeLabel.lineBreakMode = .byTruncatingHead
        controller.wakeLabel.widthAnchor.constraint(lessThanOrEqualToConstant: 300).isActive = true
        controller.stopIcon.image = NSImage(systemSymbolName: "xmark.circle.fill", accessibilityDescription: "Stop listening")?
            .withSymbolConfiguration(.init(pointSize: 12, weight: .medium))
        controller.stopIcon.contentTintColor = .secondaryLabelColor
        controller.stopIcon.toolTip = "Stop listening"
        controller.separator2.textColor = .secondaryLabelColor
        controller.gear.image = NSImage(systemSymbolName: "gearshape", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 11, weight: .semibold))
        controller.gear.contentTintColor = .labelColor
        controller.reviewIcon.image = NSImage(systemSymbolName: "exclamationmark.triangle", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 11, weight: .semibold))
        controller.reviewIcon.contentTintColor = .labelColor

        let stack = NSStackView(views: [
            controller.wakeIcon, controller.wakeLabel, controller.wakeSeparator,
            controller.dot, controller.recordingLabel, controller.separator, controller.gear, controller.countLabel,
            controller.separator2, controller.reviewIcon, controller.reviewLabel, controller.stopIcon, controller.lineLabel
        ])
        stack.orientation = .horizontal
        stack.spacing = 6
        stack.alignment = .centerY
        stack.edgeInsets = NSEdgeInsets(top: 5, left: 10, bottom: 5, right: 10)
        stack.translatesAutoresizingMaskIntoConstraints = false
        controller.stack = stack

        let capsule = NSView()
        capsule.wantsLayer = true
        capsule.layer?.backgroundColor = NSColor.black.cgColor
        capsule.layer?.masksToBounds = true
        capsule.setAccessibilityElement(true)
        capsule.setAccessibilityRole(.button)
        capsule.setAccessibilityCustomActions([
            NSAccessibilityCustomAction(name: "Open conversation") { [weak controller] in
                controller?.openConversation() ?? false
            },
            NSAccessibilityCustomAction(name: "Stop listening") { [weak controller] in
                controller?.onStopListening?()
                return controller?.onStopListening != nil
            }
        ])
        capsule.addGestureRecognizer(NSClickGestureRecognizer(target: controller, action: #selector(NotchStatusController.clicked)))
        capsule.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: capsule.topAnchor),
            stack.bottomAnchor.constraint(equalTo: capsule.bottomAnchor),
            stack.centerXAnchor.constraint(equalTo: capsule.centerXAnchor)
        ])
        panel.contentView = capsule
        return panel
    }
}
