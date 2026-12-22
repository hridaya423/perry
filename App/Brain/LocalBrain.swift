import Foundation
import os
import PerryBrain

enum LocalBrainError: Error, LocalizedError {
    case notInstalled

    var errorDescription: String? {
        "This Mac’s model isn’t downloaded. Download it in Settings > Brain."
    }
}

@MainActor
final class LocalBrain: ObservableObject {
    enum Phase: Equatable {
        case notSetUp
        case downloading(received: Int64, total: Int64)
        case ready
        case failed(String)
    }

    enum Budget: String, CaseIterable {
        case nothing
        case keepMainReady

        static var saved: Budget { Budget(rawValue: PerryPreferences.localMemoryBudget) ?? .nothing }

        var title: String {
            switch self {
            case .nothing: "Unload when idle"
            case .keepMainReady: "Keep it loaded"
            }
        }
    }

    struct IdlePolicy: Equatable {
        let sleepIdleSeconds: Int?
        let exitAfterIdle: Duration?
    }

    static func idlePolicy(_ budget: Budget) -> IdlePolicy {
        switch budget {
        case .nothing: IdlePolicy(sleepIdleSeconds: 300, exitAfterIdle: .seconds(30 * 60))
        case .keepMainReady: IdlePolicy(sleepIdleSeconds: nil, exitAfterIdle: nil)
        }
    }

    @Published private(set) var phase: Phase
    let engine: LocalEngine
    private let installer: LocalEngineInstaller
    private let downloader: ModelDownloader
    private let modelsDirectory: URL
    private var pressureMonitor: MemoryPressureMonitor?

    init(installer: LocalEngineInstaller, modelsDirectory: URL, engine: LocalEngine? = nil, downloader: ModelDownloader = ModelDownloader()) {
        self.installer = installer
        self.engine = engine ?? LocalEngine(binary: installer.binary, directory: installer.directory)
        self.downloader = downloader
        self.modelsDirectory = modelsDirectory
        phase = .notSetUp
        if installed != nil { phase = .ready }
    }

    private var downloaded: ModelRung? {
        let preferred = ModelFit.lineup.filter { $0.id == PerryPreferences.localModel }
        return (preferred + ModelFit.lineup).first { model(for: $0) != nil }
    }

    var installed: ModelRung? { installer.isInstalled ? downloaded : nil }

    func model(for rung: ModelRung) -> LocalEngine.Model? {
        let directory = modelsDirectory.appendingPathComponent(rung.id, isDirectory: true)
        let urls = rung.files.map { directory.appendingPathComponent($0) }
        guard urls.allSatisfy({ FileManager.default.fileExists(atPath: $0.path) }) else { return nil }
        return LocalEngine.Model(weights: urls[0], projector: urls[1])
    }

    func substitute(for rung: ModelRung) -> ModelRung? {
        model(for: rung) == nil ? installed : nil
    }

    func endpoint() async throws -> LocalEngine.Endpoint {
        guard let rung = installed, let model = model(for: rung) else { throw LocalBrainError.notInstalled }
        let policy = Self.idlePolicy(.saved)
        return try await engine.start(lane: .interactive, model: model, sleepIdleSeconds: policy.sleepIdleSeconds, exitAfterIdle: policy.exitAfterIdle)
    }

    var freeDiskBytes: Int64 {
        (try? modelsDirectory.deletingLastPathComponent().resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]))?
            .volumeAvailableCapacityForImportantUsage ?? 0
    }

    func offers(profile: MachineProfile) -> [ModelOffer] {
        ModelFit.offers(profile: profile, freeDiskBytes: freeDiskBytes)
    }

    func chosen(from offers: [ModelOffer]) -> ModelOffer? {
        offers.first { $0.rung.id == PerryPreferences.localModel && $0.blocker == nil } ?? ModelFit.recommended(offers)
    }

    func choose(_ offer: ModelOffer) {
        PerryPreferences.localModel = offer.rung.id
        objectWillChange.send()
    }

    var provider: LocalEngineProvider? {
        guard let rung = installed else { return nil }
        return LocalEngineProvider(rung: rung, engine: engine) { [weak self] in
            guard let self else { throw LocalBrainError.notInstalled }
            return try await self.endpoint()
        }
    }

    var clicker: LocateTarget {
        let grounder = ClickGrounder(endpoint: { [weak self] in
            guard let self else { throw LocalBrainError.notInstalled }
            let endpoint = try await self.endpoint()
            return ClickGrounder.Endpoint(baseURL: endpoint.baseURL, apiKey: endpoint.apiKey)
        })
        return { [weak self] description, screenshot, windowSize, candidates, accepts in
            let locate = { @Sendable in try await grounder.locate(description, screenshot: screenshot, windowSize: windowSize, accepts: accepts, candidates: candidates) }
            guard let engine = await self?.engine else { return try await locate() }
            return try await engine.withUse(locate)
        }
    }

    /// Starts the chosen model for a session the user has begun, so the first grounding or reply finds it running.
    /// It shares any start already in flight and never reloads a server that is up.
    func prewarm() {
        guard engine.endpoint == nil, installed != nil else { return }
        Task { [weak self] in _ = try? await self?.endpoint() }
    }

    func startWatchingMemoryPressure() {
        guard pressureMonitor == nil else { return }
        pressureMonitor = MemoryPressureMonitor { [weak self] level in
            MainActor.assumeIsolated { self?.memoryPressure(level) }
        }
    }

    func memoryPressure(_ level: MemoryPressureMonitor.Level) {
        switch level {
        case .normal:
            engine.pressureRelieved()
        case .warning:
            guard Budget.saved != .keepMainReady else { return }
            engine.memoryPressure(.warning)
        case .critical:
            engine.memoryPressure(.critical)
        }
    }

    /// A model from an earlier Perry, or one that ran on an older engine, needs only the engine.
    func fetchMissingEngine() async {
        guard !installer.isInstalled, let downloaded else { return }
        await setUp(downloaded)
    }

    func setUp(_ rung: ModelRung) async {
        if case .downloading = phase { return }
        do {
            let engineFiles = installer.isInstalled ? [] : [installer.archive]
            let engineSize = engineFiles.reduce(0) { $0 + $1.size }
            phase = .downloading(received: 0, total: engineSize + Int64(rung.downloadGB * 1e9))
            let files = model(for: rung) == nil
                ? try await downloader.files(repo: rung.repo, revision: "main", paths: rung.files) : []
            let total = files.reduce(engineSize) { $0 + $1.size }
            let lastPercent = OSAllocatedUnfairLock(initialState: -1)
            let report = { @Sendable (received: Int64) in
                let percent = total > 0 ? Int(received * 100 / total) : 0
                guard lastPercent.withLock({ last in
                    defer { last = percent }
                    return last != percent
                }) else { return }
                Task { @MainActor [weak self] in
                    guard let self, case .downloading = self.phase else { return }
                    self.phase = .downloading(received: received, total: total)
                }
            }
            for archive in try await downloader.download(engineFiles, to: installer.directory, progress: { received, _ in report(received) }) {
                let installer = installer
                try await Task.detached { try installer.install(from: archive) }.value
            }
            _ = try await downloader.download(files, to: modelsDirectory.appendingPathComponent(rung.id, isDirectory: true)) { received, _ in
                report(engineSize + received)
            }
            phase = .ready
        } catch ModelDownloader.DownloadError.notEnoughSpace(let needed, let available) {
            let format = ByteCountFormatter()
            phase = .failed("This needs \(format.string(fromByteCount: needed)) free and the disk has \(format.string(fromByteCount: available)).")
        } catch {
            phase = .failed("The download stopped. Choose Download to resume.")
        }
    }
}
