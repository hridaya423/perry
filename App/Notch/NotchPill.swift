import PerryOverlay
import SwiftUI

/// What the notch says while Perry's panel is closed. It hangs below the camera as part of the same black shape, so nothing it says is hidden.
struct NotchPill: View {
    struct Content: Equatable {
        var line: String?
        /// What is heard, or that Perry is listening.
        var voice: String?
        var isVoiceOn = false
        var isRecording = false
        var tasks = 0
        var reviews = 0

        var said: [String] {
            var parts = [line, voice].compactMap(\.self)
            if isRecording { parts.append("Recording a demonstration") }
            if tasks > 0 { parts.append("\(tasks) background \(tasks == 1 ? "task" : "tasks")") }
            if reviews > 0 { parts.append("\(reviews) awaiting approval") }
            return parts
        }
    }

    static let lineWidth: CGFloat = 300
    /// Always the same, so the pill keeps still while the words change.
    static let voiceWidth: CGFloat = 236
    static let voiceLines = 2

    let content: Content
    /// How tall the notch or the menu bar is.
    let top: CGFloat
    /// At least as wide as the notch with Perry beside it.
    let minWidth: CGFloat
    var onOpen: () -> Void = {}
    var onStop: () -> Void = {}

    var body: some View {
        HStack(alignment: .center, spacing: PerryTheme.Spacing.inline) {
            if let line = content.line {
                Text(line).font(PerryTheme.Scale.chip).frame(maxWidth: Self.lineWidth, alignment: .leading).fixedSize(horizontal: false, vertical: true)
            } else {
                if let voice = content.voice {
                    Image(systemName: "waveform").foregroundStyle(content.isVoiceOn ? PerryTheme.Colors.accent : PerryTheme.Colors.textSecondary)
                    Text(Self.newest(voice)).font(PerryTheme.Scale.chip).lineLimit(Self.voiceLines).multilineTextAlignment(.leading)
                        .frame(width: Self.voiceWidth, alignment: .leading).fixedSize(horizontal: false, vertical: true)
                }
                if content.isRecording {
                    Circle().fill(PerryTheme.Colors.danger).frame(width: PerryTheme.Sizing.statusDot, height: PerryTheme.Sizing.statusDot)
                    Text("Recording")
                }
                if content.tasks > 0 { Label(content.tasks == 1 ? "1 task" : "\(content.tasks) tasks", systemImage: "gearshape") }
                if content.reviews > 0 { Label(content.reviews == 1 ? "1 needs review" : "\(content.reviews) need review", systemImage: "exclamationmark.triangle") }
                if content.isVoiceOn {
                    Button(action: onStop) { Image(systemName: "xmark.circle.fill").foregroundStyle(PerryTheme.Colors.textSecondary).contentShape(.rect.inset(by: -8)) }
                        .buttonStyle(.plain).help("Stop listening")
                }
            }
        }
        .font(PerryTheme.Scale.meta)
        .foregroundStyle(PerryTheme.Colors.text)
        .padding(.horizontal, PerryTheme.Spacing.panelInset + NotchShape.closed.topRadius)
        .padding(.top, top + PerryTheme.Spacing.control)
        .padding(.bottom, PerryTheme.Spacing.section)
        .frame(minWidth: minWidth)
        .background(NotchShape.closed.fill(PerryTheme.Colors.crown))
        .contentShape(NotchShape.closed)
        .onTapGesture(perform: onOpen)
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(content.said.joined(separator: ", "))
        .accessibilityAction(named: "Open conversation", onOpen)
        .accessibilityAction(named: "Stop listening", onStop)
        .environment(\.colorScheme, .dark)
    }

    /// The last words that fit. The ones before them have been read already.
    static func newest(_ text: String) -> String {
        let font = NSFont.systemFont(ofSize: 13, weight: .medium), limit = ceil(font.ascender - font.descender + font.leading) * CGFloat(voiceLines) + 2
        func fits(_ text: String) -> Bool {
            (text as NSString).boundingRect(with: CGSize(width: voiceWidth - 4, height: .infinity), options: [.usesLineFragmentOrigin, .usesFontLeading], attributes: [.font: font]).height <= limit
        }
        guard !fits(text) else { return text }
        var words = text.split(separator: " ").suffix(40)
        while words.count > 1, !fits("… " + words.joined(separator: " ")) { words.removeFirst() }
        return "… " + words.joined(separator: " ")
    }
}
