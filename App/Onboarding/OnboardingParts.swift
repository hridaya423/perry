import AppKit
import SwiftUI
import PerryOverlay

struct OnboardingBeatLayout<Art: View, Detail: View, Actions: View>: View {
    static var artZone: CGFloat { 56 }

    let title: String?
    var message: String?
    @ViewBuilder var art: Art
    @ViewBuilder var detail: Detail
    @ViewBuilder var actions: Actions

    var body: some View {
        VStack(spacing: 0) {
            if Art.self != EmptyView.self {
                Color.clear
                    .frame(height: Self.artZone)
                    .overlay { art.frame(maxWidth: .infinity) }
            } else {
                Color.clear.frame(height: 12)
            }
            if let title {
                Text(title)
                    .displayType()
                    .foregroundStyle(PerryTheme.Colors.text)
            }
            if let message {
                Text(message)
                    .font(PerryTheme.Scale.input)
                    .lineSpacing(3)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                    .frame(maxWidth: 400)
                    .padding(.top, 6)
                    .fixedSize(horizontal: false, vertical: true)
            }
            detail
                .frame(maxWidth: 420)
                .padding(.top, 10)
            actions
                .padding(.top, 20)
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
    }
}

struct OnboardingPrimaryLabel: View {
    let title: String
    var systemImage: String?

    var body: some View {
        HStack(spacing: 10) {
            if let systemImage { Image(systemName: systemImage).font(PerryTheme.Icon.status) }
            Text(title)
            ReturnHint()
        }
        .lineLimit(1)
        .fixedSize()
        .frame(minWidth: 132)
    }
}

struct OnboardingFooter<Leading: View, Primary: View, Trailing: View>: View {
    @ViewBuilder var leading: Leading
    @ViewBuilder var primary: Primary
    @ViewBuilder var trailing: Trailing

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 2) { leading }
                .frame(width: 128, alignment: .trailing)
            primary
            HStack(spacing: 2) { trailing }
                .frame(width: 128, alignment: .leading)
        }
        .buttonStyle(OnboardingLinkStyle())
        .frame(height: 40)
        .padding(.bottom, 4)
    }
}

struct OnboardingLinkStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        LinkBody(configuration: configuration)
    }

    private struct LinkBody: View {
        let configuration: ButtonStyleConfiguration
        @Environment(\.isFocused) private var isFocused
        @State private var hovering = false

        var body: some View {
            configuration.label
                .font(PerryTheme.Scale.chip)
                .foregroundStyle(hovering ? PerryTheme.Colors.text : PerryTheme.Colors.textSecondary)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .overlay { if isFocused { Capsule().strokeBorder(PerryTheme.Colors.accent, lineWidth: 2) } }
                .contentShape(Rectangle())
                .opacity(configuration.isPressed ? 0.6 : 1)
                .onHover { hovering = $0 }
                .animation(PerryTheme.Motion.snap, value: hovering)
        }
    }
}

struct OnboardingProgress: View {
    let current: Int
    let count: Int

    var body: some View {
        HStack(spacing: 6) {
            ForEach(0..<count, id: \.self) { index in
                Capsule()
                    .fill(index == current ? PerryTheme.Colors.accent : PerryTheme.Colors.text.opacity(index < current ? 0.7 : 0.4))
                    .frame(width: index == current ? 18 : 6, height: 6)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Step \(current + 1) of \(count)")
    }
}

struct OnboardingRow<Leading: View, Trailing: View>: View {
    let title: String
    let detail: String
    var selected = false
    @ViewBuilder var leading: Leading
    @ViewBuilder var trailing: Trailing

    var body: some View {
        HStack(spacing: 12) {
            leading
                .frame(width: 28, height: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(PerryTheme.Scale.rowTitle)
                    .foregroundStyle(PerryTheme.Colors.text)
                Text(detail)
                    .font(PerryTheme.Scale.secondary)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            trailing
        }
        .multilineTextAlignment(.leading)
        .padding(.horizontal, 14)
        .frame(height: 48)
        .background(PerryTheme.Colors.surface.opacity(selected ? 1 : 0.55), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.card, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: PerryTheme.Radius.card, style: .continuous)
                .strokeBorder(selected ? PerryTheme.Colors.accent.opacity(0.7) : PerryTheme.Colors.subtleSeparator, lineWidth: 1)
        }
    }
}

struct RowButtonStyle: ButtonStyle {
    var prominent = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(PerryTheme.Scale.chip)
            .foregroundStyle(prominent ? PerryTheme.Colors.onPrimaryAction : PerryTheme.Colors.text)
            .padding(.horizontal, 14)
            .frame(height: 28)
            .background(prominent ? PerryTheme.Colors.primaryAction : PerryTheme.Colors.veil(0.08), in: Capsule())
            .controlFeedback(Capsule())
            .opacity(configuration.isPressed ? 0.75 : 1)
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
    }
}

struct GrantedMark: View {
    var title = "On"

    var body: some View {
        Label {
            Text(title)
        } icon: {
            StatusMark(.ok)
        }
        .font(PerryTheme.Scale.chip)
        .foregroundStyle(PerryTheme.Colors.success)
    }
}

struct DrawOn: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var progress: CGFloat = 0

    func body(content: Content) -> some View {
        content
            .environment(\.drawProgress, reduceMotion ? 1 : progress)
            .onAppear {
                guard !reduceMotion else { return }
                withAnimation(PerryTheme.Motion.draw) { progress = 1 }
            }
    }
}

extension EnvironmentValues {
    @Entry var drawProgress: CGFloat = 1
}

struct PermissionFigure: View {
    @Environment(\.drawProgress) private var progress
    let lit: Bool

    var body: some View {
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(PerryTheme.Colors.surface)
                .frame(width: 78, height: 46)
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .inset(by: 0.75)
                .trim(from: 0, to: progress)
                .stroke(PerryTheme.Colors.textSecondary, lineWidth: 1.5)
                .frame(width: 78, height: 46)
            line(width: 30).offset(x: 10, y: 11)
            line(width: 20).offset(x: 10, y: 18)
            Capsule()
                .fill(lit ? PerryTheme.Colors.success : PerryTheme.Colors.primaryAction)
                .frame(width: 26, height: 12)
                .offset(x: 42, y: 26)
                .opacity(Double(progress))
            PerryCharacterView(pose: pointingPose, size: 26)
                .position(x: 58 - PerryBodyShape.tip.x * 26, y: 33 - PerryBodyShape.tip.y * 26)
        }
        .frame(width: 92, height: 56, alignment: .topLeading)
        .accessibilityHidden(true)
    }

    private func line(width: CGFloat) -> some View {
        Capsule()
            .fill(PerryTheme.Colors.textTertiary)
            .frame(width: width * progress, height: 3)
    }

    private var pointingPose: PerryCharacterPose {
        var pose = PerryCharacterPose()
        pose.fold = 1
        return pose
    }
}
