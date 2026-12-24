import AppKit
import PerryOverlay
import SwiftUI

struct WhatsNewView: View {
    let onDone: () -> Void

    private let changes: [(symbol: String, title: String, detail: String)] = [
        ("waveform", "Starts while you’re talking", "Say a few steps in one go. Perry can open the first app before you finish."),
        ("checkmark.circle", "Asking is enough", "Say “send it” and Perry sends it. It still checks before a send, delete or purchase you didn’t ask for."),
        ("macwindow.on.rectangle", "Works in more places", "Perry can click by sight, use several windows and drag files between apps."),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            HStack(spacing: 12) {
                PerryCharacter(mood: .resting, size: 32)
                    .accessibilityHidden(true)
                Text("What’s new in Perry")
                    .headingType()
            }

            VStack(alignment: .leading, spacing: 16) {
                ForEach(changes, id: \.title) { change in
                    HStack(alignment: .top, spacing: 12) {
                        Image(systemName: change.symbol)
                            .font(PerryTheme.Scale.body.weight(.medium))
                            .foregroundStyle(PerryTheme.Colors.accent)
                            .frame(width: 30, height: 30)
                            .background(PerryTheme.Colors.accent.opacity(0.12), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(change.title)
                                .font(PerryTheme.Scale.body.weight(.semibold))
                            Text(change.detail)
                                .font(PerryTheme.Scale.body)
                                .foregroundStyle(PerryTheme.Colors.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            }

            HStack(spacing: 16) {
                Button("Done", action: onDone)
                    .buttonStyle(InkButtonStyle())
                    .controlSize(.small)
                    .keyboardShortcut(.defaultAction)
                Button("Release notes") {
                    guard let url = Bundle.main.url(forResource: "CHANGELOG", withExtension: "md") else { return }
                    NSWorkspace.shared.open(url)
                }
                .buttonStyle(.pressable)
                .font(PerryTheme.Scale.body)
                .foregroundStyle(PerryTheme.Colors.textSecondary)
            }
        }
        .padding(28)
        .frame(maxWidth: 520, alignment: .leading)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}
