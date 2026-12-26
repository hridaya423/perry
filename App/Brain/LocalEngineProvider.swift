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
                        let (server, live, turn) = try await open()
                        if let file = await engine.promptFile(system: request.system, tools: request.tools) {
                            _ = await restore(file, at: live, turn)
                        }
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

    /// Reads the instructions and tools now, so that the question only adds its own words. Only they are sent, so only they
    /// can be in what a new server saves.
    func prepare(for request: ModelRequest) async {
        var request = request
        request.messages = [.user([.text("")])]
        request.maxOutputTokens = 1
        await engine.useIfFree { [request] in
            guard let (server, live, turn) = try? await open() else { return }
            let file = await engine.promptFile(system: request.system, tools: request.tools)
            if let file, await restore(file, at: live, turn) { return }
            guard (try? await server.stream(request).reduce(into: (), { _, _ in })) != nil,
                  !Task.isCancelled, turn.earlier == 0, let file else { return }
            _ = await engine.holdSlot(turn) { await file.save(at: live) }
        }
    }

    /// Puts the saved instructions back, if this server has nothing in its slot: it has just started, or has slept.
    private func restore(_ file: LocalPromptFile, at live: LocalEngine.Endpoint, _ turn: LocalEngine.Turn) async -> Bool {
        guard file.exists else { return false }
        if turn.earlier > 0, await !live.isSleeping() { return false }
        return await engine.holdSlot(turn) { await file.restore(at: live) }
    }

    func contextWindow(for tier: ModelTier) async throws -> Int? {
        LocalEngine.contextTokens
    }

    private func open() async throws -> (HTTPModelProvider, LocalEngine.Endpoint, LocalEngine.Turn) {
        let live = try await endpoint()
        let server = HTTPModelProvider(
            wire: .openAIChat,
            id: id, displayName: displayName, baseURL: live.baseURL.deletingLastPathComponent(),
            apiKeyProvider: { live.apiKey }, models: BrainModelDefaults(fast: "local", deep: "local"),
            capabilities: capabilities
        )
        return (server, live, await engine.takeTurn(at: live))
    }
}
