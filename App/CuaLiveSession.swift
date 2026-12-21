import Darwin
import Foundation
import PerryBrain

struct CuaLiveHandshake: Sendable, Equatable {
    let version: String
    let hasComputerTool: Bool
    let computerSchemaIsCurrent: Bool
}

enum CuaLiveChannelError: Error, Equatable {
    case timedOut
    case closed
}

protocol CuaLiveChannel: Sendable {
    func initialize() async throws -> CuaLiveHandshake
    func computer(_ arguments: JSONValue, timeout: Duration) async throws -> JSONValue
    func signalStop() async
    func terminate() async throws
}

actor CuaLiveProcessChannel: CuaLiveChannel {
    private static let handshakeTimeout = Duration.seconds(8)

    private let process: Process
    private let rpc: JSONRPCConnection
    private let input: FileHandle
    private let output: FileHandle
    private let manifestURL: URL
    private var finished = false

    init(process: Process, rpc: JSONRPCConnection, input: FileHandle, output: FileHandle, manifestURL: URL) {
        self.process = process
        self.rpc = rpc
        self.input = input
        self.output = output
        self.manifestURL = manifestURL
    }

    static func environment(configuration: CuaDriverConfiguration, manifestURL: URL) -> [String: String] {
        var scoped = configuration
        scoped.capabilityManifestURL = manifestURL
        var environment = CuaDriverClient.embeddedEnvironment(configuration: scoped)
        environment["CUA_DRIVER_WINDOW_CHANGE_TIMEOUT_MS"] = nil
        return environment
    }

    static func arguments(processID: Int32) -> [String] {
        ["mcp", "--direct", "--pid", String(processID)]
    }

    static func launch(
        configuration: CuaDriverConfiguration,
        processID: Int32,
        manifestURL: URL
    ) async throws -> CuaLiveProcessChannel {
        try await launch(
            configuration: configuration,
            processID: processID,
            manifestURL: manifestURL,
            environment: environment(configuration: configuration, manifestURL: manifestURL)
        )
    }

    private static func launch(
        configuration: CuaDriverConfiguration,
        processID: Int32,
        manifestURL: URL,
        environment: [String: String]
    ) async throws -> CuaLiveProcessChannel {
        let process = Process()
        let inputPipe = Pipe()
        let outputPipe = Pipe()
        process.executableURL = configuration.executableURL
        process.arguments = arguments(processID: processID)
        process.environment = environment
        process.standardInput = inputPipe
        process.standardOutput = outputPipe
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
        } catch {
            try? FileManager.default.removeItem(at: manifestURL)
            throw ScreenLiveError.unavailable("the driver didn’t start")
        }
        let rpc = JSONRPCConnection(
            readHandle: outputPipe.fileHandleForReading,
            writeHandle: inputPipe.fileHandleForWriting,
            stampsVersion: true
        )
        await rpc.start()
        return CuaLiveProcessChannel(
            process: process,
            rpc: rpc,
            input: inputPipe.fileHandleForWriting,
            output: outputPipe.fileHandleForReading,
            manifestURL: manifestURL
        )
    }

    func initialize() async throws -> CuaLiveHandshake {
        let initialized = try await request("initialize", params: .object([
            "protocolVersion": .string("2025-06-18"),
            "capabilities": .object([:]),
            "clientInfo": .object(["name": .string("Perry"), "version": .string("1.0")]),
        ]), timeout: Self.handshakeTimeout)
        try await rpc.notify("notifications/initialized")
        let version = initialized["serverInfo"]?["version"]?.stringValue ?? ""
        let schemaKey = CuaLiveCapabilityCache.schemaKey(executable: process.executableURL, version: version)
        if CuaLiveCapabilityCache.isSchemaVerified(schemaKey) {
            return CuaLiveHandshake(version: version, hasComputerTool: true, computerSchemaIsCurrent: true)
        }
        let list = try await request("tools/list", params: .object([:]), timeout: Self.handshakeTimeout)
        let computer = list["tools"]?.arrayValue?.first { $0["name"]?.stringValue == "computer" }
        let properties = computer?["inputSchema"]?["properties"]?.objectValue ?? [:]
        let handshake = CuaLiveHandshake(
            version: version,
            hasComputerTool: computer != nil,
            computerSchemaIsCurrent: ["view", "actions", "stop"].allSatisfy { properties[$0] != nil }
        )
        if handshake.hasComputerTool, handshake.computerSchemaIsCurrent {
            CuaLiveCapabilityCache.markSchemaVerified(schemaKey)
        }
        return handshake
    }

    func computer(_ arguments: JSONValue, timeout: Duration) async throws -> JSONValue {
        try await request(
            "tools/call",
            params: .object(["name": .string("computer"), "arguments": arguments]),
            timeout: timeout
        )
    }

    func signalStop() async {
        try? await rpc.sendFinalRequest("tools/call", params: .object([
            "name": .string("computer"),
            "arguments": .object(["stop": .bool(true)]),
        ]))
    }

    func terminate() async throws {
        guard !finished else { return }
        finished = true
        let started = ContinuousClock.now
        await rpc.close()
        input.closeFile()
        output.closeFile()
        defer { try? FileManager.default.removeItem(at: manifestURL) }
        guard process.isRunning else { return }
        let pid = process.processIdentifier
        kill(pid, SIGTERM)
        // Detached so a Stop that arrives from a cancelled task still escalates to SIGKILL.
        let exited = await Task<Bool, Never>.detached { [self] in
            if await waitForExit(until: started.advanced(by: .milliseconds(200))) { return true }
            kill(pid, SIGKILL)
            return await waitForExit(until: started.advanced(by: .milliseconds(490)))
        }.value
        guard exited else { throw ScreenDriverError.terminationUnconfirmed }
    }

    private func waitForExit(until deadline: ContinuousClock.Instant) async -> Bool {
        while process.isRunning {
            guard ContinuousClock.now < deadline else { return false }
            try? await Task.sleep(until: min(deadline, ContinuousClock.now.advanced(by: .milliseconds(5))), clock: .continuous)
        }
        return true
    }

    private func request(_ method: String, params: JSONValue, timeout: Duration) async throws -> JSONValue {
        try Task.checkCancellation()
        let rpc = rpc
        do {
            return try await withThrowingTaskGroup(of: JSONValue.self) { group in
                group.addTask { try await rpc.request(method, params: params) }
                group.addTask {
                    try await Task.sleep(for: timeout)
                    throw CuaLiveChannelError.timedOut
                }
                defer { group.cancelAll() }
                return try await group.next()!
            }
        } catch let error as JSONRPCError where error.code == -32098 {
            throw CuaLiveChannelError.closed
        } catch let error as JSONRPCError {
            throw ScreenLiveError.unavailable(error.message)
        }
    }
}

enum CuaLiveLauncher {
    static func make(
        driver: CuaDriverConfiguration,
        supportDirectory: URL?
    ) -> @Sendable (ScreenWindowTarget) async throws -> any CuaLiveChannel {
        { target in
            let directory = (supportDirectory ?? FileManager.default.temporaryDirectory)
                .appendingPathComponent("CuaDriver", isDirectory: true)
            guard let manifest = CuaCapabilityManifest.materializeLive(
                into: directory,
                hostBundleID: driver.hostBundleID,
                targetBundleID: target.bundleID
            ) else {
                throw ScreenLiveError.unavailable("this app isn’t allowed for live control")
            }
            return try await CuaLiveProcessChannel.launch(
                configuration: driver,
                processID: target.processID,
                manifestURL: manifest
            )
        }
    }
}

#if DEBUG
extension CuaLiveProcessChannel {
    static func launchSampled(configuration: CuaDriverConfiguration, target: ScreenWindowTarget,
                              supportDirectory: URL, backing: Bool, profile: Bool) async throws -> CuaLiveProcessChannel {
        guard let manifest = CuaCapabilityManifest.materializeLive(
            into: supportDirectory.appendingPathComponent("CuaDriver", isDirectory: true),
            hostBundleID: configuration.hostBundleID, targetBundleID: target.bundleID
        ) else { throw ScreenLiveError.unavailable("this app isn’t allowed for live control") }
        var variables = environment(configuration: configuration, manifestURL: manifest)
        variables["CUA_DRIVER_LIVE_SAMPLED"] = "1"
        if backing { variables["CUA_DRIVER_LIVE_BACKING"] = "1" }
        if profile, let trace = CuaLiveTrace.path {
            variables["CUA_DRIVER_FRAME_TRACE"] = trace + (backing ? ".backing" : ".frames")
        }
        return try await launch(configuration: configuration, processID: target.processID,
                                manifestURL: manifest, environment: variables)
    }

    /// Debug builds only: the one extra variable the instrumented experimental driver reads, naming the file its
    /// route and primer timing marks go to. The signed path above never passes it.
    static func launchRouteTimed(
        configuration: CuaDriverConfiguration,
        processID: Int32,
        manifestURL: URL,
        timingLog: URL
    ) async throws -> CuaLiveProcessChannel {
        var variables = environment(configuration: configuration, manifestURL: manifestURL)
        variables["CUA_DRIVER_ROUTE_TIMING_LOG"] = timingLog.path
        return try await launch(
            configuration: configuration,
            processID: processID,
            manifestURL: manifestURL,
            environment: variables
        )
    }

    func debugRequest(_ method: String, params: JSONValue, timeout: Duration) async throws -> JSONValue {
        try await request(method, params: params, timeout: timeout)
    }

    func debugEvents() async -> AsyncStream<JSONRPCEvent> {
        await rpc.events
    }
}
#endif
