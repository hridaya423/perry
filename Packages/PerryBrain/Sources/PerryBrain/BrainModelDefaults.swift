import Foundation

public struct BrainModelDefaults: Sendable, Equatable {
    public var fast: String
    public var deep: String

    public init(fast: String, deep: String) {
        self.fast = fast
        self.deep = deep
    }

    /// The model families that were trained to.
    var pointsInThousandths: Bool { [fast, deep].allSatisfy { $0.contains(#/(?i)deepseek|qwen|gemini|hunyuan|\bhy\d/#) } }

    var losesAimWithTools: Bool { [fast, deep].contains { $0.contains(#/(?i)deepseek/#) } }

    public func model(for tier: ModelTier) -> String {
        switch tier {
        case .fast: return fast
        case .deep: return deep
        }
    }
}

public enum BrainModelCatalog {
    public static var openAI = BrainModelDefaults(fast: "gpt-5-mini", deep: "gpt-5")
    public static var anthropic = BrainModelDefaults(fast: "claude-haiku-5-5", deep: "claude-sonnet-5-5")
    public static var claudeCode = BrainModelDefaults(fast: "claude-sonnet-5-6", deep: "claude-sonnet-5-6")
    public static var gemini = BrainModelDefaults(fast: "gemini-2.5-flash", deep: "gemini-2.5-pro")
    public static var openRouter = BrainModelDefaults(fast: "openai/gpt-5-mini", deep: "openai/gpt-5")
    public static var codex = BrainModelDefaults(fast: "gpt-6-luna", deep: "gpt-6-luna")
}
