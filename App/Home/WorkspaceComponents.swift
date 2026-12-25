import AppKit
import PerryOverlay
import SwiftUI

struct Keycap: View {
    let keys: String

    init(_ keys: String) { self.keys = keys }

    var body: some View {
        Text(keys)
            .font(PerryTheme.Scale.keycap)
            .foregroundStyle(PerryTheme.Colors.text)
            .padding(.horizontal, 6)
            .frame(minWidth: 22, minHeight: 20)
            .background(
                RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous)
                    .fill(PerryTheme.Colors.surface)
                    .shadow(color: .black.opacity(0.5), radius: 0, x: 0, y: 1)
            )
            .overlay(
                RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous)
                    .strokeBorder(PerryTheme.Colors.subtleSeparator, lineWidth: 1)
            )
    }
}

struct WorkspaceComposer: View {
    @Binding var text: String
    var placeholder = "Ask Perry anything"
    var sendLabel = "Send"
    var lineLimit = 6
    var canSend: Bool
    var focusOnAppear: Bool
    @FocusState.Binding var focused: Bool
    var onVoice: (() -> Void)?
    var onExpand: (() -> Void)?
    let send: () -> Void
    @State private var dropTargeted = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var hasText: Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        HStack(alignment: .bottom, spacing: 10) {
            TextField(placeholder, text: $text, prompt: Text(placeholder).foregroundStyle(PerryTheme.Colors.textTertiary), axis: .vertical)
                .textFieldStyle(.plain)
                .font(PerryTheme.Scale.input)
                .lineLimit(1...lineLimit)
                .focused($focused)
                .onKeyPress(keys: [.return]) { press in
                    guard press.modifiers.contains(.shift),
                          let editor = NSApp.keyWindow?.firstResponder as? NSTextView,
                          !editor.hasMarkedText() else { return .ignored }
                    Task { @MainActor [weak editor] in
                        guard let editor, editor.window?.firstResponder === editor else { return }
                        editor.insertText("\n", replacementRange: editor.selectedRange())
                    }
                    return .handled
                }
                .onSubmit { if hasText && canSend { send() } }
                .padding(.vertical, 5)
                .task(id: focusOnAppear) {
                    if focusOnAppear {
                        await Task.yield()
                        if !Task.isCancelled { focused = true }
                    }
                }
            if hasText {
                Button {
                    send()
                    focused = true
                } label: {
                    Image(systemName: "arrow.up")
                        .font(PerryTheme.Icon.status)
                        .foregroundStyle(PerryTheme.Colors.onPrimaryAction)
                        .frame(width: PerryTheme.Icon.hit, height: PerryTheme.Icon.hit)
                        .background(PerryTheme.Colors.primaryAction, in: Circle())
                }
                .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.card))
                .disabled(!canSend)
                .opacity(canSend ? 1 : 0.45)
                .keyboardShortcut(.return, modifiers: .command)
                .accessibilityLabel(sendLabel)
                .help("\(sendLabel) (Return)")
            } else if let onVoice {
                Button(action: onVoice) {
                    Image(systemName: "mic")
                        .font(PerryTheme.Icon.utility)
                        .foregroundStyle(PerryTheme.Colors.icon)
                        .frame(width: PerryTheme.Icon.hit, height: PerryTheme.Icon.hit)
                        .contentShape(Rectangle())
                }
                .buttonStyle(RailRowStyle())
                .accessibilityLabel("Talk to Perry")
                .help(TalkGesture.talk)
            }
            if let onExpand {
                WindowControlButton(systemImage: "arrow.up.left.and.arrow.down.right", label: "Open Perry", action: onExpand)
            }
        }
        .padding(.leading, 16)
        .padding(.trailing, 8)
        .padding(.vertical, 8)
        .background(RoundedRectangle(cornerRadius: PerryTheme.Radius.panel, style: .circular).fill(PerryTheme.Colors.surface))
        .overlay(
            RoundedRectangle(cornerRadius: PerryTheme.Radius.panel, style: .circular)
                .strokeBorder(dropTargeted ? PerryTheme.Colors.accent : focused ? PerryTheme.Colors.accent.opacity(0.75) : PerryTheme.Colors.subtleSeparator, lineWidth: dropTargeted ? 2 : 1)
        )
        .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: focused)
        .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: dropTargeted)
        .dropDestination(for: URL.self) { urls, _ in
            attach(urls)
        } isTargeted: { dropTargeted = $0 }
    }

    private func attach(_ urls: [URL]) -> Bool {
        let paths = urls.filter(\.isFileURL).map { url in
            let path = (url.path as NSString).abbreviatingWithTildeInPath
            return path.contains(" ") ? "\"\(path)\"" : path
        }
        guard !paths.isEmpty else { return false }
        let draft = text.trimmingCharacters(in: .whitespacesAndNewlines)
        text = ([draft] + paths).filter { !$0.isEmpty }.joined(separator: " ") + " "
        focused = true
        return true
    }
}

struct ChipStyle: ButtonStyle {
    var iconOnly = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(PerryTheme.Scale.chip)
            .lineLimit(1)
            .labelStyle(ChipLabelStyle(iconOnly: iconOnly))
            .foregroundStyle(PerryTheme.Colors.textSecondary)
            .padding(.horizontal, 9)
            .padding(.vertical, 5)
            .background(Capsule().fill(PerryTheme.Colors.veil(configuration.isPressed ? 0.1 : 0.05)))
            .overlay(Capsule().strokeBorder(PerryTheme.Colors.subtleSeparator, lineWidth: 1))
            .clipShape(Capsule())
            .controlFeedback(Capsule())
    }
}

private struct ChipLabelStyle: LabelStyle {
    let iconOnly: Bool

    func makeBody(configuration: Configuration) -> some View {
        if iconOnly {
            Label(configuration).labelStyle(.iconOnly)
        } else {
            HStack(spacing: 5) {
                configuration.icon.imageScale(.small)
                configuration.title
            }
        }
    }
}

struct WorkspaceEmptyState: View {
    var face = PerryCharacterPose.Face.asleep
    let title: String
    let message: String
    var actionTitle: String?
    var action: (() -> Void)?

    var body: some View {
        VStack(spacing: 10) {
            PerryCharacter(mood: face == .asleep ? .sleeping : .resting, size: 34)
                .opacity(0.9)
                .padding(.bottom, 4)
                .accessibilityHidden(true)
            Text(title)
                .headingType()
            Text(message)
                .font(PerryTheme.Scale.body)
                .foregroundStyle(PerryTheme.Colors.textSecondary)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 300)
                .fixedSize(horizontal: false, vertical: true)
            if let actionTitle, let action {
                Button(actionTitle, action: action)
                    .buttonStyle(InkButtonStyle())
                    .controlSize(.small)
                    .padding(.top, 8)
            }
        }
        .accessibilityElement(children: .contain)
        .countsTowardPageHeight(80)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// How tall a page wants to be. The notch grows to it and no further. A page that says nothing gets the full height.
struct PageHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value += nextValue() }
}

extension View {
    func countsTowardPageHeight(_ extra: CGFloat = 0) -> some View {
        background(GeometryReader { Color.clear.preference(key: PageHeight.self, value: $0.size.height + extra) })
    }
}
