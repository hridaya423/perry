import Foundation
import PerryCore

public struct ModelCapabilities: OptionSet, Sendable, Hashable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let vision = Self(rawValue: 1 << 0)
    public static let tools = Self(rawValue: 1 << 1)
    public static let streaming = Self(rawValue: 1 << 2)
    public static let local = Self(rawValue: 1 << 4)
    /// Says where something is in a picture on a scale of 0 to 1000 across and down. Asked for pixels it mixes the two up.
    public static let pointsInThousandths = Self(rawValue: 1 << 5)
    /// Finds a thing in a picture well when that is all it is asked, and often misses it by far in a request that has tools.
    public static let losesAimWithTools = Self(rawValue: 1 << 6)
}

public enum ModelTier: String, Sendable, Codable {
    case fast, deep
}

public struct ProviderID: RawRepresentable, Hashable, Sendable, Codable, ExpressibleByStringLiteral, CustomStringConvertible {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }
    public init(stringLiteral value: String) { self.rawValue = value }
    public var description: String { rawValue }
}

extension ProviderID {
    public static let codex: ProviderID = "codex"
    public static let openAI: ProviderID = "openai"
    public static let anthropic: ProviderID = "anthropic"
    public static let gemini: ProviderID = "gemini"
    public static let openRouter: ProviderID = "openrouter"
    public static let local: ProviderID = "local"
    public static let apple: ProviderID = "apple"
    public static let claudeCode: ProviderID = "claude-code"
    public static let antigravity: ProviderID = "acp.agy"

    public var displayName: String {
        switch self {
        case .codex: "ChatGPT"
        case .local: "Your local model"
        case .apple: "Apple Intelligence"
        case .claudeCode: "Claude Code"
        default: ProviderPreset.preset(id: rawValue)?.name ?? rawValue
        }
    }
}

public enum ModelContentPart: Sendable, Equatable {
    case text(String)
    case image(data: Data, mimeType: String)
}

public enum ModelMessage: Sendable, Equatable {
    case user([ModelContentPart])
    /// What Perry knows about this moment, such as what is on the screen. It goes with the current question and is
    /// never the user's words. HTTP services receive it as a user message of its own.
    case context([ModelContentPart])
    case assistant(text: String, toolCalls: [ToolCall])
    case toolResult(callID: String, content: [ModelContentPart], isError: Bool)
}

public struct ToolSpec: Sendable, Equatable {
    public let name: String
    public private(set) var description: String
    /// For a model that `losesAimWithTools`.
    private let descriptionInWords: String?
    public let inputSchema: JSONValue
    public let tier: TrustTier
    public let surfaces: Set<ToolSurface>
    public let readOnly: Bool
    public let requiredCapabilities: ModelCapabilities
    public init(
        name: String,
        description: String,
        descriptionInWords: String? = nil,
        inputSchema: JSONValue,
        tier: TrustTier = .green,
        surfaces: Set<ToolSurface> = [.talk, .guide, .agent],
        readOnly: Bool = false,
        requiredCapabilities: ModelCapabilities = [.tools]
    ) {
        self.name = name
        self.description = description
        self.descriptionInWords = descriptionInWords
        self.inputSchema = inputSchema
        self.tier = tier
        self.surfaces = surfaces
        self.readOnly = readOnly
        self.requiredCapabilities = requiredCapabilities.union(.tools)
    }

    func told(to capabilities: ModelCapabilities) -> Self {
        guard capabilities.contains(.losesAimWithTools), let descriptionInWords else { return self }
        var spec = self
        spec.description = descriptionInWords
        return spec
    }
}

public struct ToolCall: Sendable, Equatable {
    public let id: String
    public let name: String
    public let arguments: JSONValue
    public init(id: String, name: String, arguments: JSONValue) {
        self.id = id
        self.name = name
        self.arguments = arguments
    }
}

public struct ModelRequest: Sendable, Equatable {
    public var system: String
    public var messages: [ModelMessage]
    public var tools: [ToolSpec]
    public var tier: ModelTier
    public var maxOutputTokens: Int
    public var conversationKey: String?
    /// Asks the service not to think first, where the model family supports it.
    public var minimalReasoning: Bool
    var needsAuthErrorBody = true

    public init(
        system: String = "",
        messages: [ModelMessage],
        tools: [ToolSpec] = [],
        tier: ModelTier = .fast,
        maxOutputTokens: Int = 4096,
        conversationKey: String? = nil,
        minimalReasoning: Bool = false
    ) {
        self.system = system
        self.messages = messages
        self.tools = tools
        self.tier = tier
        self.maxOutputTokens = maxOutputTokens
        self.conversationKey = conversationKey
        self.minimalReasoning = minimalReasoning
    }
}

public enum ModelStopReason: Sendable, Equatable {
    case endTurn, toolUse, maxTokens, cancelled, other(String)
}

public enum ModelEvent: Sendable, Equatable {
    case textDelta(String)
    /// The next piece of a call's arguments, as JSON. The whole call follows in `toolCall`.
    case toolCallPart(id: String, name: String, json: String)
    case toolCall(ToolCall)
    /// A provider that runs tools itself has given up on a call it was writing.
    case toolCallDropped(id: String)
    case usage(inputTokens: Int, outputTokens: Int)
    case done(ModelStopReason)
}

public struct ModelProviderError: Error, Equatable, LocalizedError {
    public enum Kind: Equatable {
        case notConfigured, unauthenticated, rateLimited(resetAt: Date?), http(Int), network, malformed, unavailable, cancelled
    }
    public let kind: Kind
    public let provider: ProviderID
    public let message: String

    public init(kind: Kind, provider: ProviderID, message: String) {
        self.kind = kind
        self.provider = provider
        self.message = message
    }

    public var errorDescription: String? { message }
}

public protocol ModelProvider: Sendable {
    var id: ProviderID { get }
    var displayName: String { get }
    var capabilities: ModelCapabilities { get }
    var executesTools: Bool { get }
    /// A provider that runs tools itself, yet reports the first call of each reply as `toolCallPart` while writing it,
    /// and runs it under the same id.
    var streamsToolCalls: Bool { get }
    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error>
    func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error>
    /// `overlaps` answers whether a call is an authorized read that may run beside other reads. A provider that
    /// executes tools itself starts such calls together and keeps every other call behind a barrier.
    func stream(
        _ request: ModelRequest,
        executeTool: @escaping ToolExecutionHandler,
        overlaps: @escaping ToolOverlapPredicate
    ) -> AsyncThrowingStream<ModelEvent, Error>
    func warm() async
    /// Gets ready to answer a request like this one, whose words are still being spoken.
    func prepare(for request: ModelRequest) async
    func contextWindow(for tier: ModelTier) async throws -> Int?
}

public typealias ToolExecutionHandler = @Sendable (ToolCall) async throws -> ToolResult
public typealias ToolOverlapPredicate = @Sendable (ToolCall) -> Bool

extension ModelProvider {
    public var executesTools: Bool { false }
    public var streamsToolCalls: Bool { false }
    public func prepare(for request: ModelRequest) async { await warm() }
    public func contextWindow(for tier: ModelTier) async throws -> Int? { nil }
    public func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
        stream(request)
    }
    public func stream(
        _ request: ModelRequest,
        executeTool: @escaping ToolExecutionHandler,
        overlaps: @escaping ToolOverlapPredicate
    ) -> AsyncThrowingStream<ModelEvent, Error> {
        stream(request, executeTool: executeTool)
    }
}

extension ModelRequest {
    /// A system prompt may end with this marker line followed by facts that change between turns (retrieved memory,
    /// profile). Everything before it is the stable policy. Providers that keep server-side threads send the
    /// facts as marked reference data instead of re-creating the thread.
    public static let referenceMarker = "<<perry-reference-data>>"

    public var stableSystem: String { splitSystem().stable }
    public var referenceData: String { splitSystem().reference }

    /// Splits at the first marker, so text after it can never promote itself into the stable policy.
    func splitSystem() -> (stable: String, reference: String) {
        guard let range = system.range(of: Self.referenceMarker) else { return (system, "") }
        let ws = CharacterSet.whitespacesAndNewlines
        return (
            String(system[..<range.lowerBound]).trimmingCharacters(in: ws),
            String(system[range.upperBound...]).trimmingCharacters(in: ws)
        )
    }
}

enum ModelContextError: LocalizedError {
    case invalidCapacity
    case requestTooLarge

    public var errorDescription: String? {
        switch self {
        case .invalidCapacity: "This brain reported a size I can’t use. Check its server settings."
        case .requestTooLarge: "That’s too long for this brain. Shorten your message or choose a brain that takes more text. Your conversation is saved."
        }
    }
}

extension ModelRequest {
    public func reservingOutput(in contextWindow: Int?) throws -> ModelRequest {
        guard let contextWindow else { return self }
        guard contextWindow > 0 else { throw ModelContextError.invalidCapacity }
        var request = self
        request.maxOutputTokens = min(maxOutputTokens, max(1, contextWindow / 4))
        let input = try textTokenEstimate()
        guard input <= contextWindow - request.maxOutputTokens else { throw ModelContextError.requestTooLarge }
        return request
    }

    func remainingInputBudget(in capacity: Int?) throws -> Int? {
        guard let capacity else { return nil }
        let request = try reservingOutput(in: capacity)
        let input = try request.textTokenEstimate()
        return capacity - request.maxOutputTokens - input
    }

    private func textTokenEstimate() throws -> Int {
        var size = system.utf8.count + 512
        for tool in tools {
            size += tool.name.utf8.count + tool.description.utf8.count + (try tool.inputSchema.data()).count + 64
        }
        for message in messages {
            size += 32
            let parts: [ModelContentPart]
            switch message {
            case .user(let content): parts = content
            case .assistant(let text, let calls):
                parts = [.text(text)]
                for call in calls {
                    size += call.id.utf8.count + call.name.utf8.count + (try call.arguments.data()).count + 32
                }
            case .toolResult(let id, let content, _):
                size += id.utf8.count
                parts = content
            case .context(let context):
                parts = context
            }
            for part in parts {
                switch part {
                case .text(let text): size += text.utf8.count
                case .image: break
                }
            }
        }
        return (size + 1) / 2
    }
}
