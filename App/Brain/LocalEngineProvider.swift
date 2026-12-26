import Foundation
import PerryBrain

struct LocalEngineProvider: ModelProvider {
    let id: ProviderID
    let displayName: String
    let capabilities: ModelCapabilities = [.tools, .vision, .streaming, .local]
    let engine: LocalEngine
    let endpoint: @Sendable () async throws -> LocalEngine.Endpoint

    init(rung: ModelRung, engine: LocalEngine, endpoint: @escaping @Sendable () async throws -> LocalEngine.Endpoint) {
        id = ProviderID(rawValue: "local.perry.\(rung.id)")
        displayName = "\(LocalModelList.modelName(rung)) (on this Mac)"
        self.engine = engine
        self.endpoint = endpoint
    }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    try await engine.withUse {
                        try Task.checkCancellation()
                        let server = try await server()
                        try Task.checkCancellation()
                        for try await event in server.stream(request) {
                            try Task.checkCancellation()
                            continuation.yield(event)
                        }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    func warm() async {
        _ = try? await endpoint()
    }

    /// Reads the instructions and tools now, so that the question only adds its own words.
    func prepare(for request: ModelRequest) async {
        var request = request
        request.maxOutputTokens = 1
        await engine.useIfFree { [request] in
            _ = try? await server().stream(request).reduce(into: ()) { _, _ in }
        }
    }

    func contextWindow(for tier: ModelTier) async throws -> Int? {
        LocalEngine.contextTokens
    }

    private func server() async throws -> HTTPModelProvider {
        let live = try await endpoint()
        return HTTPModelProvider(
            wire: .openAIChat,
            id: id, displayName: displayName, baseURL: live.baseURL.deletingLastPathComponent(),
            apiKeyProvider: { live.apiKey }, models: BrainModelDefaults(fast: "local", deep: "local"),
            capabilities: capabilities
        )
    }
}
