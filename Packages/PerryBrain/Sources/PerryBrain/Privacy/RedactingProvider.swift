import Foundation

public final class RedactionVaults: @unchecked Sendable {
    private let lock = NSLock()
    private let knownNames: @Sendable () -> [String]
    private var vaults: [String: Redactor] = [:]

    public init(knownNames: @escaping @Sendable () -> [String]) {
        self.knownNames = knownNames
    }

    public func redactor(for conversationKey: String?) -> Redactor {
        guard let conversationKey else { return Redactor(knownNames: knownNames()) }
        return lock.withLock {
            if let existing = vaults[conversationKey] { return existing }
            let redactor = Redactor(knownNames: knownNames())
            vaults[conversationKey] = redactor
            return redactor
        }
    }
}

struct RedactingProvider: ProviderDecorator {
    let base: any ModelProvider
    let vaults: RedactionVaults

    /// What is prepared has to be word for word what is sent.
    func prepare(for request: ModelRequest) async {
        await base.prepare(for: Self.redacted(request, with: vaults.redactor(for: request.conversationKey)))
    }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let redactor = vaults.redactor(for: request.conversationKey)
        return Self.restoring(base.stream(Self.redacted(request, with: redactor)), with: redactor)
    }

    func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
        stream(request, executeTool: executeTool, overlaps: { _ in false })
    }

    func stream(
        _ request: ModelRequest,
        executeTool: @escaping ToolExecutionHandler,
        overlaps: @escaping ToolOverlapPredicate
    ) -> AsyncThrowingStream<ModelEvent, Error> {
        let redactor = vaults.redactor(for: request.conversationKey)
        let events = base.stream(Self.redacted(request, with: redactor), executeTool: { call in
            var result = try await executeTool(ToolCall(id: call.id, name: call.name, arguments: redactor.restore(call.arguments)))
            let matchers = NameMatchers()
            result.content = result.content.map { Self.redact($0, with: redactor, matchers: matchers) }
            return result
        }, overlaps: { call in
            overlaps(ToolCall(id: call.id, name: call.name, arguments: redactor.restore(call.arguments)))
        })
        return Self.restoring(events, with: redactor)
    }

    static func redacted(_ request: ModelRequest, with redactor: Redactor) -> ModelRequest {
        var request = request
        let matchers = NameMatchers()
        func redacted(_ text: String) -> String { redactor.redact(text, matchers: matchers) }
        let (stable, reference) = request.splitSystem()
        if reference.isEmpty, !request.system.contains(ModelRequest.referenceMarker) {
            request.system = [redacted(request.system), PersonalDetails.note].filter { !$0.isEmpty }.joined(separator: "\n\n")
        } else {
            let policy = [redacted(stable), PersonalDetails.note].filter { !$0.isEmpty }.joined(separator: "\n\n")
            request.system = [policy, ModelRequest.referenceMarker, redacted(reference)].filter { !$0.isEmpty }.joined(separator: "\n")
        }
        request.messages = request.messages.map { message in
            switch message {
            case .user(let parts):
                .user(parts.map { redact($0, with: redactor, matchers: matchers) })
            case .context(let parts):
                .context(parts.map { redact($0, with: redactor, matchers: matchers) })
            case .assistant(let text, let calls):
                .assistant(text: redacted(text), toolCalls: calls.map { ToolCall(id: $0.id, name: $0.name, arguments: $0.arguments.mapStrings(redacted)) })
            case .toolResult(let id, let parts, let isError):
                .toolResult(callID: id, content: parts.map { redact($0, with: redactor, matchers: matchers) }, isError: isError)
            }
        }
        return request
    }

    static func redact(_ part: ModelContentPart, with redactor: Redactor, matchers: NameMatchers) -> ModelContentPart {
        guard case .text(let text) = part else { return part }
        return .text(redactor.redact(text, matchers: matchers))
    }

    static func restoring(_ events: AsyncThrowingStream<ModelEvent, Error>, with redactor: Redactor) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                var text = RestoringText(redactor: redactor), arguments: [String: RestoringArguments] = [:]
                do {
                    for try await event in events {
                        switch event {
                        case .textDelta(let chunk):
                            let ready = text.feed(chunk)
                            if !ready.isEmpty { continuation.yield(.textDelta(ready)) }
                        case .toolCallPart(let id, let name, let json):
                            let ready = arguments[id, default: RestoringArguments(redactor: redactor)].feed(json)
                            if !ready.isEmpty { continuation.yield(.toolCallPart(id: id, name: name, json: ready)) }
                        case .toolCall(let call):
                            let held = text.flush()
                            if !held.isEmpty { continuation.yield(.textDelta(held)) }
                            continuation.yield(.toolCall(ToolCall(id: call.id, name: call.name, arguments: redactor.restore(call.arguments))))
                        default:
                            let held = text.flush()
                            if !held.isEmpty { continuation.yield(.textDelta(held)) }
                            continuation.yield(event)
                        }
                    }
                    let held = text.flush()
                    if !held.isEmpty { continuation.yield(.textDelta(held)) }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

extension RouteDecision {
    public func hidingPersonalDetails(with vaults: RedactionVaults) -> RouteDecision {
        guard !provider.capabilities.contains(.local), provider.id != .apple else { return self }
        return RouteDecision(provider: RedactingProvider(base: provider, vaults: vaults), explanation: explanation)
    }
}

public extension ModelProvider {
    func hidingPersonalDetails(with vaults: RedactionVaults) -> any ModelProvider {
        RedactingProvider(base: self, vaults: vaults)
    }
}
