import AppKit
import Foundation
import PerryBrain
import PerryCore
import PerryGuide
import PerryRuntimes

@MainActor
final class BrainController: ObservableObject {
    enum ModelChoice: String, CaseIterable {
        case chatGPT, claudeCode, acp, direct, local

        var title: String {
            switch self {
            case .chatGPT: "ChatGPT"
            case .claudeCode: "Claude Code"
            case .acp: "Coding agent"
            case .direct: "API key"
            case .local: "On this Mac"
            }
        }
    }

    @Published private var selectedModel: ModelChoice
    var modelChoice: ModelChoice {
        get { selectedModel }
        set {
            guard acceptsSetup else { return }
            let changed = selectedModel != newValue
            selectedModel = newValue
            defaults.set(newValue.rawValue, forKey: PerryPreferences.$modelChoice.key)
            if changed {
                warmSelectedCodex()
                if newValue != .claudeCode { claudeCode?.dropSpares() }
            }
            if newValue != .acp { antigravity?.stop() }
        }
    }

    private static func savedChoice(in defaults: UserDefaults) -> ModelChoice {
        guard let raw = defaults.string(forKey: PerryPreferences.$modelChoice.key) else { return .chatGPT }
        return ModelChoice(rawValue: raw) ?? .local
    }
    @Published private(set) var isSigningIn = false
    @Published private(set) var signInError: String?
    @Published private(set) var account: CodexAccountStatus = .unknown
    @Published private(set) var localModels: [LocalModel] = []
    @Published private(set) var localChecks: [ProviderID: LocalCheckState] = [:]
    @Published private(set) var activeExplanation = ""
    @Published private(set) var profiles: [ModelProfile] = []
    @Published private(set) var activeProfileID: String?
    @Published private(set) var profileChecks: [String: ProfileCheckState] = [:]
    @Published private(set) var acpAgent: AcpAgent?
    @Published private(set) var setupStates = Dictionary(uniqueKeysWithValues: ModelChoice.allCases.map { ($0, SetupState.unchecked) })

    private let readCredential: (String) throws -> String?
    private let saveCredential: (String, String) throws -> Void
    private let deleteCredential: (String) throws -> Void
    private let profileStore: ModelProfileStore
    private let transport: any HTTPLineStreaming
    private let defaults: UserDefaults
    private var discoveryID = UUID()
    private let discoverLocalModels: (() async -> [LocalModel])?
    private let openAuthenticationURL: (URL) -> Bool
    private let codexFactory: () -> CodexAppServerProvider?
    private let installCodex: () async throws -> Void
    @Published private var isInstallingCodex = false
    private lazy var codex: CodexAppServerProvider? = codexFactory()
    var toolScopes: (any MCPScopeHost)?
    var bundledLocal: () -> LocalEngineProvider? = { nil }
    private lazy var claudeCode: ClaudeCodeProvider? = Self.makeClaudeCodeProvider(scopes: toolScopes, defaults: defaults)
    private var antigravity: AntigravityProvider?
    private var acceptsSetup = true
    private var setupGeneration = UUID()
    private var loginCleanupTask: Task<Void, Never>?
    private var loginTask: Task<Void, Never>?
    private var loginAttempt: UUID?
    private var loginID: String?
    private var cachedRouting: (configuration: RoutingConfiguration, router: ProviderRouter)?
    private var localCheckTasks: [ProviderID: Task<Void, Never>] = [:]
    private var profileCheckTasks: [String: Task<Void, Never>] = [:]

    enum LocalCheckState: Equatable {
        case checking
        case checked(LocalModel, ModelCapabilityProbe.Result)
        case failed(String)
    }

    enum ProfileCheckState: Equatable {
        case checking
        case checked(model: String, ModelCapabilityProbe.Result)
        case failed(String)
    }

    private struct RoutingConfiguration: Equatable {
        let profile: ModelProfile?
        let profileKey: String?
        let profileCapabilities: ModelCapabilities?
        let acpAgent: AcpAgent?
        let localModels: [LocalModel]
        let bundledLocalID: ProviderID?
        let localCapabilities: [ProviderID: ModelCapabilities]
        let appleAvailable: Bool
        let preference: [ProviderID]
    }

    init(
        readCredential: @escaping (String) throws -> String? = { try KeychainStore().readChecked(account: $0) },
        saveCredential: @escaping (String, String) throws -> Void = { try KeychainStore().save($0, account: $1) },
        deleteCredential: @escaping (String) throws -> Void = { try KeychainStore().deleteChecked(account: $0) },
        transport: any HTTPLineStreaming = URLSessionLineStreaming(),
        defaults: UserDefaults = .standard,
        discoverLocalModels: (() async -> [LocalModel])? = nil,
        codexFactory: (() -> CodexAppServerProvider?)? = nil,
        installCodex: @escaping () async throws -> Void = { try await CodexRuntime.install() },
        openAuthenticationURL: @escaping (URL) -> Bool = { NSWorkspace.shared.open($0) }
    ) {
        self.openAuthenticationURL = openAuthenticationURL
        self.installCodex = installCodex
        self.codexFactory = codexFactory ?? { Self.makeCodexProvider(defaults: defaults) }
        self.readCredential = readCredential
        self.saveCredential = saveCredential
        self.deleteCredential = deleteCredential
        self.transport = transport
        self.defaults = defaults
        self.profileStore = ModelProfileStore(defaults: defaults)
        self.discoverLocalModels = discoverLocalModels
        self.selectedModel = Self.savedChoice(in: defaults)
        reloadProfiles()
        acpAgent = defaults.data(forKey: PerryPreferences.$acpAgent.key).flatMap { try? JSONDecoder().decode(AcpAgent.self, from: $0) }
    }

    func setAcpAgent(_ agent: AcpAgent) {
        guard acceptsSetup, let data = try? JSONEncoder().encode(agent) else { return }
        defaults.set(data, forKey: PerryPreferences.$acpAgent.key)
        acpAgent = agent
        modelChoice = .acp
        if agent.id != AntigravityProvider.agentID { antigravity?.stop() }
    }

    var acpAgentAvailable: Bool { acpAgent?.executable() != nil }

    var redactionVaults: RedactionVaults?
    private var cachedQuick: (profile: ModelProfile, provider: any ModelProvider)?

    var hasSavedChoice: Bool { defaults.string(forKey: PerryPreferences.$modelChoice.key) != nil }

    var claudeCodeAvailable: Bool { claudeCode != nil }

    struct ModelOption: Hashable {
        let id: String?
        let title: String
    }

    static let claudeCodeModels = [
        ModelOption(id: nil, title: "Automatic"),
        ModelOption(id: "claude-haiku-5-5", title: "Haiku 5.5"),
        ModelOption(id: "claude-sonnet-5-6", title: "Sonnet 5.6"),
        ModelOption(id: "claude-sonnet-5-5", title: "Sonnet 5.5"),
        ModelOption(id: "claude-opus-5-5", title: "Opus 5.5"),
    ]

    static let chatGPTModels = [
        ModelOption(id: nil, title: "Automatic"),
        ModelOption(id: "gpt-6-luna", title: "gpt-6-luna"),
        ModelOption(id: "gpt-5.6-terra", title: "gpt-5.6-terra"),
    ]

    static let antigravityModels = [
        ModelOption(id: nil, title: "Claude Sonnet 5.5"),
        ModelOption(id: AntigravityProvider.geminiModel, title: "Gemini Helium"),
    ]

    var antigravityModel: String? {
        get { defaults.string(forKey: PerryPreferences.$antigravityModel.key) }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: PerryPreferences.$antigravityModel.key)
        }
    }

    var claudeCodeModel: String? {
        get { defaults.string(forKey: PerryPreferences.$claudeCodeModel.key) }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: PerryPreferences.$claudeCodeModel.key)
        }
    }

    var chatGPTModel: String? {
        get { defaults.string(forKey: PerryPreferences.$chatGPTModel.key) }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: PerryPreferences.$chatGPTModel.key)
        }
    }

    nonisolated static func models(chosen: String?, otherwise catalog: BrainModelDefaults) -> BrainModelDefaults {
        chosen.map { BrainModelDefaults(fast: $0, deep: $0) } ?? catalog
    }

    @discardableResult
    func refreshSetupStates(using catalog: RuntimeCatalog) async -> RuntimeSetupSnapshot {
        let snapshot = await catalog.currentSetup()
        guard acceptsSetup else { return snapshot }
        let email: String?
        if case .signedIn(let signedInEmail, _) = account { email = signedInEmail } else { email = nil }
        setupStates = snapshot.setupStates(chatGPTEmail: email, acpInstalled: acpAgentAvailable)
        return snapshot
    }

    var activeProfile: ModelProfile? {
        profiles.first { $0.id == activeProfileID } ?? profiles.first
    }

    func reloadProfiles() {
        profiles = profileStore.load()
        activeProfileID = profileStore.activeID
    }

    func addProfile(_ profile: ModelProfile, key: String?) throws {
        guard acceptsSetup else { return }
        if let key = key?.trimmingCharacters(in: .whitespacesAndNewlines), !key.isEmpty {
            try saveCredential(key, profile.keyAccount)
        }
        profiles.removeAll { $0.id == profile.id }
        profiles.append(profile)
        profileStore.save(profiles)
        setActiveProfile(profile.id)
    }

    func removeProfile(_ profile: ModelProfile) throws {
        guard acceptsSetup else { return }
        if !profiles.contains(where: { $0.id != profile.id && $0.keyAccount == profile.keyAccount }) {
            try deleteCredential(profile.keyAccount)
        }
        profiles.removeAll { $0.id == profile.id }
        profileStore.save(profiles)
        if quickProfileID == nil { cachedQuick = nil }
        profileChecks[profile.id] = nil
        if activeProfileID == profile.id {
            profileStore.activeID = profiles.first?.id
            activeProfileID = profiles.first?.id
        }
    }

    func setActiveProfile(_ id: String) {
        guard acceptsSetup, profiles.contains(where: { $0.id == id }) else { return }
        profileStore.activeID = id
        activeProfileID = id
        modelChoice = .direct
    }

    func hasCredential(_ profile: ModelProfile) -> Bool {
        ((try? readCredential(profile.keyAccount)) ?? nil)?.isEmpty == false
    }

    func checkProfile(_ profile: ModelProfile) {
        guard acceptsSetup, profileCheckTasks[profile.id] == nil else { return }
        profileChecks[profile.id] = .checking
        profileCheckTasks[profile.id] = Task { [weak self] in
            guard let self else { return }
            defer { self.profileCheckTasks[profile.id] = nil }
            do {
                let key = try self.readCredential(profile.keyAccount)
                let provider = profile.preset.makeProvider(
                    id: profile.providerID, displayName: profile.displayName, baseURL: profile.baseURL, key: key,
                    models: profile.models, capabilities: [.streaming, .vision, .tools], transport: self.transport
                )
                let result = try await Self.probe(provider)
                try Task.checkCancellation()
                guard self.profiles.contains(profile) else { self.profileChecks[profile.id] = nil; return }
                self.profileChecks[profile.id] = .checked(model: profile.model, result)
            } catch is CancellationError {
                self.profileChecks[profile.id] = nil
            } catch {
                self.profileChecks[profile.id] = .failed(error.localizedDescription)
            }
        }
    }

    private static func probe(_ provider: any ModelProvider) async throws -> ModelCapabilityProbe.Result {
        let (png, digits) = try probeImage()
        return try await ModelCapabilityProbe(provider: provider).run(image: png, expectedImageText: digits)
    }

    private static func probeImage() throws -> (png: Data, digits: String) {
        let digits = String(Int.random(in: 100000...999999))
        let image = NSImage(size: NSSize(width: 640, height: 180), flipped: false) { rect in
            NSColor.white.setFill()
            rect.fill()
            digits.draw(in: NSRect(x: 80, y: 30, width: 500, height: 120), withAttributes: [
                .font: NSFont.monospacedDigitSystemFont(ofSize: 96, weight: .bold),
                .foregroundColor: NSColor.black
            ])
            return true
        }
        guard let tiff = image.tiffRepresentation,
              let bitmap = NSBitmapImageRep(data: tiff),
              let png = bitmap.representation(using: .png, properties: [:]) else {
            throw CocoaError(.fileWriteUnknown)
        }
        return (png, digits)
    }

    func warmSelectedCodex() {
        guard acceptsSetup, modelChoice == .chatGPT, account != .signedOut, let codex else { return }
        Task.detached(priority: .userInitiated) { await codex.warm() }
    }

    private func refreshAccount(generation: UUID) async {
        guard acceptsSetup, setupGeneration == generation, modelChoice == .chatGPT, !Task.isCancelled else { return }
        let status = await codex?.account.status() ?? .unknown
        guard acceptsSetup, setupGeneration == generation, modelChoice == .chatGPT, !Task.isCancelled else { return }
        account = status
    }

    func refresh() async {
        guard acceptsSetup else { return }
        findInstalledBrains()
        let generation = setupGeneration
        async let accountRefresh: Void = refreshAccount(generation: generation)
        let id = UUID()
        discoveryID = id
        let discovered: [LocalModel]
        if let discoverLocalModels {
            discovered = await discoverLocalModels()
        } else {
            discovered = await LocalServerDiscovery().discover { models in
                await self.publishLocalModels(models, id: id, generation: generation, partial: true)
            }
        }
        publishLocalModels(discovered, id: id, generation: generation, partial: false)
        await accountRefresh
    }

    private func publishLocalModels(_ models: [LocalModel], id: UUID, generation: UUID, partial: Bool) {
        guard acceptsSetup, setupGeneration == generation, discoveryID == id, !Task.isCancelled else { return }
        guard !partial || localModels.isEmpty else { return }
        localModels = models
        localChecks = localChecks.filter { id, state in
            guard localModels.contains(where: { $0.id == id }) else { return false }
            if case .checked(let model, _) = state { return localModels.contains(model) }
            return true
        }
        for check in savedLocalChecks where localChecks[check.model.id] == nil && localModels.contains(check.model) {
            localChecks[check.model.id] = .checked(check.model, check.result)
        }
    }

    func checkLocalModel(_ model: LocalModel) {
        guard acceptsSetup, localModels.contains(model), localCheckTasks[model.id] == nil else { return }
        localChecks[model.id] = .checking
        localCheckTasks[model.id] = Task { [weak self] in
            guard let self else { return }
            defer { self.localCheckTasks[model.id] = nil }
            do {
                let result = try await Self.probe(self.localProvider(model, capabilities: [.streaming, .vision, .tools]))
                try Task.checkCancellation()
                guard self.localModels.contains(model) else { self.localChecks[model.id] = nil; return }
                self.localChecks[model.id] = .checked(model, result)
                self.savedLocalChecks = self.savedLocalChecks.filter { $0.model.id != model.id } + [SavedLocalCheck(model: model, result: result)]
            } catch is CancellationError {
                self.localChecks[model.id] = nil
            } catch {
                self.localChecks[model.id] = .failed(error.localizedDescription)
            }
        }
    }

    private struct SavedLocalCheck: Codable {
        let model: LocalModel
        let result: ModelCapabilityProbe.Result
    }

    private var savedLocalChecks: [SavedLocalCheck] {
        get { defaults.data(forKey: PerryPreferences.$localChecks.key).flatMap { try? JSONDecoder().decode([SavedLocalCheck].self, from: $0) } ?? [] }
        set { defaults.set(try? JSONEncoder().encode(newValue), forKey: PerryPreferences.$localChecks.key) }
    }

    func cancelLocalCheck(_ model: LocalModel) {
        localCheckTasks[model.id]?.cancel()
    }

    func closeAdmission() {
        acceptsSetup = false
        setupGeneration = UUID()
        cancelSignIn()
        for task in localCheckTasks.values { task.cancel() }
        for task in profileCheckTasks.values { task.cancel() }
    }

    func reloadPreferences() {
        selectedModel = Self.savedChoice(in: defaults)
        reloadProfiles()
    }

    var onDeviceRouteAvailable: Bool {
        if bundledLocal() != nil { return true }
        if #available(macOS 26, *), AppleFoundationModelProvider.isAvailable { return true }
        return localChecks.values.contains {
            if case .checked(_, let result) = $0 { return result.text == .passed }
            return false
        }
    }

    var localTaskCapable: Bool {
        bundledLocal() != nil || localChecks.values.contains {
            if case .checked(_, let result) = $0 { return result.text == .passed && result.capabilities.contains(.tools) }
            return false
        }
    }

    func reopenAdmission() {
        findInstalledBrains()
        acceptsSetup = true
    }

    /// Codex and Claude Code belong to the Mac, not to Perry, so either can be installed while Perry is running.
    private func findInstalledBrains() {
        if codex == nil {
            codex = codexFactory()
            if codex != nil { cachedRouting = nil }
        }
        if claudeCode == nil {
            claudeCode = Self.makeClaudeCodeProvider(scopes: toolScopes, defaults: defaults)
            if claudeCode != nil { cachedRouting = nil }
        }
    }

    var signInProgress: String { isInstallingCodex ? "Installing Codex…" : "Waiting for sign-in…" }

    func stopSetup() async {
        closeAdmission()
        let tasks = Array(localCheckTasks.values) + Array(profileCheckTasks.values)
        await codex?.shutdown()
        await loginCleanupTask?.value
        loginCleanupTask = nil
        for task in tasks { await task.value }
        codex = nil
        claudeCode?.dropSpares()
        antigravity?.stop()
        cachedRouting = nil
        account = .unknown
        localModels = []
        localChecks = [:]
        profileChecks = [:]
        signInError = nil
        activeExplanation = ""
    }

    func router(preference: [ProviderID] = [], scope: ModelChoice? = nil) throws -> ProviderRouter {
        guard acceptsSetup else { throw CancellationError() }
        let usesDirect = scope == nil || scope == .direct
        let profile = usesDirect ? activeProfile : nil
        let usesLocal = scope == nil || scope == .local
        let bundled = usesLocal ? bundledLocal() : nil
        let profileKey = try profile.flatMap { try readCredential($0.keyAccount) }
        let appleAvailable: Bool
        if usesLocal, #available(macOS 26, *) {
            appleAvailable = AppleFoundationModelProvider.isAvailable
        } else {
            appleAvailable = false
        }
        let profileCapabilities = profile.flatMap { profile -> ModelCapabilities? in
            guard case .checked(let model, let result) = profileChecks[profile.id], model == profile.model,
                  result.text == .passed else { return nil }
            return result.capabilities
        }
        let configuration = RoutingConfiguration(
            profile: profile, profileKey: profileKey, profileCapabilities: profileCapabilities,
            acpAgent: scope == nil || scope == .acp ? acpAgent : nil, localModels: usesLocal ? localModels : [],
            bundledLocalID: bundled?.id,
            localCapabilities: localChecks.compactMapValues { state in
                if case .checked(_, let result) = state, result.text == .passed { return result.capabilities }
                return nil
            },
            appleAvailable: appleAvailable, preference: preference
        )
        if let cachedRouting, cachedRouting.configuration == configuration { return cachedRouting.router }
        let router = ProviderRouter(providers: [bundled].compactMap { $0 } + providers(configuration), preference: preference)
        cachedRouting = (configuration, router)
        return router
    }

    func route(_ requirement: RouteRequirement) async throws -> RouteDecision {
        let choice = modelChoice
        var requirement = requirement
        findInstalledBrains()
        switch choice {
        case .chatGPT:
            guard account != .signedOut, codex != nil else {
                throw ModelProviderError(kind: .notConfigured, provider: .codex, message: PromptAssembler.noBrainAnswer)
            }
            requirement.providerID = .codex
        case .acp:
            guard let acpAgent, acpAgentAvailable else {
                throw ModelProviderError(kind: .notConfigured, provider: "settings", message: "Choose an installed coding agent in Settings > Brain.")
            }
            requirement.providerID = ProviderID(rawValue: "acp.\(acpAgent.id)")
        case .claudeCode:
            guard claudeCode != nil else {
                throw ModelProviderError(kind: .notConfigured, provider: .claudeCode, message: "Install Claude Code and sign in, then choose it again in Settings.")
            }
            requirement.providerID = .claudeCode
        case .direct:
            guard let profile = activeProfile else {
                throw ModelProviderError(kind: .notConfigured, provider: "settings", message: "Add your API key and choose a brain in Settings > Brain.")
            }
            requirement.providerID = profile.providerID
        case .local:
            requirement.providerID = nil
            requirement.capabilities.insert(.local)
        }
        let decision = try await router(scope: choice).route(requirement)
        activeExplanation = decision.explanation
        guard defaults.bool(forKey: PerryPreferences.$hidePersonalDetails.key), let redactionVaults else { return decision }
        return decision.hidingPersonalDetails(with: redactionVaults)
    }

    var quickProfileID: String? {
        get { defaults.string(forKey: PerryPreferences.$quickModelProfile.key).flatMap { id in profiles.contains { $0.id == id } ? id : nil } }
        set {
            objectWillChange.send()
            // Pictures were allowed for the old service, not this one.
            if newValue != quickProfileID { defaults.set(false, forKey: PerryPreferences.$quickPictures.key) }
            defaults.set(newValue, forKey: PerryPreferences.$quickModelProfile.key)
            cachedQuick = nil
        }
    }

    var quickPicturesAllowed: Bool {
        get { defaults.bool(forKey: PerryPreferences.$quickPictures.key) }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: PerryPreferences.$quickPictures.key)
        }
    }

    /// Nil unless the user separately allowed window pictures. Choosing a service for button names is not enough.
    func quickEyes() -> (any ModelProvider)? {
        quickPicturesAllowed ? quickProvider() : nil
    }

    /// Nil unless the user chose a service for quick clicks. Button names never go to a service picked by default.
    func quickProvider() -> (any ModelProvider)? {
        guard acceptsSetup, let id = quickProfileID, let profile = profiles.first(where: { $0.id == id }) else { return nil }
        let provider: any ModelProvider
        if let cachedQuick, cachedQuick.profile == profile {
            provider = cachedQuick.provider
        } else {
            guard let made = makeProvider(profile, capabilities: [.streaming]) else { return nil }
            provider = made
            cachedQuick = (profile, provider)
        }
        guard defaults.bool(forKey: PerryPreferences.$hidePersonalDetails.key), let redactionVaults else { return provider }
        return provider.hidingPersonalDetails(with: redactionVaults)
    }

    /// "chatGPT", "claudeCode" or the id of a profile. Nil means the brain that is stuck gets time to think, and nothing goes to another service.
    var helperID: String? {
        get { defaults.string(forKey: PerryPreferences.$helperBrain.key).flatMap { id in helpers.contains { $0.id == id } ? id : nil } }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: PerryPreferences.$helperBrain.key)
        }
    }

    /// The other brains the user has connected.
    var helpers: [(id: String, name: String)] {
        let chosen = defaults.string(forKey: PerryPreferences.$helperBrain.key)
        var found: [(id: String, name: String)] = []
        for choice in [ModelChoice.chatGPT, .claudeCode] where choice != modelChoice {
            if case .ready? = setupStates[choice] { found.append((choice.rawValue, choice.title)) } else if choice.rawValue == chosen { found.append((choice.rawValue, choice.title)) }
        }
        return found + profiles.filter { modelChoice != .direct || $0.id != activeProfile?.id }.map { ($0.id, "\($0.displayName): \(($0.models.deep as NSString).lastPathComponent)") }
    }

    /// Who takes over a task that is getting nowhere.
    func helper() async -> (provider: any ModelProvider, tier: ModelTier)? {
        guard acceptsSetup else { return nil }
        let provider: any ModelProvider
        switch helperID {
        case nil:
            guard let same = try? await route(RouteRequirement(capabilities: [.streaming], tier: .deep)).provider else { return nil }
            return (same, .deep)
        case ModelChoice.chatGPT.rawValue:
            guard let codex else { return nil }
            provider = codex
        case ModelChoice.claudeCode.rawValue:
            guard let claudeCode else { return nil }
            provider = claudeCode
        case let id?:
            guard let profile = profiles.first(where: { $0.id == id }), let made = makeProvider(profile, capabilities: [.vision, .tools, .streaming]) else { return nil }
            provider = made
        }
        guard defaults.bool(forKey: PerryPreferences.$hidePersonalDetails.key), let redactionVaults else { return (provider, .deep) }
        return (provider.hidingPersonalDetails(with: redactionVaults), .deep)
    }

    private func makeProvider(_ profile: ModelProfile, capabilities: ModelCapabilities) -> (any ModelProvider)? {
        let key = (try? readCredential(profile.keyAccount))?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !profile.preset.keyRequired || key?.isEmpty == false else { return nil }
        return profile.preset.makeProvider(
            id: profile.providerID, displayName: profile.displayName, baseURL: profile.baseURL, key: key,
            models: profile.models, capabilities: capabilities, transport: transport
        )
    }

    /// The brain that lists the steps of a simple request: the fast one if there is one, else the one that would do the whole
    /// request anyway. A model on this Mac is too slow to be worth asking first.
    func planner() async -> (any ModelProvider)? {
        if let quick = quickProvider() { return quick }
        guard modelChoice != .local, modelChoice != .acp else { return nil }
        return try? await route(RouteRequirement(capabilities: [.streaming], tier: .fast)).provider
    }

    func completeOnDevice(_ prompt: String) async throws -> String {
        if #available(macOS 26, *), AppleFoundationModelProvider.isAvailable {
            return try await AppleFoundationModelProvider.respond(to: prompt)
        }
        return try await completeText(prompt)
    }

    func completeText(_ prompt: String) async throws -> String {
        let decision = try await route(RouteRequirement(tier: .fast))
        var text = ""
        for try await event in decision.provider.stream(ModelRequest(
            messages: [.user([.text(prompt)])],
            tier: .fast
        )) {
            try Task.checkCancellation()
            if case .textDelta(let delta) = event {
                text += delta
            }
        }
        try Task.checkCancellation()
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw ModelProviderError(kind: .malformed, provider: decision.provider.id, message: "The brain sent an empty answer. Try again.")
        }
        return trimmed
    }

    func makeGuidePlanner(
        storageDirectory: URL?,
        prepareRequest: (@MainActor @Sendable (any ModelProvider, ModelRequest) async throws -> ModelRequest)? = nil
    ) -> RuntimeGuidePlanner {
        RuntimeGuidePlanner(complete: { [weak self] prompt, screenshot in
            guard let self else {
                throw ModelProviderError(kind: .unavailable, provider: "guide", message: "Perry is shutting down.")
            }
            try Task.checkCancellation()
            let selected = try await self.route(RouteRequirement(capabilities: [.vision, .streaming], tier: .deep)).provider
            var parts: [ModelContentPart] = [.text(prompt)]
            if let (data, mimeType) = screenshot { parts.append(.image(data: data, mimeType: mimeType)) }
            let capacity = try await selected.contextWindow(for: .deep)
            try Task.checkCancellation()
            var request = ModelRequest(
                system: "Return the requested Guide JSON only. Guide explains actions for the user to perform; do not perform actions or call tools.",
                messages: [.user(parts)], tier: .deep, maxOutputTokens: 2048
            )
            if let prepareRequest { request = try await prepareRequest(selected, request) }
            request = try request.reservingOutput(in: capacity)
            var text = ""
            var completed = false
            for try await event in selected.stream(request) {
                try Task.checkCancellation()
                switch event {
                case .textDelta(let delta):
                    text += delta
                    guard text.utf8.count <= 65_536 else {
                        throw ModelProviderError(kind: .malformed, provider: selected.id, message: "The guide answer was too long. Try a more specific question.")
                    }
                case .done(.endTurn): completed = true
                case .done, .toolCall, .toolCallPart, .toolCallDropped:
                    throw ModelProviderError(kind: .malformed, provider: selected.id, message: "The brain didn’t finish the guide. Try again.")
                case .usage: break
                }
            }
            try Task.checkCancellation()
            guard completed else {
                throw ModelProviderError(kind: .malformed, provider: selected.id, message: "The Guide response ended before completion. Try again.")
            }
            #if DEBUG
            AgentTrace.record(.note("guide prompt: \(prompt)"))
            AgentTrace.record(.note("guide answer: \(text)"))
            #endif
            return text
        }, skillLibrary: AppSkillLibrary(storageDirectory: storageDirectory))
    }

    func signInWithChatGPT(onCompletion: @escaping (Bool) -> Void = { _ in }) {
        guard acceptsSetup, !isSigningIn else { return }
        isSigningIn = true
        signInError = nil
        let attempt = UUID()
        loginAttempt = attempt
        let previousCleanup = loginCleanupTask
        loginTask = Task { [weak self] in
            guard let self else { return }
            defer {
                if self.loginAttempt == attempt {
                    self.isSigningIn = false
                    self.loginTask = nil
                    self.loginID = nil
                }
            }
            do {
                await previousCleanup?.value
                try Task.checkCancellation()
                guard self.loginAttempt == attempt else { return }
                let installed = try await self.installCodexIfMissing()
                guard self.loginAttempt == attempt, let codex = self.codex else { return }
                if installed, case .signedIn = await codex.account.status() {
                    await self.refresh()
                    guard self.loginAttempt == attempt, !Task.isCancelled else { return }
                    onCompletion(true)
                    return
                }
                let events = try await codex.account.loginEvents()
                let session = try await codex.account.signIn()
                guard self.loginAttempt == attempt, !Task.isCancelled else {
                    try await codex.account.cancelSignIn(id: session.id)
                    return
                }
                self.loginID = session.id
                guard self.openAuthenticationURL(session.url) else {
                    try await codex.account.cancelSignIn(id: session.id)
                    throw ModelProviderError(kind: .unavailable, provider: .codex, message: "Couldn’t open your browser. Try again.")
                }
                for await event in events {
                    try Task.checkCancellation()
                    if case .completed(let success, let id, let message) = event, id == session.id {
                        guard success else {
                            self.signInError = message ?? "Sign-in wasn’t completed. Try again when you’re ready."
                            onCompletion(false)
                            return
                        }
                        await self.refresh()
                        guard self.loginAttempt == attempt, !Task.isCancelled else { return }
                        if case .signedIn = self.account {
                            onCompletion(true)
                        } else {
                            self.signInError = "Sign-in completed, but Perry couldn’t verify the account. Try again."
                            onCompletion(false)
                        }
                        return
                    }
                }
                guard self.loginAttempt == attempt else { return }
                self.signInError = "The sign-in connection closed. Try again."
                onCompletion(false)
            } catch is CancellationError {
                if self.loginAttempt == attempt { onCompletion(false) }
            } catch {
                guard self.loginAttempt == attempt else { return }
                self.signInError = error.localizedDescription
                onCompletion(false)
            }
        }
    }

    private func installCodexIfMissing() async throws -> Bool {
        findInstalledBrains()
        guard codex == nil else { return false }
        isInstallingCodex = true
        defer { isInstallingCodex = false }
        do {
            try await installCodex()
        } catch where !(error is CancellationError) {
            throw ModelProviderError(kind: .unavailable, provider: .codex, message: "Codex didn’t install. Check your internet connection, then try again.")
        }
        try Task.checkCancellation()
        findInstalledBrains()
        guard codex != nil else {
            throw ModelProviderError(kind: .unavailable, provider: .codex, message: "Codex installed, but Perry couldn’t confirm it’s OpenAI software, so it won’t use it.")
        }
        return true
    }

    func cancelSignIn() {
        loginAttempt = nil
        let cancelledLogin = loginTask
        cancelledLogin?.cancel()
        let previousCleanup = loginCleanupTask
        let cancelledID = loginID
        let provider = cancelledID == nil ? nil : codex
        let generation = setupGeneration
        loginCleanupTask = Task {
            await previousCleanup?.value
            if let cancelledID, let provider {
                do { try await provider.account.cancelSignIn(id: cancelledID) }
                catch {
                    if self.acceptsSetup, self.setupGeneration == generation, self.loginAttempt == nil {
                        self.signInError = "Couldn’t cancel the browser sign-in. Close its browser tab. \(error.localizedDescription)"
                    }
                }
            }
            await cancelledLogin?.value
        }
        loginID = nil
        loginTask = nil
        isSigningIn = false
    }

    func signOut() async {
        guard acceptsSetup else { return }
        let generation = setupGeneration
        cancelSignIn()
        await loginCleanupTask?.value
        guard acceptsSetup, setupGeneration == generation else { return }
        do { try await codex?.account.signOut() }
        catch {
            guard acceptsSetup, setupGeneration == generation else { return }
            signInError = error.localizedDescription
        }
        guard acceptsSetup, setupGeneration == generation else { return }
        await refresh()
    }

    private func providers(_ configuration: RoutingConfiguration) -> [any ModelProvider] {
        var result: [any ModelProvider] = []
        if let codex { result.append(codex) }
        if let claudeCode { result.append(claudeCode) }
        if let agent = configuration.acpAgent, let executable = agent.executable() {
            if agent.id == AntigravityProvider.agentID, let provider = antigravityProvider(executable) {
                result.append(provider)
            } else {
                result.append(AcpAgentProvider(agent: agent, executable: executable, helper: Bundle.main.url(forAuxiliaryExecutable: "perry-mcp"), scopes: toolScopes))
            }
        }
        if let profile = configuration.profile {
            let key = configuration.profileKey?.trimmingCharacters(in: .whitespacesAndNewlines)
            if !profile.preset.keyRequired || key?.isEmpty == false {
                result.append(profile.preset.makeProvider(
                    id: profile.providerID, displayName: profile.displayName, baseURL: profile.baseURL, key: key,
                    models: profile.models, capabilities: configuration.profileCapabilities ?? [.vision, .tools, .streaming],
                    transport: transport, mark: { PerfMark.markDynamic($0) }
                ))
            }
        }
        for model in configuration.localModels {
            guard let capabilities = configuration.localCapabilities[model.id] else { continue }
            result.append(localProvider(model, capabilities: capabilities))
        }
        if #available(macOS 26, *), configuration.appleAvailable {
            result.append(AppleFoundationModelProvider())
        }
        return result
    }

    private func localProvider(_ model: LocalModel, capabilities: ModelCapabilities) -> HTTPModelProvider {
        HTTPModelProvider(
            wire: .openAIChat,
            id: model.id, displayName: "\(model.name) (on this Mac)", baseURL: model.baseURL,
            models: BrainModelDefaults(fast: model.name, deep: model.name),
            capabilities: capabilities, transport: transport,
            contextWindow: { _ in try await LocalServerDiscovery(timeout: 2).loadedContextWindow(for: model) },
            mark: { PerfMark.markDynamic($0) }
        )
    }

    static func makeClaudeCodeProvider(
        scopes: (any MCPScopeHost)?,
        defaults: UserDefaults = .standard,
        locate: () throws -> URL = { try CLIRuntime.locateExecutable() }
    ) -> ClaudeCodeProvider? {
        guard let executable = try? locate(),
              CodeSignature.isAnthropic(executable) else { return nil }
        let key = PerryPreferences.$claudeCodeModel.key
        return ClaudeCodeProvider(
            executable: executable,
            helper: Bundle.main.url(forAuxiliaryExecutable: "perry-mcp"),
            scopes: scopes,
            models: {
#if DEBUG
                if let model = ProcessInfo.processInfo.environment["PERRY_CLAUDE_CODE_MODEL"] {
                    return BrainModelDefaults(fast: model, deep: model)
                }
#endif
                return Self.models(chosen: defaults.string(forKey: key), otherwise: BrainModelCatalog.claudeCode)
            }
        )
    }

    private func antigravityProvider(_ executable: URL) -> AntigravityProvider? {
        if let antigravity { return antigravity }
        guard let support = AppController.supportDirectory else { return nil }
        antigravity = AntigravityProvider(
            executable: executable, home: support.appendingPathComponent("Antigravity", isDirectory: true),
            helper: Bundle.main.url(forAuxiliaryExecutable: "perry-mcp"), scopes: toolScopes,
            model: { [defaults, key = PerryPreferences.$antigravityModel.key] in
                defaults.string(forKey: key) ?? AntigravityProvider.defaultModel
            },
            mark: { PerfMark.markDynamic($0) }
        )
        return antigravity
    }

    private static func makeCodexProvider(defaults: UserDefaults) -> CodexAppServerProvider? {
        guard let binary = try? CodexRuntime.locateExecutable(),
              let home = RuntimeCatalog.codexRuntimeHome else { return nil }
        let workingDirectory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-brain-cwd", isDirectory: true)
        return CodexAppServerProvider(process: CodexAppServerProcess(configuration: CodexAppServerConfiguration(
            binaryURL: binary, codexHome: home, workingDirectory: workingDirectory,
            stderrLogURL: home.appendingPathComponent("app-server-stderr.log")
        )), models: { [key = PerryPreferences.$chatGPTModel.key] in
            Self.models(chosen: defaults.string(forKey: key), otherwise: BrainModelCatalog.codex)
        }, mark: { PerfMark.markDynamic($0) })
    }

#if DEBUG
    func smokeTest(report: @escaping @MainActor (String) -> Void) {
        Task {
            await refresh()
            let started = Date()
            do {
                let decision = try await route(RouteRequirement(tier: .fast))
                report("Asking \(decision.explanation)…")
                var text = ""
                var firstDelta: Int?
                for try await event in decision.provider.stream(ModelRequest(
                    system: "Answer in one short sentence.",
                    messages: [.user([.text("Say hello from Perry’s brain.")])],
                    tier: .fast
                )) {
                    if case .textDelta(let delta) = event {
                        firstDelta = firstDelta ?? Int(Date().timeIntervalSince(started) * 1000)
                        text += delta
                        report("\(text) (first words in \(firstDelta ?? 0) ms)")
                    }
                }
            } catch {
                report("Brain smoke test failed: \(error.localizedDescription)")
            }
        }
    }
#endif
}
