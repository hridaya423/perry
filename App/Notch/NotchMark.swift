import AppKit
import PerryOverlay
import SwiftUI

enum NotchMarkMood: Equatable, CaseIterable {
    case resting, listening, working, needsYou, asleep

    init(_ mood: PerryMood) {
        switch mood {
        case .listening: self = .listening
        case .thinking, .speaking, .working: self = .working
        case .needsYou: self = .needsYou
        case .sleeping: self = .asleep
        case .resting, .celebrating: self = .resting
        }
    }

    var isActive: Bool { self == .listening || self == .working || self == .needsYou }
}

struct WingbeatScheduler {
    struct Beat: Equatable {
        var delay: TimeInterval
        var double: Bool
    }

    static let beatRange: ClosedRange<TimeInterval> = 3.2...7.5
    static let glanceRange: ClosedRange<TimeInterval> = 8...20
    static let workingGlanceRange: ClosedRange<TimeInterval> = 2.5...4
    static let doubleBeatChance = 0.15

    var paused = false

    func nextBeat<R: RandomNumberGenerator>(mood: NotchMarkMood, using rng: inout R) -> Beat? {
        guard !paused, mood != .needsYou, mood != .asleep else { return nil }
        return Beat(delay: .random(in: Self.beatRange, using: &rng),
                     double: Double.random(in: 0..<1, using: &rng) < Self.doubleBeatChance)
    }

    func nextGlance<R: RandomNumberGenerator>(mood: NotchMarkMood, using rng: inout R) -> TimeInterval? {
        guard !paused, mood != .needsYou, mood != .asleep else { return nil }
        return .random(in: mood == .working ? Self.workingGlanceRange : Self.glanceRange, using: &rng)
    }
}

@MainActor
final class NotchMarkModel: ObservableObject {
    @Published private(set) var mood: NotchMarkMood = .resting
    @Published private(set) var wingbeat: CGFloat = 1
    @Published private(set) var look: CGSize = .zero
    @Published private(set) var swollen = false

    private var source: NotchMarkMood = .resting
    private var scheduler = WingbeatScheduler()
    private var rng = SystemRandomNumberGenerator()
    private var beatTimer: Timer?
    private var glanceTimer: Timer?
    private var sleepTimer: Timer?
    private var observers: [(NotificationCenter, any NSObjectProtocol)] = []
    private var screensAsleep = false
    private var locked = false

    func start() {
        guard observers.isEmpty else { return }
        let workspace = NSWorkspace.shared.notificationCenter
        let distributed = DistributedNotificationCenter.default()
        observe(workspace, NSWorkspace.screensDidSleepNotification) { $0.screensAsleep = true }
        observe(workspace, NSWorkspace.screensDidWakeNotification) { $0.screensAsleep = false }
        observe(workspace, NSWorkspace.accessibilityDisplayOptionsDidChangeNotification) { _ in }
        observe(distributed, Notification.Name("com.apple.screenIsLocked")) { $0.locked = true }
        observe(distributed, Notification.Name("com.apple.screenIsUnlocked")) { $0.locked = false }
        observe(.default, .NSProcessInfoPowerStateDidChange) { _ in }
        reschedule()
    }

    func stop() {
        for (center, observer) in observers { center.removeObserver(observer) }
        observers = []
        [beatTimer, glanceTimer, sleepTimer].forEach { $0?.invalidate() }
        beatTimer = nil
        glanceTimer = nil
        sleepTimer = nil
    }

    func setMood(_ mood: NotchMarkMood) {
        guard mood != source else { return }
        source = mood
        wake()
    }

    func hover(_ inside: Bool) {
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        withAnimation(reduced ? nil : inside ? .spring(response: 0.30, dampingFraction: 0.72) : .spring(response: 0.26, dampingFraction: 0.95)) {
            swollen = inside
            look = inside && !reduced ? CGSize(width: -2, height: 1) : .zero
        }
        if inside { wake() }
    }

    private func wake() {
        if mood != source {
            withAnimation(.easeInOut(duration: 0.2)) { mood = source }
        }
        reschedule()
    }

    private func observe(_ center: NotificationCenter, _ name: Notification.Name, _ change: @escaping @MainActor (NotchMarkModel) -> Void) {
        let token = center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                change(self)
                self.reschedule()
            }
        }
        observers.append((center, token))
    }

    private func reschedule() {
        scheduler.paused = screensAsleep || locked || ProcessInfo.processInfo.isLowPowerModeEnabled
            || NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        beatTimer?.invalidate()
        glanceTimer?.invalidate()
        sleepTimer?.invalidate()
        beatTimer = nil
        glanceTimer = nil
        sleepTimer = nil
        if let beat = scheduler.nextBeat(mood: mood, using: &rng) {
            beatTimer = oneShot(beat.delay) { $0.beat(twice: beat.double) }
        }
        if let glance = scheduler.nextGlance(mood: mood, using: &rng) {
            glanceTimer = oneShot(glance) { $0.glance() }
        }
        if mood == .resting, !scheduler.paused {
            sleepTimer = oneShot(PerryCharacterRig.sleepAfter) { model in
                withAnimation(.easeInOut(duration: 0.4)) { model.mood = .asleep }
                model.reschedule()
            }
        }
    }

    private func oneShot(_ delay: TimeInterval, _ action: @escaping @MainActor (NotchMarkModel) -> Void) -> Timer {
        let timer = Timer(timeInterval: delay, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                action(self)
            }
        }
        timer.tolerance = 1
        RunLoop.main.add(timer, forMode: .common)
        return timer
    }

    private func beat(twice: Bool) {
        withAnimation(.easeInOut(duration: 0.11)) { wingbeat = 0 } completion: {
            withAnimation(.easeInOut(duration: 0.11)) { self.wingbeat = 1 } completion: {
                guard twice else { return self.reschedule() }
                self.beatTimer = self.oneShot(0.03) { $0.beat(twice: false) }
            }
        }
    }

    private func glance() {
        let side: CGFloat = Bool.random(using: &rng) ? 2 : -2
        withAnimation(.easeInOut(duration: 0.22)) { look = CGSize(width: side, height: 1) } completion: {
            self.glanceTimer = self.oneShot(0.9) { model in
                withAnimation(.easeInOut(duration: 0.22)) { model.look = .zero }
                model.reschedule()
            }
        }
    }
}

struct NotchMarkView: View {
    static let wing: CGFloat = 38
    static let padding: CGFloat = 10

    static func width(over notch: CGSize?) -> CGFloat { (notch?.width ?? 150) + 4 + wing * 2 + NotchShape.closed.topRadius * 2 }

    @ObservedObject var model: NotchMarkModel
    let notch: CGSize?
    let height: CGFloat
    private var active: Bool { model.mood.isActive }

    private var bodyWidth: CGFloat {
        guard let notch else { return 150 }
        return notch.width + 4 + Self.wing + (active ? Self.wing : 0)
    }

    private var bodyOffset: CGFloat {
        notch == nil || active ? 0 : Self.wing / 2
    }

    var body: some View {
        ZStack(alignment: .top) {
            if notch != nil || active {
                ZStack {
                    NotchShape.closed.fill(PerryTheme.Colors.crown)
                        .shadow(color: .black.opacity(model.swollen ? 0.3 : 0), radius: 6)
                    HStack(spacing: 0) {
                        Color.clear.frame(width: Self.wing)
                        Spacer(minLength: 0)
                        mark.frame(width: Self.wing)
                    }
                    .padding(.horizontal, NotchShape.closed.topRadius)
                }
                .frame(width: bodyWidth + NotchShape.closed.topRadius * 2 + (model.swollen ? 6 : 0),
                       height: height + (model.swollen ? 4 : 0))
                .offset(x: bodyOffset)
                .transition(.opacity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .animation(.spring(response: 0.30, dampingFraction: 0.82), value: active)
        .accessibilityHidden(true)
    }

    private var mark: some View {
        let mood = model.mood
        let face: PerryCharacterPose.Face = switch mood {
        case .listening: .wide
        case .needsYou: .worried
        case .asleep: .asleep
        case .working: .focused
        case .resting: .open
        }
        let fill = switch mood {
        case .listening, .working: PerryTheme.Colors.accent
        case .needsYou: PerryTheme.Colors.caution
        case .asleep: PerryCharacterView.tint.opacity(0.5)
        case .resting: PerryCharacterView.tint
        }
        return PerryBodyShape(face: face, wingbeat: model.wingbeat)
            .fill(fill, style: FillStyle(eoFill: true))
            .frame(width: 21, height: 21)
            .scaleEffect(model.swollen ? 1.12 : 1)
            .offset(model.look)
            .frame(height: height)
    }
}
