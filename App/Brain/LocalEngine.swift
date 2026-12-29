import AppKit
import Darwin
import Foundation
import PerryBrain

protocol LocalEngineProcess: AnyObject {
    var isRunning: Bool { get }
    var processIdentifier: Int32 { get }
    func terminate()
}

extension Process: LocalEngineProcess {}

@MainActor
final class LocalEngine {
    enum Lane: Equatable, Sendable {
        case interactive
        case deep(useMTP: Bool)
    }

    struct Model: Equatable, Sendable {
        let weights: URL
        let projector: URL?
        var draft: URL? = nil
    }

    struct Endpoint: Equatable, Sendable {
        let baseURL: URL
        let apiKey: String
    }

    enum EngineError: Error, Equatable {
        case unhealthy
        case noFreePort
    }

    typealias Launch = (_ binary: URL, _ arguments: [String]) throws -> any LocalEngineProcess
    typealias Health = @Sendable (_ baseURL: URL) async -> Bool
    typealias Authenticate = @Sendable (_ baseURL: URL, _ apiKey: String) async -> Bool

    enum Pressure: Equatable, Sendable {
        case warning
        case critical
    }

    private struct Starting {
        let id: UUID
        let lane: Lane
        let model: Model
        let task: Task<Endpoint, Error>
    }

    /// A request's place in line at one server: how many were let through to it before.
    struct Turn: Equatable, Sendable {
        let server: String
        let earlier: Int
        var refilled = false
    }

    nonisolated static let contextTokens = 32768

    private let binary: URL
    private let directory: URL
    private let launch: Launch
    private let health: Health
    private let authenticate: Authenticate
    private let healthBudget: Duration
    private let busyWindow: Duration
    private let freePort: () -> Int?
    private var process: (any LocalEngineProcess)?
    private var idleDelay: Duration?
    private var idleExit: Task<Void, Never>?
    private var starting: Starting?
    private var deferredEviction: Task<Void, Never>?
    private var lastUse = ContinuousClock.now
    private var leases = 0
    private var spare: Task<Void, Never>?
    private var promptCache: (system: String, tools: [ToolSpec], loaded: Model, lane: Lane, file: LocalPromptFile)?
    private var sent = 0
    private var slotWork: Task<Bool, Never>?
    private(set) var dropped: String?
    private(set) var endpoint: Endpoint?
    private(set) var lane: Lane?
    private(set) var loaded: Model?
    private var termination: NSObjectProtocol?

    init(
        binary: URL,
        directory: URL,
        launch: @escaping Launch = LocalEngine.launchProcess,
        health: @escaping Health = LocalEngine.checkHealth,
        authenticate: @escaping Authenticate = LocalEngine.checkAuthenticated,
        healthBudget: Duration = .seconds(90),
        busyWindow: Duration = .seconds(30),
        freePort: @escaping () -> Int? = LocalEngine.findFreePort
    ) {
        self.binary = binary
        self.directory = directory
        self.launch = launch
        self.health = health
        self.authenticate = authenticate
        self.healthBudget = healthBudget
        self.busyWindow = busyWindow
        self.freePort = freePort
        termination = NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.stop() }
        }
    }

    static func arguments(lane: Lane, model: Model, port: Int, keyFile: URL, sleepIdleSeconds: Int?) -> [String] {
        var arguments = ["--model", model.weights.path]
        if let projector = model.projector { arguments += ["--mmproj", projector.path] }
        arguments += [
            "--host", "127.0.0.1", "--port", String(port), "--api-key-file", keyFile.path,
            "-ngl", "all", "-fa", "on", "-c", String(contextTokens), "-np", "1",
            "--image-max-tokens", "2048",
            "--cache-ram", "2048", "--ctx-checkpoints", "8", "--checkpoint-min-step", "1024",
        ]
        if let sleepIdleSeconds { arguments += ["--sleep-idle-seconds", String(sleepIdleSeconds)] }
        switch lane {
        case .interactive:
            arguments += [
                "--chat-template-kwargs", #"{"enable_thinking":false}"#,
                "--temp", "0.7", "--top-p", "0.8", "--top-k", "20", "--min-p", "0",
            ]
        case .deep(let useMTP):
            arguments += [
                "--reasoning-effort", "medium", "--reasoning-budget", "4096",
                "--reasoning-budget-message", "I must answer now.", "--reasoning-preserve",
                "--temp", "1.0", "--top-p", "0.95", "--top-k", "20", "--min-p", "0",
            ]
            if useMTP, let draft = model.draft {
                arguments += ["--model-draft", draft.path, "--spec-type", "draft-mtp", "--spec-draft-n-max", "2"]
            }
        }
        return arguments
    }

    func start(lane: Lane, model: Model, sleepIdleSeconds: Int?, exitAfterIdle: Duration?) async throws -> Endpoint {
        while true {
            if let endpoint, self.lane == lane, loaded == model, process?.isRunning == true {
                noteUse(exitAfterIdle: exitAfterIdle)
                return endpoint
            }
            guard let current = starting else { break }
            if current.lane == lane, current.model == model { return try await current.task.value }
            _ = try? await current.task.value
        }
        let id = UUID()
        let task = Task { () throws -> Endpoint in
            defer { if starting?.id == id { starting = nil } }
            return try await boot(lane: lane, model: model, sleepIdleSeconds: sleepIdleSeconds, exitAfterIdle: exitAfterIdle)
        }
        starting = Starting(id: id, lane: lane, model: model, task: task)
        return try await task.value
    }

    private func boot(lane: Lane, model: Model, sleepIdleSeconds: Int?, exitAfterIdle: Duration?) async throws -> Endpoint {
        stop()
        guard let port = freePort() else { throw EngineError.noFreePort }
        let key = Self.randomKey()
        let keyFile = directory.appendingPathComponent("api-key")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try? FileManager.default.removeItem(at: keyFile)
        guard FileManager.default.createFile(atPath: keyFile.path, contents: Data(key.utf8), attributes: [.posixPermissions: 0o600]) else {
            throw CocoaError(.fileWriteUnknown)
        }
        var arguments = Self.arguments(lane: lane, model: model, port: port, keyFile: keyFile, sleepIdleSeconds: sleepIdleSeconds)
        if (try? FileManager.default.createDirectory(at: promptDirectory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])) != nil {
            var unbackedUp = promptDirectory, values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? unbackedUp.setResourceValues(values)
            // A server told to quit while saving can leave part of a file behind.
            try? FileManager.default.removeItem(at: promptDirectory.appendingPathComponent(LocalPromptFile.writing))
            arguments += ["--slot-save-path", promptDirectory.path + "/"]
        }
        let process = try launch(binary, arguments)
        self.process = process
        try? String(process.processIdentifier).write(to: pidFile, atomically: true, encoding: .utf8)
        let baseURL = URL(string: "http://127.0.0.1:\(port)")!
        let deadline = ContinuousClock.now + healthBudget
        var delay = Duration.milliseconds(5)
        while ContinuousClock.now < deadline, process.isRunning {
            if await health(baseURL) {
                guard await ownsServer(baseURL, key: key, process: process) else { break }
                let endpoint = Endpoint(baseURL: baseURL.appendingPathComponent("v1"), apiKey: key)
                self.endpoint = endpoint
                sent = 0
                self.lane = lane
                loaded = model
                noteUse(exitAfterIdle: exitAfterIdle)
                return endpoint
            }
            try await Task.sleep(for: delay)
            delay = min(delay * 2, .milliseconds(50))
        }
        stop()
        throw EngineError.unhealthy
    }

    /// A ready server must also accept the per-boot key, so a foreign process that grabbed the port is never trusted.
    private func ownsServer(_ baseURL: URL, key: String, process: any LocalEngineProcess) async -> Bool {
        for attempt in 0..<3 {
            guard process.isRunning else { return false }
            if await authenticate(baseURL, key) { return true }
            if attempt < 2 { try? await Task.sleep(for: .milliseconds(30)) }
        }
        return false
    }

    func noteUse(exitAfterIdle: Duration?) {
        lastUse = .now
        idleDelay = exitAfterIdle
        idleExit?.cancel()
        guard leases == 0, let exitAfterIdle else { return }
        idleExit = Task { [weak self] in
            try? await Task.sleep(for: exitAfterIdle)
            guard !Task.isCancelled else { return }
            self?.stop()
        }
    }

    /// Holds the server against a warning-level eviction while `body` runs, however long it takes.
    func withUse<T: Sendable>(_ body: @Sendable () async throws -> T) async rethrows -> T {
        leases += 1
        idleExit?.cancel()
        lastUse = .now
        defer {
            leases -= 1
            if leases == 0 { noteUse(exitAfterIdle: idleDelay) }
        }
        return try await body()
    }

    /// Runs work that only saves time later, unless the server is in use. Critical pressure cancels it, because llama-server
    /// told to quit keeps its weights until a request it is still reading is answered or hung up on.
    func useIfFree(_ body: @escaping @Sendable () async -> Void) async {
        guard leases == 0, spare == nil else { return }
        let task = Task { await withUse(body) }
        spare = task
        await task.value
        spare = nil
    }

    /// Every request takes a turn before it is sent. It waits while the slot is being saved or restored.
    /// `refill` runs before anyone else gets a turn, so that of two requests arriving together the first fills the slot for both.
    func takeTurn(at server: Endpoint, refill: (@Sendable (_ isNew: Bool) async -> Bool)? = nil) async -> Turn {
        while let slotWork { _ = await slotWork.value }
        var turn = Turn(server: server.apiKey, earlier: sent)
        sent += 1
        if let refill {
            let isNew = turn.earlier == 0
            turn.refilled = await holdSlot(turn) { await refill(isNew) }
        }
        return turn
    }

    /// Stops a server that could not take its saved slot back, as it may be dead. False if it was already stopped on purpose.
    func drop(_ server: Endpoint) -> Bool {
        guard endpoint?.apiKey == server.apiKey else { return false }
        dropped = server.apiKey
        stop()
        return true
    }

    /// Saves or restores the slot, only if no request has been let through since `turn`, and holds back later ones meanwhile.
    /// So what a new server saves is exactly what it was first sent.
    func holdSlot(_ turn: Turn, _ work: @escaping @Sendable () async -> Bool) async -> Bool {
        guard slotWork == nil, endpoint?.apiKey == turn.server, sent == turn.earlier + 1 else { return false }
        let task = Task {
            defer { slotWork = nil }
            return await work()
        }
        slotWork = task
        return await withTaskCancellationHandler { await task.value } onCancel: { task.cancel() }
    }

    /// Where the running server's copy of these instructions would be. Anything that changes what llama-server would write changes the name.
    func promptFile(system: String, tools: [ToolSpec]) -> LocalPromptFile? {
        guard let loaded, let lane else { return nil }
        if let promptCache, promptCache.loaded == loaded, promptCache.lane == lane,
           promptCache.system == system, promptCache.tools == tools {
            return promptCache.file
        }
        let arguments = Self.arguments(lane: lane, model: loaded, port: 0, keyFile: directory, sleepIdleSeconds: nil)
        let files = [binary, loaded.weights, loaded.projector, loaded.draft].compactMap { $0 }.map { file in
            let found = try? FileManager.default.attributesOfItem(atPath: file.path)
            return "\(file.path) \(found?[.size] ?? 0) \(found?[.modificationDate] ?? 0)"
        }
        var parts = (files + arguments + [ProcessInfo.processInfo.operatingSystemVersionString, system]).map { Data($0.utf8) }
        for tool in tools {
            parts += [Data(tool.name.utf8), Data(tool.description.utf8), (try? tool.inputSchema.data()) ?? Data()]
        }
        let file = LocalPromptFile(directory: promptDirectory, parts: parts)
        promptCache = (system, tools, loaded, lane, file)
        return file
    }

    private var promptDirectory: URL { directory.appendingPathComponent("prompts", isDirectory: true) }

    /// Critical pressure frees the weights now. A warning waits for the server to go quiet, so a running request is never cut off.
    func memoryPressure(_ pressure: Pressure = .critical) {
        switch pressure {
        case .critical:
            spare?.cancel()
            stop()
        case .warning:
            guard process != nil || starting != nil else { return }
            evictWhenQuiet()
        }
    }

    func pressureRelieved() {
        deferredEviction?.cancel()
        deferredEviction = nil
    }

    private func quietRemaining() -> Duration {
        if starting != nil || leases > 0 { return .milliseconds(250) }
        return max(.zero, busyWindow - (ContinuousClock.now - lastUse))
    }

    private func evictWhenQuiet() {
        deferredEviction?.cancel()
        deferredEviction = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                let wait = self.quietRemaining()
                if wait <= .zero {
                    self.deferredEviction = nil
                    self.stop()
                    return
                }
                try? await Task.sleep(for: wait)
            }
        }
    }

    func stop() {
        idleDelay = nil
        idleExit?.cancel()
        idleExit = nil
        deferredEviction?.cancel()
        deferredEviction = nil
        promptCache = nil
        loaded = nil
        if process?.isRunning == true { process?.terminate() }
        if process == nil { reapStale() }
        process = nil
        endpoint = nil
        lane = nil
        try? FileManager.default.removeItem(at: directory.appendingPathComponent("api-key"))
        try? FileManager.default.removeItem(at: pidFile)
    }

    private var pidFile: URL { directory.appendingPathComponent("server.pid") }

    private func reapStale() {
        defer { try? FileManager.default.removeItem(at: pidFile) }
        guard let text = try? String(contentsOf: pidFile, encoding: .utf8), let pid = Int32(text), pid > 0 else { return }
        var path = [CChar](repeating: 0, count: 4096)
        guard proc_pidpath(pid, &path, UInt32(path.count)) > 0,
              String(cString: path).caseInsensitiveCompare(binary.path) == .orderedSame else { return }
        kill(pid, SIGKILL)
    }

    private static func randomKey() -> String {
        var bytes = [UInt8](repeating: 0, count: 32)
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    nonisolated static func launchProcess(binary: URL, arguments: [String]) throws -> any LocalEngineProcess {
        let process = Process()
        process.executableURL = binary
        process.arguments = arguments
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        return process
    }

    nonisolated static let checkAuthenticated: Authenticate = { baseURL, key in
        var request = URLRequest(url: baseURL.appendingPathComponent("v1/models"))
        request.timeoutInterval = 2
        request.cachePolicy = .reloadIgnoringLocalCacheData
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        guard let (_, response) = try? await URLSession.shared.data(for: request) else { return false }
        return (response as? HTTPURLResponse)?.statusCode == 200
    }

    nonisolated static let checkHealth: Health = { baseURL in
        var request = URLRequest(url: baseURL.appendingPathComponent("health"))
        request.timeoutInterval = 1
        guard let (_, response) = try? await URLSession.shared.data(for: request) else { return false }
        return (response as? HTTPURLResponse)?.statusCode == 200
    }

    nonisolated static func findFreePort() -> Int? {
        let socket = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard socket >= 0 else { return nil }
        defer { close(socket) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        address.sin_port = 0
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let bound = withUnsafeMutablePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(socket, $0, length) == 0 && getsockname(socket, $0, &length) == 0
            }
        }
        return bound ? Int(UInt16(bigEndian: address.sin_port)) : nil
    }
}
