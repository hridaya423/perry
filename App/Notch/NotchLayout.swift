import AppKit

enum NotchLayout {
    enum Mode: Equatable {
        case peek(content: CGFloat?)
        case focused(content: CGFloat?, bar: CGFloat)
        case onboarding(content: CGFloat?)
        case home(content: CGFloat?, returns: Bool)
        case page(content: CGFloat?, returns: Bool)
        case settings
    }

    struct Metrics: Equatable {
        var cameraInset: CGFloat
        var screen: CGSize
        var closed: CGSize

        @MainActor
        init(_ screen: NSScreen?) {
            let geometry = screen.map(NotchGeometry.init)
            cameraInset = geometry?.cameraInset ?? 24
            self.screen = screen?.frame.size ?? .zero
            if let housing = geometry?.housing {
                closed = CGSize(width: housing.width + NotchShape.closed.topRadius * 2, height: housing.height)
            } else {
                closed = geometry?.zone.size ?? CGSize(width: 120, height: 24)
            }
#if DEBUG
            if let inset = ProcessInfo.processInfo.environment["PERRY_LAB_NOTCH_INSET"].flatMap(Double.init) {
                cameraInset = inset
                closed = CGSize(width: 200, height: inset)
            }
#endif
        }
    }

    static let shadowPadding: CGFloat = 48
    static let topInset: CGFloat = 12
    static let bottomInset: CGFloat = 16
    static let contentInset: CGFloat = 18
    static let peekInset: CGFloat = 24
    static let peekWidth: CGFloat = 480
    /// Voice has its own Cancel, so it needs no bar above it.
    @MainActor static func bar(_ priority: NotchPresentation.Priority) -> CGFloat { priority == .voice ? topInset : 30 }
    static let onboardingWidth: CGFloat = 560
    static let homeWidth: CGFloat = 560
    static let returnBar: CGFloat = 28

    @MainActor
    static func mode(_ presentation: NotchPresentation, expansion: NotchExpansion, selection: HomeModel.Selection?, showsPeek: Bool) -> Mode {
        if presentation.showsInteraction, let entry = presentation.current,
           !(showsPeek && entry.priority == .activity) {
            return .focused(content: entry.contentHeight, bar: bar(entry.priority))
        }
        if let height = expansion.onboardingHeight { return .onboarding(content: height) }
        if showsPeek { return .peek(content: expansion.peekHeight) }
        return switch selection {
        case nil: .home(content: expansion.homeHeight, returns: presentation.current != nil)
        case .settings: .settings
        default: .page(content: expansion.pageHeight, returns: presentation.current != nil)
        }
    }

    static func cap(screen: CGSize) -> CGSize {
        CGSize(width: min(800, screen.width - 64), height: min(screen.height * 0.62, 540))
    }

    static func size(_ mode: Mode, cameraInset: CGFloat, screen: CGSize) -> CGSize {
        let cap = cap(screen: screen)
        let width: CGFloat, height: CGFloat
        switch mode {
        case .peek(let content):
            width = peekWidth
            height = content.map { min(max(cameraInset + topInset + $0 + bottomInset, 120), 440) } ?? 320
        case .focused(let content, let bar):
            width = 440
            height = content.map { min(max(cameraInset + bar + $0 + bottomInset, 96), 340) } ?? 340
        case .onboarding(let content):
            width = onboardingWidth
            height = content.map { max(cameraInset + $0 + bottomInset, 120) } ?? 520
        case .home(let content, let returns):
            width = homeWidth
            height = content.map { max(cameraInset + $0 + (returns ? returnBar + bottomInset : 0), 120) } ?? 200
        case .page(let content, let returns):
            width = 620
            height = content.map { min(max(cameraInset + $0 + (returns ? returnBar + bottomInset : 0), 220), 520) } ?? 520
        case .settings:
            width = 780
            height = 520
        }
        return CGSize(width: min(width, cap.width), height: min(height, cap.height))
    }

    static func windowFrame(screen: CGRect, centerX: CGFloat) -> CGRect {
        let cap = cap(screen: screen.size)
        return NotchGeometry.panelFrame(
            size: CGSize(width: cap.width + shadowPadding * 2, height: cap.height + shadowPadding),
            screenFrame: screen,
            centerX: centerX
        )
    }

    static func visibleFrame(_ size: CGSize, in window: CGRect) -> CGRect {
        CGRect(x: window.midX - size.width / 2, y: window.maxY - size.height, width: size.width, height: size.height)
    }
}
