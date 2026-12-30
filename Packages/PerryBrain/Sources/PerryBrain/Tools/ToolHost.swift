import Foundation
import OSLog
import PerryCore

/// A known block or a possible effect stops the loop before it can try another way.
public protocol ToolEffectError: Error {
    var needsReconciliation: Bool { get }
    var blockedReason: String? { get }
}

public extension ToolEffectError {
    var blockedReason: String? { nil }
}

public struct ToolResult: Sendable, Equatable {
    public var callID: String
    public var content: [ModelContentPart]
    public var isError: Bool
    private(set) var stopReason: String?
    /// The model has gone on as before after being told that it gets nowhere, so another one may have to take over.
    public var isStuck = false
    /// Nothing more can come of this, whoever goes on. All that is left is to tell the user how it turned out.
    public var isOver = false

    public init(callID: String, content: [ModelContentPart], isError: Bool = false) {
        self.callID = callID
        self.content = content
        self.isError = isError
    }

    public static func unresolved(_ callID: String, _ message: String) -> ToolResult {
        stopped(callID, message, reason: "I sent the action but couldn’t confirm the result. Check the app before trying again.")
    }

    fileprivate static func stopped(_ id: String, _ message: String, reason: String) -> ToolResult {
        var result = text(id, message, isError: true)
        result.stopReason = reason
        return result
    }

    public static func text(_ callID: String, _ text: String, isError: Bool = false) -> ToolResult {
        ToolResult(callID: callID, content: [.text(text)], isError: isError)
    }
}

public enum ToolApproval: Sendable, Equatable {
    case denied, approvedOnce, approvedTyped
}

/// One dispatch owns this permit. Invalidating it never waits for an application or an actor hop.
final class DispatchPermit: Sendable {
    private typealias Wake = @Sendable () -> Void
    private let listeners = OSAllocatedUnfairLock<[UUID: Wake]?>(initialState: [:])
    private let deadline = ContinuousClock.now + .seconds(300)
    var active: Bool { listeners.withLock { $0 != nil } && ContinuousClock.now < deadline }

    func revoke() {
        let waiting = listeners.withLock {
            let current = $0
            $0 = nil
            return current
        }
        waiting?.values.forEach { $0() }
    }

    func observe(_ wake: @escaping @Sendable () -> Void) -> @Sendable () -> Void {
        let id = UUID()
        let live = listeners.withLock { callbacks in
            guard callbacks != nil, ContinuousClock.now < deadline else { return false }
            callbacks?[id] = wake
            return true
        }
        if !live { wake() }
        return { [weak self] in self?.listeners.withLock { $0?[id] = nil } }
    }
}

public struct ToolContext: Sendable {
    var permit: DispatchPermit?
    public var allowsDispatch: Bool { !Task.isCancelled && permit?.active != false }
    /// Wake a parked operation on Pause, Stop or a correction. The returned closure unregisters it.
    public func onRevocation(_ wake: @escaping @Sendable () -> Void) -> @Sendable () -> Void {
        if let permit { return permit.observe(wake) }
        return {}
    }

    public static var mayDispatch: Bool { current?.allowsDispatch ?? !Task.isCancelled }
    public static func requireDispatch() throws {
        guard mayDispatch else { throw CancellationError() }
    }

    public let runID: UUID
    public var surface: ToolSurface
    public var threadID: String?
    public var redConfirmed: Bool
    public var approve: (@Sendable (ToolCall, ToolSpec) async -> ToolApproval)?
    public private(set) var approvalScope: ToolApprovalScope?

    fileprivate func preparing(_ scope: ToolApprovalScope?) -> Self {
        var copy = self
        copy.approvalScope = scope
        return copy
    }
    public var unattended: Bool
    /// True only when the model had seen every earlier result before it wrote this call.
    public internal(set) var sawLatestResult = false
    /// The same, for a provider that runs the calls itself and sees when each one arrives.
    @TaskLocal static var arrivedAfterLatestResult = false
    /// What the tool that is running was given, for code below it that has to ask the user something.
    @TaskLocal public static var current: ToolContext?
    /// Set when the model is still writing the call. Its arguments are then in here and not in the call.
    public internal(set) var draft: ToolDraft?
    /// Takes the result as it looks so far, while the tool makes sure of it. The model is asked at once, and what it answers is used
    /// only when this turns out to be the result.
    public var preview: (@Sendable (ToolResult) -> Void)?
    /// True while the model thinks about this result, given to `preview`, and hasn't begun to answer. Until then the tool can go on
    /// watching at no cost, and return another result if this one stops being true.
    public var isPondering: (@Sendable (ToolResult) async -> Bool)?
    public internal(set) var checkContinuation: @Sendable () async throws -> Void = { try Task.checkCancellation() }

    public init(
        surface: ToolSurface,
        runID: UUID = UUID(),
        threadID: String? = nil,
        redConfirmed: Bool = false,
        approve: (@Sendable (ToolCall, ToolSpec) async -> ToolApproval)? = nil,
        unattended: Bool = false
    ) {
        self.runID = runID
        self.surface = surface
        self.threadID = threadID
        self.redConfirmed = redConfirmed
        self.approve = approve
        self.unattended = unattended
    }
}

public enum ToolHostError: Error, Sendable, Equatable, LocalizedError {
    case cancelled
    case unknownTool(String)
    case surfaceDenied(name: String, surface: ToolSurface)
    case schemaViolation(name: String, detail: String)
    case confirmationRequired(name: String, tier: TrustTier)
    case approvalDenied(name: String)

    public var errorDescription: String? {
        switch self {
        case .cancelled: return "The task was stopped before this action ran."
        case .unknownTool(let name): return "unknown tool: \(name)"
        case .surfaceDenied(let name, let surface): return "\(name) is not allowed on \(surface.rawValue)"
        case .schemaViolation(let name, let detail): return "\(name): invalid arguments — \(detail)"
        case .confirmationRequired(let name, let tier): return "\(name) needs \(tier.rawValue) confirmation"
        case .approvalDenied(let name): return "\(name) was not approved"
        }
    }
}

public protocol ToolExecutor: Sendable {
    var spec: ToolSpec { get }
    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult
}

/// A read-only preview and the identity it describes, held across the permission prompt.
public struct ToolApprovalScope: Sendable {
    public let detail: String
    public let validate: @Sendable () async throws -> Void

    public init(detail: String, validate: @escaping @Sendable () async throws -> Void) {
        self.detail = detail
        self.validate = validate
    }
}

public protocol ScopedToolExecutor: ToolExecutor {
    func scope(for call: ToolCall, context: ToolContext) async throws -> ToolApprovalScope
}

public final class PerryToolHost: Sendable {
    private let executors: [String: any ToolExecutor]
    private let logger = Logger(subsystem: "ai.perry.brain", category: "tool-host")

    public init(executors: [any ToolExecutor]) {
        var byName: [String: any ToolExecutor] = [:]
        for executor in executors {
            byName[executor.spec.name] = executor
        }
        self.executors = byName
    }

    public func spec(named name: String) -> ToolSpec? {
        executors[name]?.spec
    }

    public func specs(for surface: ToolSurface) -> [ToolSpec] {
        executors.values.map(\.spec)
            .filter { $0.isOffered(on: surface) && ToolGate.allows($0.name, on: surface) }
            .sorted { $0.name < $1.name }
    }

    /// Browser reads can attach to a tab and replace the shared session for the run.
    public func canRunWithoutConsentOrSideEffects(_ call: ToolCall, context: ToolContext) -> Bool {
        guard let spec = executors[call.name]?.spec,
              spec.readOnly, !spec.name.hasPrefix("browser."),
              spec.tier == .green || spec.tier == .yellow,
              spec.isOffered(on: context.surface),
              ToolGate.allows(call.name, on: context.surface) else { return false }
        return Self.validate(call.arguments, against: spec.inputSchema) == nil
    }

    /// The list to read the steps from, when this tool may start before its call is finished.
    func draftedList(of name: String, context: ToolContext) -> String? {
        guard !context.unattended, let tool = executors[name] as? any DraftedToolExecutor, [.green, .yellow].contains(tool.spec.tier),
              tool.spec.isOffered(on: context.surface), ToolGate.allows(name, on: context.surface) else { return nil }
        return type(of: tool).draftedList
    }

    public func handle(_ call: ToolCall, context: ToolContext) async -> ToolResult {
        func fail(_ error: ToolHostError) -> ToolResult {
            .text(call.id, error.localizedDescription, isError: true)
        }
        guard context.allowsDispatch else { return fail(.cancelled) }
        guard let executor = executors[call.name] else {
            return fail(.unknownTool(call.name))
        }
        let spec = executor.spec
        if let rejection = ToolGate.check(call, on: context.surface) {
            return fail(.surfaceDenied(name: rejection.toolName, surface: rejection.surface))
        }
        guard spec.isOffered(on: context.surface) else {
            return fail(.surfaceDenied(name: call.name, surface: context.surface))
        }
        if context.draft == nil, let detail = Self.validate(call.arguments, against: spec.inputSchema) {
            return fail(.schemaViolation(name: call.name, detail: detail))
        }
        let approved: ToolContext
        switch spec.tier {
        case .green, .yellow:
            approved = context
        case .orange, .red:
            guard let approve = context.approve else {
                return fail(.confirmationRequired(name: call.name, tier: spec.tier))
            }
            do {
                let scope = try await (executor as? any ScopedToolExecutor)?.scope(for: call, context: context)
                approved = context.preparing(scope)
            } catch {
                return .text(call.id, error.localizedDescription, isError: true)
            }
            let pending = Task {
                guard approved.allowsDispatch else { return ToolApproval.denied }
                return await ToolContext.$current.withValue(approved) { await approve(call, spec) }
            }
            let remove = context.onRevocation { pending.cancel() }
            defer { remove() }
            let approval = await withTaskCancellationHandler { await pending.value } onCancel: { pending.cancel() }
            guard !pending.isCancelled, approved.allowsDispatch else { return fail(.cancelled) }
            let typed = approval == .approvedTyped || (approval == .approvedOnce && context.redConfirmed)
            guard approval != .denied, spec.tier == .orange || typed else {
                return fail(approval == .denied
                    ? .approvalDenied(name: call.name)
                    : .confirmationRequired(name: call.name, tier: spec.tier))
            }
        }
        guard context.allowsDispatch else { return fail(.cancelled) }
        do {
            try await approved.checkContinuation()
            try await approved.approvalScope?.validate()
            guard approved.allowsDispatch else { return fail(.cancelled) }
            return try await ToolContext.$current.withValue(approved) { try await executor.run(call, context: approved) }
        } catch {
            logger.warning("tool \(call.name, privacy: .public) failed: \(error.localizedDescription, privacy: .public)")
            let message = "\(call.name) failed: \(error.localizedDescription)"
            if let effect = error as? any ToolEffectError {
                if effect.needsReconciliation { return .unresolved(call.id, message) }
                if let reason = effect.blockedReason { return .stopped(call.id, message, reason: reason) }
            }
            return .text(call.id, message, isError: true)
        }
    }

    public static func validate(_ arguments: JSONValue, against schema: JSONValue) -> String? {
        guard let type = schema["type"]?.stringValue ?? (schema["properties"] != nil ? "object" : nil) else {
            return nil
        }
        return validateValue(arguments, schema, path: "arguments", expectedType: type)
    }

    private static func validateValue(_ value: JSONValue, _ schema: JSONValue, path: String, expectedType: String) -> String? {
        if let allowed = schema["enum"]?.arrayValue,
           !allowed.contains(where: { $0 == value }) {
            return "\(path): not in enum"
        }
        switch expectedType {
        case "object":
            guard case .object(let object) = value else { return "\(path): expected object" }
            let properties = schema["properties"]?.objectValue ?? [:]
            for required in schema["required"]?.arrayValue?.compactMap(\.stringValue) ?? [] {
                guard object[required] != nil || properties[required]?["default"] != nil else { return "\(path): missing required key \"\(required)\"" }
            }
            let rejectsUnknownKeys = schema["additionalProperties"].map { $0 == .bool(false) } ?? (schema["properties"] != nil)
            for key in object.keys where rejectsUnknownKeys && properties[key] == nil {
                return "\(path): unknown key \"\(key)\""
            }
            for (key, child) in object {
                guard let childSchema = properties[key] else { continue }
                if let childType = childSchema["type"]?.stringValue ?? (childSchema["properties"] != nil ? "object" : nil),
                   let detail = validateValue(child, childSchema, path: "\(path).\(key)", expectedType: childType) {
                    return detail
                }
                if childSchema["type"] == nil, let allowed = childSchema["enum"]?.arrayValue,
                   !allowed.contains(where: { $0 == child }) {
                    return "\(path).\(key): not in enum"
                }
            }
            return nil
        case "array":
            guard case .array = value else { return "\(path): expected array" }
            if let items = schema["items"], let itemType = items["type"]?.stringValue {
                for (index, child) in value.arrayValue!.enumerated() {
                    if let detail = validateValue(child, items, path: "\(path)[\(index)]", expectedType: itemType) {
                        return detail
                    }
                }
            }
            return nil
        case "string":
            return value.stringValue == nil ? "\(path): expected string" : nil
        case "integer":
            if case .number(let d) = value, d == d.rounded() { return nil }
            return "\(path): expected integer"
        case "number":
            if case .number = value { return nil }
            return "\(path): expected number"
        case "boolean":
            return value.boolValue == nil ? "\(path): expected boolean" : nil
        default:
            return nil
        }
    }
}
