import Foundation
import PerryCore

public protocol HTTPLineStreaming: Sendable {
    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>)
    func preconnect(to url: URL) async
}

extension HTTPLineStreaming {
    public func preconnect(to url: URL) async {}
}

/// Splits a byte stream into lines on LF, CR or CRLF without decoding until a line is complete, so a multi-byte
/// character or a CRLF pair may straddle any chunk boundary.
struct LineSplitter {
    private var pending = Data()
    private var previousWasCR = false

    mutating func feed(_ chunk: Data) -> [String] {
        guard !chunk.isEmpty else { return [] }
        var lines: [String] = []
        chunk.withUnsafeBytes { (buffer: UnsafeRawBufferPointer) in
            var segmentStart = 0
            for index in 0..<buffer.count {
                let byte = buffer[index]
                guard byte == 10 || byte == 13 else {
                    previousWasCR = false
                    continue
                }
                if byte == 10, previousWasCR {
                    previousWasCR = false
                    segmentStart = index + 1
                    continue
                }
                previousWasCR = byte == 13
                lines.append(emit(UnsafeRawBufferPointer(rebasing: buffer[segmentStart..<index])))
                segmentStart = index + 1
            }
            if segmentStart < buffer.count {
                pending.append(contentsOf: UnsafeRawBufferPointer(rebasing: buffer[segmentStart...]))
            }
        }
        return lines
    }

    mutating func finish() -> String? {
        defer { pending.removeAll() }
        return pending.isEmpty ? nil : String(decoding: pending, as: UTF8.self)
    }

    private mutating func emit(_ tail: UnsafeRawBufferPointer) -> String {
        guard !pending.isEmpty else { return String(decoding: tail, as: UTF8.self) }
        pending.append(contentsOf: tail)
        defer { pending.removeAll(keepingCapacity: true) }
        return String(decoding: pending, as: UTF8.self)
    }
}

/// Streams response bodies as lines from chunks URLSession already delivers, instead of resuming a task per byte.
/// One session per engine keeps connections warm between requests and lets `preconnect` warm the same pool.
private final class LineStreamingEngine: @unchecked Sendable {
    static let shared = LineStreamingEngine(configuration: URLSession.shared.configuration)

    private let delegate: Delegate
    private let session: URLSession

    init(configuration: URLSessionConfiguration) {
        let delegate = Delegate()
        self.delegate = delegate
        session = URLSession(configuration: configuration, delegate: delegate, delegateQueue: nil)
    }

    deinit { session.finishTasksAndInvalidate() }

    func preconnect(to url: URL) async {
        var request = URLRequest(url: url, timeoutInterval: 5)
        request.httpMethod = "HEAD"
        _ = try? await session.data(for: request)
    }

    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        let (stream, continuation) = AsyncThrowingStream<String, Error>.makeStream()
        let task = session.dataTask(with: request)
        let state = TaskState(lines: continuation)
        delegate.register(state, for: task)
        continuation.onTermination = { _ in task.cancel() }
        let response: HTTPURLResponse
        do {
            response = try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { (waiter: CheckedContinuation<HTTPURLResponse, Error>) in
                    state.awaitResponse(waiter)
                    task.resume()
                }
            } onCancel: {
                task.cancel()
                state.finish(failing: URLError(.cancelled))
            }
        } catch let error as URLError where error.code == .cancelled {
            throw CancellationError()
        }
        return (response, stream)
    }

    private final class TaskState: @unchecked Sendable {
        private let lock = NSLock()
        private let lines: AsyncThrowingStream<String, Error>.Continuation
        private var splitter = LineSplitter()
        private var waiter: CheckedContinuation<HTTPURLResponse, Error>?
        private var response: HTTPURLResponse?
        private var failure: Error?
        private var completed = false

        init(lines: AsyncThrowingStream<String, Error>.Continuation) { self.lines = lines }

        func awaitResponse(_ waiter: CheckedContinuation<HTTPURLResponse, Error>) {
            lock.lock()
            if let response {
                lock.unlock()
                waiter.resume(returning: response)
            } else if completed {
                let failure = failure ?? URLError(.cancelled)
                lock.unlock()
                waiter.resume(throwing: failure)
            } else {
                self.waiter = waiter
                lock.unlock()
            }
        }

        func received(_ response: URLResponse) -> Bool {
            guard let http = response as? HTTPURLResponse else {
                finish(failing: ModelProviderError(kind: .network, provider: "http", message: "provider returned a non-HTTP response"))
                return false
            }
            lock.lock()
            self.response = http
            let waiter = self.waiter
            self.waiter = nil
            lock.unlock()
            waiter?.resume(returning: http)
            return true
        }

        func received(_ data: Data) {
            for line in splitter.feed(data) { lines.yield(line) }
        }

        func finish(failing error: Error?) {
            lock.lock()
            guard !completed else { lock.unlock(); return }
            completed = true
            failure = error
            let waiter = self.waiter
            self.waiter = nil
            lock.unlock()
            if let waiter {
                waiter.resume(throwing: error ?? URLError(.badServerResponse))
            }
            if error == nil, let tail = splitter.finish() { lines.yield(tail) }
            if let urlError = error as? URLError, urlError.code == .cancelled {
                lines.finish(throwing: CancellationError())
            } else {
                lines.finish(throwing: error)
            }
        }
    }

    private final class Delegate: NSObject, URLSessionDataDelegate, @unchecked Sendable {
        private let lock = NSLock()
        private var states: [Int: TaskState] = [:]

        func register(_ state: TaskState, for task: URLSessionTask) {
            lock.withLock { states[task.taskIdentifier] = state }
        }

        private func state(for task: URLSessionTask) -> TaskState? {
            lock.withLock { states[task.taskIdentifier] }
        }

        func urlSession(
            _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
            completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
        ) {
            guard let state = state(for: dataTask) else { return completionHandler(.allow) }
            completionHandler(state.received(response) ? .allow : .cancel)
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
            state(for: dataTask)?.received(data)
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
            let state = lock.withLock { states.removeValue(forKey: task.taskIdentifier) }
            state?.finish(failing: error)
        }
    }
}

public struct URLSessionLineStreaming: HTTPLineStreaming {
    private let engine: LineStreamingEngine

    public init(session: URLSession = .shared) {
        engine = session === URLSession.shared ? .shared : LineStreamingEngine(configuration: session.configuration)
    }

    public func preconnect(to url: URL) async {
        await engine.preconnect(to: url)
    }

    public func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        try await engine.lines(for: request)
    }
}

public struct SSEEvent: Equatable, Sendable {
    public var event: String?
    public var data: String

    public init(event: String? = nil, data: String) {
        self.event = event
        self.data = data
    }
}

public struct SSEParser: Sendable {
    private var dataLines: [String] = []
    private var eventName: String?

    public init() {}

    public mutating func feed(line: String) -> SSEEvent? {
        if line.hasPrefix(":") { return nil }
        if line.isEmpty { return dispatch() }
        if let colon = line.firstIndex(of: ":") {
            let field = String(line[..<colon])
            var value = String(line[line.index(after: colon)...])
            if value.hasPrefix(" ") { value.removeFirst() }
            switch field {
            case "data": dataLines.append(value)
            case "event": eventName = value
            default: break
            }
        } else {
            dataLines.append(line)
        }
        return nil
    }

    public mutating func finish() -> SSEEvent? {
        dispatch()
    }

    private mutating func dispatch() -> SSEEvent? {
        guard !dataLines.isEmpty else {
            eventName = nil
            return nil
        }
        let event = SSEEvent(event: eventName, data: dataLines.joined(separator: "\n"))
        dataLines = []
        eventName = nil
        return event
    }
}

enum BrainHTTP {
    static func eventStream(
        _ body: @escaping @Sendable (AsyncThrowingStream<ModelEvent, Error>.Continuation) async throws -> Void
    ) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    try await body(continuation)
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    static func requireSuccess(
        _ response: HTTPURLResponse,
        lines: AsyncThrowingStream<String, Error>,
        provider: ProviderID
    ) async throws -> AsyncThrowingStream<String, Error> {
        guard (200..<300).contains(response.statusCode) else {
            var body = Data()
            var iterator = lines.makeAsyncIterator()
            while let line = try await iterator.next() {
                body.append(contentsOf: line.utf8)
                body.append(0x0A)
                if body.count > 8 * 1024 { break }
            }
            throw error(for: response, body: body, provider: provider)
        }
        return lines
    }

    static func error(for response: HTTPURLResponse, body: Data, provider: ProviderID) -> ModelProviderError {
        var message = String(decoding: body, as: UTF8.self)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        for _ in 0..<3 {
            guard let payload = try? JSONValue(parsing: Data(message.utf8)),
                  let detail = payload["error"]?["message"]?.stringValue ?? payload["error"]?.stringValue,
                  !detail.isEmpty, detail != message else { break }
            message = detail
        }
        let detail = message.isEmpty ? "HTTP \(response.statusCode)" : "HTTP \(response.statusCode): \(message)"
        switch response.statusCode {
        case 401, 403:
            return ModelProviderError(kind: .unauthenticated, provider: provider, message: detail)
        case 429:
            return ModelProviderError(kind: .rateLimited(resetAt: resetAt(response)), provider: provider, message: detail)
        default:
            return ModelProviderError(kind: .http(response.statusCode), provider: provider, message: detail)
        }
    }

    private static func resetAt(_ response: HTTPURLResponse) -> Date? {
        if let retryAfter = response.value(forHTTPHeaderField: "retry-after"),
           let seconds = TimeInterval(retryAfter.trimmingCharacters(in: .whitespaces)) {
            return Date().addingTimeInterval(seconds)
        }
        if let reset = response.value(forHTTPHeaderField: "x-ratelimit-reset-requests"),
           let seconds = TimeInterval(reset.trimmingCharacters(in: .whitespaces)) {
            return Date().addingTimeInterval(seconds)
        }
        return nil
    }

    static func endpoint(_ baseURL: URL, path: String, query: [URLQueryItem] = []) throws -> URL {
        try NetworkEndpointPolicy.requireSafe(baseURL)
        let suffix = baseURL.lastPathComponent == "v1" && path.hasPrefix("v1/") ? String(path.dropFirst(3)) : path
        let url = baseURL.appendingPathComponent(suffix)
        guard !query.isEmpty, var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return url }
        components.queryItems = query
        return components.url ?? url
    }

    static func post(_ baseURL: URL, path: String, query: [URLQueryItem] = []) throws -> URLRequest {
        var request = URLRequest(url: try endpoint(baseURL, path: path, query: query))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.timeoutInterval = 120
        return request
    }
}
