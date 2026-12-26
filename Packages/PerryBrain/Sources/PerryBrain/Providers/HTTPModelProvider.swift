import Foundation
import os

protocol WireDecoder {
    var isComplete: Bool { get }
    mutating func consume(_ event: SSEEvent) throws -> [ModelEvent]
    mutating func finish() throws -> [ModelEvent]
}

protocol WireFormat: Sendable {
    var requiresKey: Bool { get }
    var fixedCapabilities: ModelCapabilities? { get }
    var modelsPath: String { get }
    var streamQuery: [URLQueryItem] { get }
    func path(model: String) -> String
    func authorize(_ request: inout URLRequest, key: String)
    func body(for request: ModelRequest, model: String) -> [String: JSONValue]
    /// Ways to ask a model to answer without thinking first, least thinking first. Each model takes some and refuses others.
    func leastThinking(model: String) -> [[String: JSONValue]]
    /// How to ask for a short think, for a model quick enough that nobody would notice it.
    func shortThinking(model: String) -> [String: JSONValue]?
    func makeDecoder(provider: ProviderID) -> any WireDecoder
}

extension WireFormat {
    var streamQuery: [URLQueryItem] { [] }
    var fixedCapabilities: ModelCapabilities? { [.vision, .tools, .streaming] }
    var requiresKey: Bool { true }
    func leastThinking(model: String) -> [[String: JSONValue]] { [] }
    func shortThinking(model: String) -> [String: JSONValue]? { nil }
    var modelsPath: String { "v1/models" }

    func authorize(_ request: inout URLRequest, key: String) {
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
    }
}

let incompleteStreamMessage = "The response ended before the model confirmed completion."

public struct HTTPModelProvider: ModelProvider {
    public let id: ProviderID
    public let displayName: String
    public let capabilities: ModelCapabilities

    private let wire: any WireFormat
    private let baseURL: URL
    private let apiKeyProvider: @Sendable () -> String?
    private let models: BrainModelDefaults
    private let transport: any HTTPLineStreaming
    private let readContextWindow: @Sendable (ModelTier) async throws -> Int?
    private let leastSilence: Duration
    private let mark: @Sendable (String) -> Void

    public init(
        wire: ProviderPreset.Wire,
        id: ProviderID,
        displayName: String,
        baseURL: URL,
        apiKeyProvider: @escaping @Sendable () -> String? = { nil },
        models: BrainModelDefaults,
        capabilities: ModelCapabilities = [.tools, .streaming],
        transport: any HTTPLineStreaming = URLSessionLineStreaming(),
        contextWindow: @escaping @Sendable (ModelTier) async throws -> Int? = { _ in nil },
        leastSilence: Duration = .seconds(4),
        mark: @escaping @Sendable (String) -> Void = { _ in }
    ) {
        let format = wire.format
        self.wire = format
        self.id = id
        self.displayName = displayName
        self.baseURL = baseURL
        self.apiKeyProvider = apiKeyProvider
        self.models = models
        var resolved = format.fixedCapabilities ?? capabilities
        if baseURL.isLoopback { resolved.insert(.local) }
        if models.pointsInThousandths { resolved.insert(.pointsInThousandths) }
        if models.losesAimWithTools { resolved.insert(.losesAimWithTools) }
        self.capabilities = resolved
        self.transport = transport
        self.readContextWindow = contextWindow
        self.leastSilence = leastSilence
        self.mark = mark
    }

    public func warm() async {
        await transport.preconnect(to: baseURL)
    }

    public func contextWindow(for tier: ModelTier) async throws -> Int? {
        try await readContextWindow(tier)
    }

    public func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let provider = self
        return BrainHTTP.eventStream { try await provider.race(request, into: $0) }
    }

    private enum Lap { case late, silent, finished(Int), failed(Int, any Error) }

    /// Now and then a server sits on a request for many times what it usually takes. A second copy then goes out, and the first to answer wins.
    private func race(_ request: ModelRequest, into continuation: AsyncThrowingStream<ModelEvent, Error>.Continuation) async throws {
        let key = "\(baseURL.absoluteString) \(models.model(for: request.tier))", started = ContinuousClock.now
        let leader = OSAllocatedUnfairLock<Int?>(initialState: nil), isLocal = capabilities.contains(.local)
        let heard = OSAllocatedUnfairLock<(at: ContinuousClock.Instant, longestGap: Duration)?>(initialState: nil)
        @Sendable func attempt(_ number: Int) async -> Lap {
            do {
                try await run(request, onLine: {
                    guard leader.withLock({ $0 }) == number else { return }
                    let now = ContinuousClock.now
                    heard.withLock { $0 = (now, max($0?.longestGap ?? .zero, $0.map { now - $0.at } ?? .zero)) }
                }) { event in
                    let (leads, isFirst) = leader.withLock { leader in
                        let isFirst = leader == nil
                        leader = leader ?? number
                        return (leader == number, isFirst)
                    }
                    guard leads else { return }
                    if isFirst { heard.withLock { $0 = (.now, .zero) } }
                    if isFirst, number == 0 { Self.pace.withLock { $0[key, default: Pace()].add(.now - started) } }
                    continuation.yield(event)
                }
                if let gap = heard.withLock({ $0?.longestGap }) { Self.pace.withLock { $0[key, default: Pace()].add(gap: gap) } }
                if !request.tools.isEmpty, request.minimalReasoning, leader.withLock({ $0 }) == number {
                    Self.pace.withLock { $0[key, default: Pace()].add(turn: .now - started) }
                }
                return .finished(number)
            } catch { return .failed(number, error) }
        }
        let pace = Self.pace.withLock { $0[key] ?? Pace() }, patience = isLocal ? nil : pace.patience ?? (request.minimalReasoning ? .seconds(8) : nil)
        try await withThrowingTaskGroup(of: Lap.self) { group in
            defer { group.cancelAll() }
            group.addTask { await attempt(0) }
            if let patience { group.addTask { try await Task.sleep(for: patience); return .late } }
            // A connection can also go dead halfway through an answer, without ever closing.
            if !isLocal {
                group.addTask { [limit = pace.silence(least: leastSilence)] in
                    while true {
                        let quiet = heard.withLock { $0.map { .now - $0.at } } ?? .zero
                        guard quiet < limit else { return .silent }
                        try await Task.sleep(for: limit - quiet)
                    }
                }
            }
            var running = 1
            while let lap = try await group.next() {
                let leading = leader.withLock { $0 }
                switch lap {
                case .late where leading == nil:
                    mark("http.second.request")
                    running += 1
                    group.addTask { await attempt(1) }
                case .late: continue
                case .silent:
                    mark("http.went.silent")
                    throw ModelProviderError(kind: .network, provider: id, message: "the answer stopped halfway")
                case .finished(let number) where leading == nil || leading == number: return
                case .failed(let number, let error) where leading == number || running == 1: throw error
                case .finished, .failed: running -= 1
                }
            }
        }
    }

    /// How long a model takes to start answering, and so how long is too long.
    struct Pace {
        private var recent: [Duration] = [], gaps: [Duration] = [], turns: [Duration] = []

        mutating func add(_ time: Duration) { recent = recent.suffix(19) + [time] }
        mutating func add(gap: Duration) { gaps = gaps.suffix(19) + [gap] }
        mutating func add(turn: Duration) { turns = turns.suffix(19) + [turn] }

        /// Whether whole steps come back so fast that a short think first goes unnoticed. If thinking makes them slow, it stops again.
        var canThink: Bool { turns.count >= 3 && turns.sorted()[turns.count / 2] < .seconds(1.3) }

        /// Some hosts hold a long tool call back until all of it is written.
        func silence(least: Duration) -> Duration { gaps.count < 5 ? .seconds(20) : min(max(least, gaps.max()! * 10), .seconds(20)) }

        var patience: Duration? { recent.count < 5 ? nil : max(.seconds(2), recent.sorted()[recent.count / 2] * 3) }
    }

    private static let pace = OSAllocatedUnfairLock(initialState: [String: Pace]())

    private func run(_ request: ModelRequest, onLine: () -> Void, yield: (ModelEvent) -> Void) async throws {
        let lines = try await open(request)

        var parser = SSEParser()
        var decoder = wire.makeDecoder(provider: id)
        var sawLine = false
        var sawToken = false
        var sawCall = false
        func forward(_ events: [ModelEvent]) {
            for event in events {
                switch event {
                case .textDelta where !sawToken:
                    sawToken = true
                    mark("http.first.token")
                case .toolCall where !sawCall:
                    sawCall = true
                    mark("http.tool.arguments")
                default: break
                }
                yield(event)
            }
        }
        for try await line in lines {
            try Task.checkCancellation()
            onLine()
            if !sawLine {
                sawLine = true
                mark("http.first.byte")
            }
            guard let event = parser.feed(line: line) else { continue }
            forward(try decoder.consume(event))
            if decoder.isComplete { break }
        }
        if !decoder.isComplete, let event = parser.finish() {
            forward(try decoder.consume(event))
        }
        forward(try decoder.finish())
        mark("http.done")
    }

    private func open(_ request: ModelRequest) async throws -> AsyncThrowingStream<String, Error> {
        let model = models.model(for: request.tier), pace = "\(baseURL.absoluteString) \(model)"
        let short = request.minimalReasoning && !request.tools.isEmpty && Self.pace.withLock({ $0[pace]?.canThink == true }) ? wire.shortThinking(model: model) : nil
        let settings = request.minimalReasoning ? (short.map { [$0] } ?? []) + wire.leastThinking(model: model) : []
        let key = short == nil ? pace : pace + " short"
        var attempt = Self.accepted.withLock { $0[key] ?? 0 }
        while true {
            let urlRequest = try makeRequest(request, adding: attempt < settings.count ? settings[attempt] : [:])
            mark("http.request.send")
            let (response, rawLines) = try await transport.lines(for: urlRequest)
            mark("http.request.accepted")
            if !request.needsAuthErrorBody, response.statusCode == 401 || response.statusCode == 403 {
                try Task.checkCancellation()
                throw BrainHTTP.error(for: response, body: Data(), provider: id)
            }
            do {
                let lines = try await BrainHTTP.requireSuccess(response, lines: rawLines, provider: id)
                if attempt > 0 { Self.accepted.withLock { [attempt] in $0[key] = attempt } }
                return lines
            } catch let error as ModelProviderError where attempt < settings.count && (error.kind == .http(400) || error.kind == .http(422)) {
                attempt += 1
            }
        }
    }

    /// How far down its list of thinking settings each model had to go.
    private static let accepted = OSAllocatedUnfairLock(initialState: [String: Int]())

    func makeRequest(_ request: ModelRequest, adding extra: [String: JSONValue] = [:]) throws -> URLRequest {
        let model = models.model(for: request.tier)
        var urlRequest = try BrainHTTP.post(baseURL, path: wire.path(model: model), query: wire.streamQuery)
        let key = apiKeyProvider()?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let key, !key.isEmpty {
            wire.authorize(&urlRequest, key: key)
        } else if wire.requiresKey {
            throw ModelProviderError(kind: .unauthenticated, provider: id, message: "API key is missing")
        }
        var body = wire.body(for: request, model: model)
        for (name, value) in extra {
            if case .object(let old)? = body[name], case .object(let new) = value {
                body[name] = .object(old.merging(new) { $1 })
            } else {
                body[name] = value
            }
        }
        // OpenRouter otherwise picks the cheapest host for a model, not the quickest.
        if request.minimalReasoning, baseURL.host == "openrouter.ai" { body["provider"] = .object(["sort": .string("latency")]) }
        urlRequest.httpBody = try JSONValue.object(body).data()
        return urlRequest
    }
}

extension URL {
    var isLoopback: Bool {
        guard let host = host?.lowercased() else { return false }
        return host == "localhost" || host == "::1" || host.hasPrefix("127.")
    }
}

extension [ModelContentPart] {
    var joinedText: String {
        compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: "\n")
    }

    var containsImage: Bool {
        contains { part in
            if case .image = part { return true }
            return false
        }
    }
}

extension Data {
    func dataURL(mimeType: String) -> String {
        "data:\(mimeType);base64,\(base64EncodedString())"
    }
}

extension ToolCall {
    var argumentsJSON: String {
        String(decoding: (try? arguments.data()) ?? Data(), as: UTF8.self)
    }
}
