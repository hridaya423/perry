import Foundation
import PerryBrain
import Security

final class PerryMCPSocket: MCPScopeHost, @unchecked Sendable {
    private let host: PerryToolHost
    private let directory: URL
    private let toolConsent: ToolConsentStore
    private let workers: ScreenWorkerService
    private let workerLease: ForegroundWorkerLease
    private let observations: AgentObservationStore
    private let lock = NSLock()
    private let ioCompletion = DispatchGroup()
    private var listenerFD: Int32 = -1
    private var listenerSource: DispatchSourceRead?
    private var stopping = false
    private var clients: [UUID: (fd: Int32, task: Task<Void, Never>)] = [:]
    private var scopes: [String: any MCPBridge] = [:]
    private var scopeClients: [String: [Int32]] = [:]

    init(
        host: PerryToolHost, directory: URL,
        workers: ScreenWorkerService, workerLease: ForegroundWorkerLease,
        observations: AgentObservationStore = .shared
    ) {
        self.host = host
        self.directory = directory
        self.workers = workers
        self.workerLease = workerLease
        self.observations = observations
        self.toolConsent = ToolConsentStore(directory: directory)
    }

    private var socketPath: String {
        directory.appendingPathComponent("perry-mcp.sock").path
    }

    func start() throws {
        try lock.withLock {
            guard listenerFD < 0, !stopping else { throw POSIXError(.EALREADY) }
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            _ = try SocketAuth.mintToken(in: directory)
            let path = socketPath
            unlink(path)
            let fd = socket(AF_UNIX, SOCK_STREAM, 0)
            guard fd >= 0 else { throw POSIXError(.EIO) }
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            let pathBytes = Array(path.utf8CString)
            guard pathBytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else {
                close(fd)
                throw POSIXError(.ENAMETOOLONG)
            }
            _ = withUnsafeMutablePointer(to: &addr.sun_path.0) { dest in
                pathBytes.withUnsafeBufferPointer { src in memcpy(dest, src.baseAddress, src.count) }
            }
            let bound = withUnsafePointer(to: &addr) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
                }
            }
            guard bound == 0, listen(fd, 8) == 0 else {
                close(fd)
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
            chmod(path, 0o600)
            guard fcntl(fd, F_SETFL, O_NONBLOCK) == 0 else {
                close(fd)
                throw POSIXError(.EIO)
            }
            listenerFD = fd
            ioCompletion.enter()
            let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .global(qos: .userInitiated))
            source.setEventHandler { [self] in
                while true {
                    let client = accept(fd, nil, nil)
                    if client < 0 { return }
                    guard fcntl(client, F_SETFL, 0) == 0 else { close(client); continue }
                    ioCompletion.enter()
                    Thread { [self] in
                        defer { ioCompletion.leave() }
                        serve(client: client)
                    }.start()
                }
            }
            source.setCancelHandler { [ioCompletion] in
                close(fd)
                ioCompletion.leave()
            }
            listenerSource = source
            source.resume()
        }
    }

    func openScope(_ bridge: any MCPBridge) throws -> MCPScope {
        let token = (0..<32).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined()
        try lock.withLock {
            guard listenerFD >= 0, !stopping else { throw POSIXError(.ENOTCONN) }
            scopes[token] = bridge
        }
        return MCPScope(socketPath: socketPath, token: token) { [weak self] in
            guard let self else { return }
            self.lock.withLock {
                self.scopes[token] = nil
                for fd in self.scopeClients.removeValue(forKey: token) ?? [] { shutdown(fd, SHUT_RDWR) }
            }
        }
    }

    private func detach(_ fd: Int32) {
        lock.withLock {
            for key in scopeClients.keys { scopeClients[key]?.removeAll { $0 == fd } }
        }
    }

    private func attach(_ fd: Int32, to token: String) -> Bool {
        lock.withLock {
            guard let key = scopes.keys.first(where: { SocketAuth.constantTimeEqual($0, token) }) else { return false }
            scopeClients[key, default: []].append(fd)
            return true
        }
    }

    private func scopeBridge(for token: String) -> (any MCPBridge)? {
        lock.withLock {
            scopes.first { SocketAuth.constantTimeEqual($0.key, token) }?.value
        }
    }

    func closeAdmission() {
        lock.withLock {
            stopping = true
            listenerFD = -1
            listenerSource?.cancel()
            listenerSource = nil
            for client in clients.values {
                shutdown(client.fd, SHUT_RDWR)
                client.task.cancel()
            }
        }
    }

    func stop() async {
        closeAdmission()
        await withCheckedContinuation { continuation in
            ioCompletion.notify(queue: .global()) { continuation.resume() }
        }
        lock.withLock {
            unlink(socketPath)
            stopping = false
        }
    }

    private func serve(client fd: Int32) {
        var noSignal: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))
        guard Self.peerIsTrusted(fd) else {
            close(fd)
            return
        }
        let id = UUID()
        let incoming = AsyncStream<String>.makeStream(bufferingPolicy: .bufferingOldest(32))
        let completed = DispatchSemaphore(value: 0)
        let task: Task<Void, Never>? = lock.withLock {
            guard listenerFD >= 0, !stopping else { return nil }
            let task = Task { [self] in
                defer {
                    observations.remove(runID: id)
                    Task { await BrowserLane.shared.release(run: id) }
                    shutdown(fd, SHUT_RDWR)
                    completed.signal()
                }
                var iterator = incoming.stream.makeAsyncIterator()
                guard let hello = await iterator.next(),
                      let token = (try? JSONValue(parsing: Data(hello.utf8)))?["token"]?.stringValue else { return }
                if let scoped = scopeBridge(for: token), attach(fd, to: token) {
                    defer { detach(fd) }
                    let server = MCPServer(bridge: scoped, version: Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "dev")
                    while let line = await iterator.next() {
                        guard !Task.isCancelled, scopeBridge(for: token) != nil else { return }
                        guard let response = await server.handle(line) else { continue }
                        do { try await Self.write(response, to: fd) } catch { return }
                    }
                    return
                }
                guard SocketAuth.authorize(token, in: directory) else { return }
                let bridge = AppMCPBridge(runID: id, host: host, approve: { [toolConsent] call, spec in
                    await ToolApprovalPresenter.present(call: call, spec: spec, consentStore: toolConsent)
                })
                let server = MCPServer(bridge: bridge, version: Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "dev")
                do {
                    try await workerLease.withRun(id, workers: workers, interactive: false) {
                        for await line in incoming.stream {
                            try Task.checkCancellation()
                            if let response = await server.handle(line) {
                                try await Self.write(response, to: fd)
                            }
                        }
                    }
                } catch { return }
            }
            clients[id] = (fd, task)
            return task
        }
        guard let task else { close(fd); return }
        defer {
            incoming.continuation.finish()
            task.cancel()
            completed.wait()
            lock.withLock {
                clients[id] = nil
                close(fd)
            }
        }
        var pending = Data()
        var buffer = [UInt8](repeating: 0, count: 8192)
        while true {
            let count = recv(fd, &buffer, buffer.count, 0)
            if count < 0, errno == EINTR { continue }
            guard count > 0 else { return }
            var start = 0
            while let newline = buffer[start..<count].firstIndex(of: 0x0a) {
                guard pending.count + (newline - start) <= 1_048_576 else { return }
                pending.append(contentsOf: buffer[start..<newline])
                guard let line = String(data: pending, encoding: .utf8) else { return }
                pending.removeAll(keepingCapacity: true)
                if case .dropped = incoming.continuation.yield(line) { return }
                start = newline + 1
            }
            guard pending.count + (count - start) <= 1_048_576 else { return }
            pending.append(contentsOf: buffer[start..<count])
        }
    }

    private static func peerIsTrusted(_ fd: Int32) -> Bool {
        var uid = uid_t(0)
        var gid = gid_t(0)
        guard getpeereid(fd, &uid, &gid) == 0, uid == getuid() else { return false }
        guard let teamID = ourTeamIdentifier() else { return true }
        var pid = pid_t(0)
        var size = socklen_t(MemoryLayout<pid_t>.size)
        guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERPID, &pid, &size) == 0, pid > 0 else { return false }
        return teamIdentifier(forPID: pid) == teamID
    }

    private static func ourTeamIdentifier() -> String? {
        var code: SecCode?
        guard SecCodeCopySelf([], &code) == errSecSuccess, let code else { return nil }
        return signingTeamIdentifier(code)
    }

    private static func teamIdentifier(forPID pid: pid_t) -> String? {
        var guest: SecCode?
        let attributes = [kSecGuestAttributePid: pid] as CFDictionary
        guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &guest) == errSecSuccess,
              let guest else { return nil }
        return signingTeamIdentifier(guest)
    }

    private static func signingTeamIdentifier(_ code: SecCode) -> String? {
        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode else { return nil }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let dict = info as? [String: Any] else { return nil }
        return dict[kSecCodeInfoTeamIdentifier as String] as? String
    }

    private static func write(_ line: String, to fd: Int32) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            DispatchQueue.global(qos: .userInitiated).async {
                let bytes = Array((line + "\n").utf8)
                let error: POSIXError? = bytes.withUnsafeBytes { buffer in
                    var offset = 0
                    while offset < buffer.count {
                        let count = send(fd, buffer.baseAddress!.advanced(by: offset), buffer.count - offset, 0)
                        if count < 0, errno == EINTR { continue }
                        guard count > 0 else { return POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
                        offset += count
                    }
                    return nil
                }
                if let error { continuation.resume(throwing: error) }
                else { continuation.resume() }
            }
        }
    }
}

struct AppMCPBridge: MCPBridge {
    let runID: UUID
    let host: PerryToolHost
    var approve: (@Sendable (ToolCall, ToolSpec) async -> ToolApproval)?

    init(runID: UUID = UUID(), host: PerryToolHost, approve: (@Sendable (ToolCall, ToolSpec) async -> ToolApproval)? = nil) {
        self.runID = runID
        self.host = host
        self.approve = approve
    }

    func tools() async throws -> [ToolSpec] {
        host.specs(for: .agent)
    }

    func call(name: String, arguments: JSONValue) async throws -> ToolResult {
        await host.handle(
            ToolCall(id: UUID().uuidString, name: name, arguments: arguments),
            context: ToolContext(surface: .agent, runID: runID, approve: approve)
        )
    }
}
