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
                        let server = try await open(for: request).server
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
            guard let (server, live, turn, file) = try? await open(for: request), !turn.refilled,
                  (try? await server.stream(request).reduce(into: (), { _, _ in })) != nil,
                  !Task.isCancelled, turn.earlier == 0, let file else { return }
            _ = await engine.holdSlot(turn) { await file.save(at: live) }
        }
    }

    func contextWindow(for tier: ModelTier) async throws -> Int? {
        LocalEngine.contextTokens
    }

    /// Takes a turn at the server, putting the saved instructions back first if it has nothing in its slot: it has just started, or has slept.
    private func open(for request: ModelRequest) async throws -> (server: HTTPModelProvider, live: LocalEngine.Endpoint, turn: LocalEngine.Turn, file: LocalPromptFile?) {
        let live = try await endpoint()
        let server = HTTPModelProvider(
            wire: .openAIChat,
            id: id, displayName: displayName, baseURL: live.baseURL.deletingLastPathComponent(),
            apiKeyProvider: { live.apiKey }, models: BrainModelDefaults(fast: "local", deep: "local"),
            capabilities: capabilities
        )
        let file = await engine.promptFile(system: request.system, tools: request.tools)
        var refill: (@Sendable (Bool) async -> Bool)?
        if let file, file.exists {
            refill = { [engine] isNew in
                if !isNew, await !live.isSleeping() { return false }
                if await file.restore(at: live) { return true }
                if !Task.isCancelled, await engine.drop(live) { file.discard() }
                return false
            }
        }
        let turn = await engine.takeTurn(at: live, refill: refill)
        // Nothing has been asked of a dropped server yet, so ask a new one. The file is gone, so this happens once.
        if await engine.dropped == live.apiKey { return try await open(for: request) }
        return (server, live, turn, file)
    }
}
