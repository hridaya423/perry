import AppKit
import Combine
import Foundation
import Network
import PerryBrain

@MainActor
final class PerrySchedulerController {
    private let store: PerryStore
    private let coordinator: AgentCoordinator
    private let isBusy: @MainActor () -> Bool
    var onPerrysChanged: (@MainActor ([Perry]) -> Void)?

    private var timer: Timer?
    private var observations = Set<AnyCancellable>()
    private var tickPending = false
    private var tickTask: Task<Void, Never>?
    private var runs: [UUID: Task<Void, Never>] = [:]
    private var networkMonitor = NWPathMonitor()
    private var hasNetwork = true
    private let isAwake: @MainActor () -> Bool

    init(
        store: PerryStore,
        coordinator: AgentCoordinator,
        isBusy: @escaping @MainActor () -> Bool,
        isAwake: @escaping @MainActor () -> Bool = { PerrySchedulerController.sessionIsUnlocked }
    ) {
        self.store = store
        self.coordinator = coordinator
        self.isBusy = isBusy
        self.isAwake = isAwake
    }

    func start() {
        guard observations.isEmpty else { return }
        let center = NotificationCenter.default
        for updates in [
            center.publisher(for: PerryStore.changed, object: store),
            center.publisher(for: .NSSystemClockDidChange),
            center.publisher(for: .NSSystemTimeZoneDidChange),
            NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.didWakeNotification)
        ] {
            updates.sink { [weak self] _ in
                Task { @MainActor in self?.requestTick() }
            }.store(in: &observations)
        }
        networkMonitor = NWPathMonitor()
        networkMonitor.pathUpdateHandler = { [weak self] path in
            Task { @MainActor [weak self] in
                guard let self else { return }
                let wasOnline = self.hasNetwork
                self.hasNetwork = path.status == .satisfied
                if !wasOnline && self.hasNetwork { self.requestTick() }
            }
        }
        networkMonitor.start(queue: .global(qos: .utility))
        requestTick()
    }

    func stop() {
        observations.removeAll()
        tickPending = false
        timer?.invalidate()
        timer = nil
        networkMonitor.cancel()
        tickTask?.cancel()
        for task in runs.values { task.cancel() }
    }

    func joinAll() async {
        await tickTask?.value
        for task in runs.values { await task.value }
    }

    private func requestTick() {
        guard !observations.isEmpty else { return }
        if tickTask != nil {
            tickPending = true
            return
        }
        tickTask = Task {
            repeat {
                tickPending = false
                await tick(now: Date(), awake: isAwake(), network: hasNetwork)
            } while tickPending && !Task.isCancelled
            tickTask = nil
        }
    }

    private static var sessionIsUnlocked: Bool {
        guard let session = CGSessionCopyCurrentDictionary() as? [String: Any] else { return true }
        return (session["CGSSessionScreenIsLocked"] as? Bool) != true
    }

    func tick(now: Date, awake: Bool, network: Bool) async {
        let perrys = await store.list()
        guard !Task.isCancelled, !observations.isEmpty else { return }
        timer?.invalidate()
        timer = nil
        let next = perrys.compactMap { perry -> Date? in
            guard let schedule = perry.schedule,
                  let due = RoutineDecisions.nextRun(schedule, now: now) else { return nil }
            return due <= now ? now.addingTimeInterval(60) : due
        }.min()
        if let next {
            let timer = Timer(fire: next, interval: 0, repeats: false) { [weak self] _ in
                Task { @MainActor in self?.requestTick() }
            }
            self.timer = timer
            RunLoop.main.add(timer, forMode: .common)
        }
        onPerrysChanged?(perrys)
        for perry in perrys {
            guard let schedule = perry.schedule,
                  RoutineDecisions.shouldRun(schedule, now: now, isAwake: awake, hasNetwork: network),
                  !isBusy(),
                  runs[perry.id] == nil,
                  let threadID = UUID(uuidString: perry.threadID)
            else { continue }
            runs[perry.id] = Task {
                defer { runs[perry.id] = nil }
                let result = await coordinator.runToEnd(
                    threadID: threadID,
                    goal: perry.job,
                    kind: .unattended(perryID: perry.id.uuidString)
                )
                try? await store.recordRun(of: perry, succeeded: result.finish == .completed, ranAt: Date())
            }
        }
    }
}
