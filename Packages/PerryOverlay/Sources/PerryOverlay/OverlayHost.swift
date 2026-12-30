import AppKit
import Combine
import SwiftUI

enum PerryOverlaySpace {
    static func besideCursor(_ local: CGPoint) -> CGPoint {
        CGPoint(x: local.x + 20, y: local.y + 24)
    }

    static func characterCenter(pointingAt local: CGPoint, size: CGFloat) -> CGPoint {
        CGPoint(x: local.x - PerryBodyShape.tip.x * size, y: local.y - PerryBodyShape.tip.y * size)
    }

    static func localPoint(_ screenPoint: CGPoint, in screenFrame: CGRect) -> CGPoint {
        CGPoint(
            x: screenPoint.x - screenFrame.origin.x,
            y: (screenFrame.origin.y + screenFrame.height) - screenPoint.y
        )
    }

    static func localRect(_ rect: CGRect, in screenFrame: CGRect) -> CGRect {
        let topLeft = localPoint(CGPoint(x: rect.minX, y: rect.maxY), in: screenFrame)
        return CGRect(x: topLeft.x, y: topLeft.y, width: rect.width, height: rect.height)
    }
}

class OverlayWindow: NSWindow {
    init(screen: NSScreen) {
        super.init(
            contentRect: screen.frame,
            styleMask: .borderless,
            backing: .buffered,
            defer: false
        )

        self.isOpaque = false
        self.backgroundColor = .clear
        PerryWindowChrome.applyChrome(to: self)
        self.level = PerryWindowChrome.cursorOverlay
        self.ignoresMouseEvents = true
        self.isReleasedWhenClosed = false
        self.hasShadow = false

        self.hidesOnDeactivate = false

        self.setFrame(screen.frame, display: true)

        if let screenForWindow = NSScreen.screens.first(where: { $0.frame == screen.frame }) {
            self.setFrameOrigin(screenForWindow.frame.origin)
        }
    }

    override var canBecomeKey: Bool {
        return false
    }

    override var canBecomeMain: Bool {
        return false
    }
}

private final class OverlayHost {
    let window: OverlayWindow
    let boundState: PerryCursorState
    private(set) var hostingView: NSHostingView<PerryOverlaySurface>?
    var hasPresented = false
    private let outline = CAShapeLayer()
    private var target: AnyCancellable?

    init(screen: NSScreen, state: PerryCursorState) {
        self.window = OverlayWindow(screen: screen)
        self.boundState = state
    }

    /// The SwiftUI tree is the expensive part, so it is built only once this display is
    /// actually needed rather than for every connected screen in warmup.
    func attachContent() {
        guard hostingView == nil else { return }
        let rootView = PerryOverlaySurface(screenFrame: window.frame, cursorState: boundState)
        let hostingView = NSHostingView(rootView: rootView)
        hostingView.frame = NSRect(origin: .zero, size: window.frame.size)
        hostingView.autoresizingMask = [.width, .height]
        let canvas = NSView(frame: hostingView.frame)
        canvas.wantsLayer = true
        canvas.addSubview(hostingView)
        window.contentView = canvas
        self.hostingView = hostingView

        outline.isHidden = true
        outline.fillColor = nil
        outline.strokeColor = NSColor(PerryOverlayTheme.Colors.accent).cgColor
        outline.lineWidth = 2
        outline.lineCap = .round
        outline.lineDashPattern = [5, 4]
        outline.shadowColor = NSColor.black.cgColor
        outline.shadowRadius = 1
        outline.shadowOffset = .zero
        outline.shadowOpacity = 0.55
        outline.zPosition = 1
        canvas.layer?.addSublayer(outline)
        target = boundState.tentativeTarget.sink { [weak self] in self?.preview($0) }
    }

    private func preview(_ frame: CGRect?) {
        let shown = frame?.intersects(window.frame) == true
        guard shown || !outline.isHidden else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer {
            CATransaction.commit()
            CATransaction.flush()
        }
        guard shown, let frame else {
            outline.isHidden = true
            return
        }
        outline.contentsScale = window.backingScaleFactor
        outline.frame = window.convertFromScreen(frame).insetBy(dx: -6, dy: -6)
        let rect = outline.bounds.insetBy(dx: 3, dy: 3), r = min(9, rect.height / 2, rect.width / 2)
        outline.path = CGPath(roundedRect: rect, cornerWidth: r, cornerHeight: r, transform: nil)
        outline.isHidden = false
    }
}

public class OverlayWindowManager {
    private var hosts: [ObjectIdentifier: OverlayHost] = [:]
    private var presented: Set<ObjectIdentifier> = []
    private var supervisorState: PerryCursorState?
    private var displayConfigurationObserver: NSObjectProtocol?

    public init() {
        displayConfigurationObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.refreshOverlayWindowsForCurrentScreens()
            }
        }
    }

    deinit {
        if let displayConfigurationObserver {
            NotificationCenter.default.removeObserver(displayConfigurationObserver)
        }
    }

    /// Warms the display the user invoked Perry on. Other displays are prepared when an
    /// overlay actually reaches them, so an idle multi-monitor setup pays for one window
    /// instead of one per screen.
    public func warmRenderPipeline(state: PerryCursorState, on screen: NSScreen? = nil) {
        guard let screen = screen ?? invokingScreen(for: state) else { return }
        _ = host(for: screen, state: state)
    }

    private func invokingScreen(for state: PerryCursorState) -> NSScreen? {
        if let panelFrame = state.panelScreenFrame,
           let screen = NSScreen.screens.first(where: { $0.frame.intersects(panelFrame) }) {
            return screen
        }
        let cursor = NSEvent.mouseLocation
        if let screen = NSScreen.screens.first(where: { $0.frame.contains(cursor) }) {
            return screen
        }
        return NSScreen.main ?? NSScreen.screens.first
    }

    /// The invoking display is presented first so the frame the user is watching is the one
    /// that appears soonest.
    private func invokingFirst(_ screens: [NSScreen], for state: PerryCursorState) -> [NSScreen] {
        guard let invoking = invokingScreen(for: state),
              let index = screens.firstIndex(where: { ObjectIdentifier($0) == ObjectIdentifier(invoking) }),
              index > 0 else { return screens }
        var ordered = screens
        ordered.swapAt(0, index)
        return ordered
    }

    private func host(for screen: NSScreen, state: PerryCursorState) -> OverlayHost {
        let key = ObjectIdentifier(screen)
        if let existing = hosts[key],
           existing.boundState === state,
           existing.window.frame == screen.frame {
            return existing
        }
        hosts[key]?.window.orderOut(nil)
        presented.remove(key)
        let host = OverlayHost(screen: screen, state: state)
        hosts[key] = host
        return host
    }

    /// Brings one display's overlay up. The first presentation commits the surface once so
    /// later state deltas only redraw a warm window.
    private func present(_ host: OverlayHost) {
        host.attachContent()
        // Replaces a fade out that is still running.
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0
            host.window.animator().alphaValue = 1
        }
        guard !host.hasPresented else {
            host.window.orderFrontRegardless()
            return
        }
        host.hasPresented = true
        host.window.alphaValue = 0
        host.window.orderFrontRegardless()
        host.window.displayIfNeeded()
        host.window.orderOut(nil)
        host.window.alphaValue = 1
        host.window.orderFrontRegardless()
    }

    public func showOverlay(onScreens screens: [NSScreen], state: PerryCursorState) {
        let start = CFAbsoluteTimeGetCurrent()
        supervisorState = state
        state.overlayVisible = true

        let wanted = Set(screens.map { ObjectIdentifier($0) })
        for (key, host) in hosts where !wanted.contains(key) {
            host.window.orderOut(nil)
            presented.remove(key)
        }
        for screen in invokingFirst(screens, for: state) {
            present(host(for: screen, state: state))
        }

        presented = wanted
    }

    public func fadeOutAndHideOverlay(duration: TimeInterval = 0.24) {
        let start = CFAbsoluteTimeGetCurrent()
        supervisorState?.overlayVisible = false
        presented.removeAll()
        let windowsToFade = hosts.values.map(\.window)

        NSAnimationContext.runAnimationGroup({ context in
            context.duration = duration
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            for window in windowsToFade {
                window.animator().alphaValue = 0
            }
        }, completionHandler: { [weak self] in
            guard self?.supervisorState?.overlayVisible != true else { return }
            for window in windowsToFade {
                window.orderOut(nil)
                window.alphaValue = 1
            }
        })
    }

    public func isShowingOverlay() -> Bool {
        return supervisorState?.overlayVisible == true
    }

    private func refreshOverlayWindowsForCurrentScreens() {
        let live = Set(NSScreen.screens.map { ObjectIdentifier($0) })
        for (key, host) in hosts where !live.contains(key) {
            host.window.orderOut(nil)
            host.window.contentView = nil
            hosts[key] = nil
            presented.remove(key)
        }
        guard let state = supervisorState, state.overlayVisible else { return }
        showOverlay(onScreens: NSScreen.screens, state: state)
    }
}
