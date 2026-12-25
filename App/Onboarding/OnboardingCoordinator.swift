import AppKit
import Combine
import PerryBrain
import PerryCore
import ScreenCaptureKit

@MainActor
final class OnboardingCoordinator {
    private let home: () -> HomeController
    private let showNotch: () -> Void
    private var beatObservation: AnyCancellable?
    private(set) var director: OnboardingDirector?

    init(home: @escaping () -> HomeController, showNotch: @escaping () -> Void) {
        self.home = home
        self.showNotch = showNotch
    }

    nonisolated static var isParked: Bool {
        !PerryPreferences.onboardingCompleted && PerryPreferences.onboardingDismissed
    }

    func runIfNeeded() {
        if !PerryPreferences.onboardingCompleted, !PerryPreferences.onboardingDismissed {
            run(force: false)
        }
    }

    func run(force: Bool) {
        if director != nil && !force { return }
        start(effects: OnboardingDirector.Effects(), resume: !force)
    }

    func noteTalkTurnCompleted() {
        director?.noteTalkTurnCompleted()
    }

    private func start(effects overrides: OnboardingDirector.Effects, resume: Bool = true) {
        director?.stop()
        var effects = overrides
        effects.mark = { PerfMark.mark($0) }
        effects.grant = { [weak self] pane in
            if pane == .microphone {
                if PerryPermissionProbe.checkMicrophone() == .denied {
                    pane.open()
                } else {
                    _ = await DictationController.requestPermission()
                }
            } else {
                self?.home().homeModel.deps.controller?.collapseNotch()
                if await PermissionGuideCoordinator.guide(pane) == .needsRelaunch {
                    GrantMonitor.relaunchSelf()
                    return
                }
                self?.showNotch()
            }
        }
        effects.firstLook = Self.takeFirstPicture
        effects.say = { [weak self] text in
            await self?.home().homeModel.deps.controller?.subsystems.voice.speakAndWait(text)
        }
        effects.saveName = { [weak self] name in
            try? self?.home().homeModel.deps.controller?.memoryFiles?.setProfileField("Name", name)
        }
        effects.dismiss = { [weak self] in self?.tearDown() }
        effects.finish = { [weak self] keepNotchOpen in self?.finish(keepNotchOpen: keepNotchOpen) }
        let director = OnboardingDirector(effects: effects, defaults: .standard)
        self.director = director
        let home = home()
        home.homeModel.onboarding = director
        home.homeModel.sidebarSelection = nil
        beatObservation = director.$beat
            .receive(on: DispatchQueue.main)
            .sink { [weak self, weak director] beat in
                guard let self, let director, self.director === director, let beat else { return }
                self.showNotch()
            }
        director.start(resume: resume)
    }

    /// macOS asks once more when an app takes its first picture of the screen. Here the question makes sense; later it would interrupt a request.
    private static func takeFirstPicture() async {
        guard let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true),
              let display = content.displays.first else { return }
        let settings = SCStreamConfiguration()
        (settings.width, settings.height) = (16, 16)
        _ = try? await SCScreenshotManager.captureImage(contentFilter: SCContentFilter(display: display, excludingWindows: []), configuration: settings)
    }

    private func finish(keepNotchOpen: Bool) {
        let firstCompletion = !PerryPreferences.onboardingCompleted
        PerryPreferences.onboardingCompleted = true
#if !DEBUG
        if firstCompletion, PerryPreferences.openAtLogin { try? LoginItem.setEnabled(true) }
#else
        _ = firstCompletion
#endif
        tearDown(collapse: !keepNotchOpen)
    }

    private func tearDown(collapse: Bool = true) {
        beatObservation = nil
        director = nil
        let home = home()
        home.homeModel.onboarding = nil
        if collapse { home.homeModel.deps.controller?.collapseNotch() }
    }

#if DEBUG
    func runDenied() {
        var effects = OnboardingDirector.Effects()
        effects.permissionProbe = {
            PerryPermissionSnapshot(accessibility: false, screenRecording: .denied, microphone: .denied)
        }
        start(effects: effects)
    }
#endif
}
