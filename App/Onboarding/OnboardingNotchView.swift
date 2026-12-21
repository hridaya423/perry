import SwiftUI
import PerryOverlay

struct OnboardingNotchView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ObservedObject var director: OnboardingDirector
    @ObservedObject var model: HomeModel

    private var beats: [OnboardingDirector.Beat] { OnboardingDirector.Beat.allCases }

    private var beatIndex: Int {
        director.beat.flatMap { beats.firstIndex(of: $0) } ?? 0
    }

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                if director.beat != .hello {
                    OnboardingProgress(current: beatIndex, count: beats.count)
                        .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: beatIndex)
                }
                HStack {
                    if director.canGoBack {
                        Button { director.goBack() } label: {
                            Label("Back", systemImage: "chevron.left").imageScale(.small)
                        }
                        .buttonStyle(OnboardingLinkStyle())
                        .transition(.opacity)
                    }
                    Spacer()
                    WindowControlButton(systemImage: "xmark", label: "Close") { director.close() }
                }
            }
            .frame(height: 32)
            .padding(.horizontal, 6)

            ZStack {
                HomeOnboardingView(director: director, model: model, brain: model.deps.brain) {
                    model.deps.controller?.openOnboardingSettings()
                }
                .id(director.beat)
                .transition(beatTransition)
            }
            .frame(maxWidth: .infinity, alignment: .top)
            .padding(.horizontal, 24)
        }
        .frame(maxWidth: PerryTheme.Sizing.onboardingContentWidth, alignment: .top)
        .foregroundStyle(PerryTheme.Colors.text)
        .tint(PerryTheme.Colors.accent)
        .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: director.beat)
    }

    private var beatTransition: AnyTransition {
        guard !reduceMotion else { return .identity }
        let lead: CGFloat = director.direction == .forward ? 1 : -1
        return .asymmetric(
            insertion: .opacity.combined(with: .offset(x: 10 * lead)),
            removal: .opacity.combined(with: .offset(x: -6 * lead))
        )
    }
}
