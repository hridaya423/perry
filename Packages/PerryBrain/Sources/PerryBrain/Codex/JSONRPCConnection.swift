import Foundation

public struct JSONRPCError: Error, Equatable, Sendable, LocalizedError {
    public let code: Int
    public let message: String
    public init(code: Int, message: String) {
        self.code = code
        self.message = message
    }
    public var errorDescription: String? { "JSON-RPC \(code): \(message)" }
}

public struct JSONRPCNotification: Sendable, Equatable {
    public let method: String
    public let params: JSONValue
}

public struct JSONRPCIncomingRequest: Sendable, Equatable {
    public let id: JSONValue
    public let method: String
    public let params: JSONValue
}

public enum JSONRPCEvent: Sendable, Equatable {
    case notification(JSONRPCNotification)
    case incomingRequest(JSONRPCIncomingRequest)
    case closed
}

struct JSONLineBuffer {
    private var partial = Data()

    mutating func append(_ data: Data, onLine: (Data) -> Void) {
        var start = data.startIndex
        while let newline = data.range(of: Data([0x0A]), in: start..<data.endIndex)?.lowerBound {
            partial.append(data[start..<newline])
            onLine(partial)
            partial = Data()
            start = data.index(after: newline)
        }
        if start < data.endIndex { partial.append(data[start...]) }
    }
}

public actor JSONRPCConnection {
    private let readHandle: FileHandle
    private let writeHandle: FileHandle
    private var closing = false
    private var drains: [CheckedContinuation<Void, Never>] = []
    private var lateResults: [String: @Sendable (JSONValue) -> Void] = [:]
    private var nextID = 0
    private var pending: [String: CheckedContinuation<JSONValue, Error>] = [:]
    private var eventContinuations: [UUID: AsyncStream<JSONRPCEvent>.Continuation] = [:]
    private var isReading = false
    private var isClosed = false
    public var closed: Bool { isClosed }
    private var lineSink: AsyncStream<Data>.Continuation?

    private final class ReadBuffer: @unchecked Sendable {
        private let lock = NSLock()
        private var buffered = JSONLineBuffer()

        func append(_ data: Data, onLine: (Data) -> Void) {
            lock.withLock { buffered.append(data, onLine: onLine) }
        }
    }

    private let stampsVersion: Bool

    public init(readHandle: FileHandle, writeHandle: FileHandle, stampsVersion: Bool = false) {
        self.readHandle = readHandle
        self.writeHandle = writeHandle
        self.stampsVersion = stampsVersion
        // Writing to a process that has just exited would otherwise end this one too.
        _ = fcntl(writeHandle.fileDescriptor, F_SETNOSIGPIPE, 1)
    }

    deinit {
        channel?.close(flags: .stop)
    }

    public var events: AsyncStream<JSONRPCEvent> {
        AsyncStream { continuation in
            guard !isClosed else { continuation.finish(); return }
            let key = UUID()
            eventContinuations[key] = continuation
            continuation.onTermination = { [weak self] _ in
                Task { await self?.removeContinuation(key) }
            }
        }
    }

    /// Puts a notification of Perry's own behind everything already read, so a listener can tell when it has caught up.
    func echo(_ method: String, params: JSONValue) {
        broadcast(.notification(JSONRPCNotification(method: method, params: params)))
    }

    private func removeContinuation(_ key: UUID) {
        eventContinuations.removeValue(forKey: key)
    }

    private func broadcast(_ event: JSONRPCEvent) {
        for continuation in eventContinuations.values {
            continuation.yield(event)
        }
    }

    public func start() {
        guard !isReading, !isClosed else { return }
        isReading = true
        let (lines, lineSink) = AsyncStream<Data>.makeStream()
        self.lineSink = lineSink
        let buffer = ReadBuffer()
        readHandle.readabilityHandler = { handle in
            let data = handle.availableData
            if data.isEmpty {
                handle.readabilityHandler = nil
                lineSink.finish()
                return
            }
            buffer.append(data) { lineSink.yield($0) }
        }
        Task { [weak self] in
            for await line in lines {
                await self?.dispatch(line: line)
            }
            await self?.finishClosed()
        }
    }

    private func dispatch(line: Data) {
        guard !line.isEmpty,
              let value = try? JSONValue(parsing: line),
              let object = value.objectValue else { return }
        let method = object["method"]?.stringValue
        let id = object["id"]
        if let method, let id {
            broadcast(.incomingRequest(JSONRPCIncomingRequest(id: id, method: method, params: object["params"] ?? .null)))
        } else if let method {
            broadcast(.notification(JSONRPCNotification(method: method, params: object["params"] ?? .null)))
        } else if let id {
            resolvePending(id: id, result: object["result"], error: object["error"])
        }
    }

    private func resolvePending(id: JSONValue, result: JSONValue?, error: JSONValue?) {
        let key = Self.idKey(id)
        if let receive = lateResults.removeValue(forKey: key) {
            if error == nil, let result { receive(result) }
            return
        }
        guard let continuation = pending.removeValue(forKey: key) else { return }
        if let error {
            let code = Int(error["code"]?.doubleValue ?? -32000)
            let message = error["message"]?.stringValue ?? "request failed"
            continuation.resume(throwing: JSONRPCError(code: code, message: message))
        } else {
            continuation.resume(returning: result ?? .null)
        }
    }

    private static func idKey(_ id: JSONValue) -> String {
        switch id {
        case .string(let s): return "s:\(s)"
        case .number(let n):
            if n.rounded() == n, abs(n) < 9.0e15 {
                return "n:\(Int64(n))"
            }
            return "n:\(n)"
        default: return "x:\(id)"
        }
    }

    public func request(_ method: String, params: JSONValue = .object([:])) async throws -> JSONValue {
        try await request(method, params: params, onLateResult: nil)
    }

    func request(_ method: String, params: JSONValue,
                 onLateResult: (@Sendable (JSONValue) -> Void)?) async throws -> JSONValue {
        if closing || isClosed { throw JSONRPCError(code: -32098, message: "connection closed") }
        nextID += 1
        let id = nextID
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                if Task.isCancelled {
                    continuation.resume(throwing: CancellationError())
                    return
                }
                pending["n:\(id)"] = continuation
                do {
                    try enqueue(.object([
                        "id": .number(Double(id)),
                        "method": .string(method),
                        "params": params,
                    ]), requestID: id) { connection, error in
                        if let error {
                            connection.pending.removeValue(forKey: "n:\(id)")?.resume(throwing: error)
                        }
                    }
                } catch {
                    pending.removeValue(forKey: "n:\(id)")
                    continuation.resume(throwing: error)
                }
            }
        } onCancel: {
            Task { await self.cancelPending(id, onLateResult) }
        }
    }

    private func cancelPending(_ id: Int, _ onLateResult: (@Sendable (JSONValue) -> Void)?) {
        let key = "n:\(id)"
        guard let continuation = pending.removeValue(forKey: key) else { return }
        if let index = frames.dropFirst().firstIndex(where: { $0.requestID == id }) {
            frames.remove(at: index)
        } else {
            lateResults[key] = onLateResult
        }
        continuation.resume(throwing: CancellationError())
    }

    /// Sends an ID-bearing request before closing the channel. The peer may ignore notifications.
    public func sendFinalRequest(_ method: String, params: JSONValue) async throws {
        guard !closing, !isClosed else { throw JSONRPCError(code: -32098, message: "connection closed") }
        nextID += 1
        try await write(.object(["id": .number(Double(nextID)), "method": .string(method), "params": params]))
    }

    public func notify(_ method: String, params: JSONValue = .object([:])) async throws {
        try await write(.object(["method": .string(method), "params": params]))
    }

    public func respond(to id: JSONValue, result: JSONValue) async throws {
        try await write(.object(["id": id, "result": result]))
    }

    public func respondError(to id: JSONValue, code: Int = -32000, message: String) async throws {
        try await write(.object([
            "id": id,
            "error": .object(["code": .number(Double(code)), "message": .string(message)]),
        ]))
    }

    private struct Frame {
        let message: JSONValue
        let requestID: Int?
        let complete: (isolated JSONRPCConnection, Error?) -> Void
    }

    private var channel: DispatchIO?
    private var frames: [Frame] = []

    private func write(_ message: JSONValue) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            do {
                try enqueue(message) { _, error in
                    if let error { continuation.resume(throwing: error) }
                    else { continuation.resume() }
                }
            } catch {
                continuation.resume(throwing: error)
            }
        }
    }

    private func enqueue(_ message: JSONValue, requestID: Int? = nil,
                         complete: @escaping (isolated JSONRPCConnection, Error?) -> Void) throws {
        guard !closing, !isClosed else { throw JSONRPCError(code: -32098, message: "connection closed") }
        var message = message
        if stampsVersion, case .object(var fields) = message {
            fields["jsonrpc"] = .string("2.0")
            message = .object(fields)
        }
        if channel == nil {
            let fd = fcntl(writeHandle.fileDescriptor, F_DUPFD_CLOEXEC, 0)
            guard fd >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
            channel = DispatchIO(type: .stream, fileDescriptor: fd, queue: .global()) { _ in
                Darwin.close(fd)
            }
        }
        frames.append(Frame(message: message, requestID: requestID, complete: complete))
        if frames.count == 1 { startFrame() }
    }

    private func startFrame() {
        // A stalled pipe should retain only one encoded line.
        while let frame = frames.first {
            do {
                var data = try frame.message.data()
                data.append(0x0A)
                let bytes = data.withUnsafeBytes { DispatchData(bytes: $0) }
                channel?.write(offset: 0, data: bytes, queue: .global()) { [weak self] done, _, error in
                    guard done else { return }
                    Task { await self?.finishFrame(error) }
                }
                return
            } catch {
                frames.removeFirst().complete(self, error)
            }
        }
        if closing { abort() }
    }

    private func finishFrame(_ error: Int32) {
        guard !frames.isEmpty else { return }
        if error != 0 {
            let failure = POSIXError(POSIXErrorCode(rawValue: error) ?? .EIO)
            for frame in frames { frame.complete(self, failure) }
            frames.removeAll()
            abort()
            return
        }
        frames.removeFirst().complete(self, nil)
        startFrame()
    }

    private func finishClosed() {
        guard !isClosed else { return }
        isClosed = true
        channel?.close(flags: .stop)
        channel = nil
        lateResults.removeAll()
        for waiter in drains { waiter.resume() }
        drains.removeAll()
        for frame in frames {
            frame.complete(self, JSONRPCError(code: -32098, message: "connection closed"))
        }
        frames.removeAll()
        let stranded = pending
        pending.removeAll()
        for (_, continuation) in stranded {
            continuation.resume(throwing: JSONRPCError(code: -32098, message: "connection closed"))
        }
        broadcast(.closed)
        for continuation in eventContinuations.values {
            continuation.finish()
        }
        eventContinuations.removeAll()
    }

    /// Drain accepted writes. A process owner can abort if its child stops reading.
    public func close() async {
        closing = true
        if frames.isEmpty { abort() }
        else { await withCheckedContinuation { drains.append($0) } }
    }

    func abort() {
        readHandle.readabilityHandler = nil
        lineSink?.finish()
        finishClosed()
    }
}
