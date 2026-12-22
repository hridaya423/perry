import CoreGraphics
import CryptoKit
import Foundation

struct PreparedWindow: Sendable, Hashable {
    let bundleID: String
    let processID: Int32
    let windowID: Int64
    let connectionGeneration: UInt64
}

struct PreparedElement: Sendable, Equatable {
    let id: String
    let role: String
    let label: String
    let value: String?
    let frame: CGRect
    let windowID: Int64?
    /// Nil when the observation cannot say. Current Cua and AX snapshots carry no enabled state, so rules that need it refuse.
    let enabled: Bool?
}

struct PreparedObservation: Sendable, Equatable {
    let runID: UUID
    let sequence: Int
    let window: PreparedWindow?
    let bounds: CGRect?
    let elements: [PreparedElement]
    let at: Double
    let treeComplete: Bool
    let changeCount: Int?
}

/// The only actions a prepared rule can name. None of them writes, sends or deletes, and each is undone by selecting
/// something else or pressing the control again. The type has no other case, so a rule cannot widen its own permission.
enum PreparedAction: String, Sendable, Equatable {
    case select
    case press
}

/// A search term reduced to a digest at arming, so the typed text itself is never retained.
struct PreparedQuery: Sendable, Equatable {
    private let digest: Data

    init(_ text: String) throws {
        guard !PreparedText.key(text).isEmpty else { throw PreparedArmError.emptySubject }
        guard text.count <= PreparedIntent.maxSubjectLength else { throw PreparedArmError.subjectTooLong }
        guard !PreparedText.isSensitive(text) else { throw PreparedArmError.sensitiveSubject }
        digest = PreparedText.digest(text)
    }

    func matches(_ text: String) -> Bool {
        PreparedText.digest(text) == digest
    }
}

enum PreparedRule: Sendable, Equatable {
    /// Select the one result row matching the query exactly, while a search field in the window still shows the query.
    case searchResult(PreparedQuery)
    /// Press the one button named `label` once it turns from disabled to enabled.
    case buttonEnabled(label: String)
    /// Select the one row named `label`, found afresh in every observation so a reordered list never reuses an old position.
    case listRow(label: String)

    static func search(_ text: String) throws -> PreparedRule {
        .searchResult(try PreparedQuery(text))
    }

    var action: PreparedAction {
        switch self {
        case .searchResult, .listRow: .select
        case .buttonEnabled: .press
        }
    }

    fileprivate func matches(_ text: String) -> Bool {
        switch self {
        case .searchResult(let query): query.matches(text)
        case .buttonEnabled(let label), .listRow(let label): PreparedText.key(text) == PreparedText.key(label)
        }
    }
}

enum PreparedArmError: Error, Equatable {
    case emptySubject
    case subjectTooLong
    case sensitiveSubject
    case badLifetime
    case badBudget
}

struct PreparedIntent: Sendable, Equatable {
    static let maxLifetime = 120.0
    static let maxBudget = 5
    static let maxSubjectLength = 200

    let id: UUID
    let runID: UUID
    let window: PreparedWindow
    let rule: PreparedRule
    let scope: CGRect?
    let armedAt: Double
    let expiresAt: Double
    let budget: Int
    let requiresTransition: Bool

    init(
        id: UUID = UUID(), runID: UUID, window: PreparedWindow, rule: PreparedRule, scope: CGRect? = nil,
        armedAt: Double, lifetime: Double, budget: Int = 1, requiresTransition: Bool = true
    ) throws {
        switch rule {
        case .searchResult: break
        case .buttonEnabled(let label), .listRow(let label):
            guard !PreparedText.key(label).isEmpty else { throw PreparedArmError.emptySubject }
            guard label.count <= Self.maxSubjectLength else { throw PreparedArmError.subjectTooLong }
            guard !PreparedText.isSensitive(label) else { throw PreparedArmError.sensitiveSubject }
        }
        guard lifetime > 0, lifetime <= Self.maxLifetime, armedAt.isFinite else { throw PreparedArmError.badLifetime }
        guard (1...Self.maxBudget).contains(budget) else { throw PreparedArmError.badBudget }
        self.id = id
        self.runID = runID
        self.window = window
        self.rule = rule
        self.scope = scope
        self.armedAt = armedAt
        expiresAt = armedAt + lifetime
        self.budget = budget
        self.requiresTransition = requiresTransition
    }
}

enum PreparedRevocation: String, Sendable, Hashable, CaseIterable {
    case paused, stopped, userOverride, permissionLost, runEnded
}

enum PreparedRefusal: Sendable, Hashable {
    case expired
    case exhausted
    case revoked(PreparedRevocation)
    case runMismatch
    case windowUnknown
    case windowMismatch
    case replayedObservation
    case staleEvidence
    case incompleteEvidence
    case geometryChanged
    case modalPresent
    case queryNotEchoed
    case queryMismatch
    case staleResult
    case noMatch
    case ambiguous(Int)
    case notEnabled
    case enabledUnknown
    case noTransition
    case sensitiveTarget
    case sensitiveSubject
    case unsupportedRole

    var key: String {
        switch self {
        case .expired: "expired"
        case .exhausted: "exhausted"
        case .revoked(let reason): "revoked.\(reason.rawValue)"
        case .runMismatch: "runMismatch"
        case .windowUnknown: "windowUnknown"
        case .windowMismatch: "windowMismatch"
        case .replayedObservation: "replayedObservation"
        case .staleEvidence: "staleEvidence"
        case .incompleteEvidence: "incompleteEvidence"
        case .geometryChanged: "geometryChanged"
        case .modalPresent: "modalPresent"
        case .queryNotEchoed: "queryNotEchoed"
        case .queryMismatch: "queryMismatch"
        case .staleResult: "staleResult"
        case .noMatch: "noMatch"
        case .ambiguous: "ambiguous"
        case .notEnabled: "notEnabled"
        case .enabledUnknown: "enabledUnknown"
        case .noTransition: "noTransition"
        case .sensitiveTarget: "sensitiveTarget"
        case .sensitiveSubject: "sensitiveSubject"
        case .unsupportedRole: "unsupportedRole"
        }
    }

    var isTerminal: Bool {
        switch self {
        case .expired, .exhausted, .revoked: true
        default: false
        }
    }
}

struct PreparedCandidate: Sendable, Equatable {
    let intentID: UUID
    let runID: UUID
    let window: PreparedWindow
    let elementID: String
    let role: String
    let label: String
    let frame: CGRect
    let action: PreparedAction
    let sequence: Int

    /// The same on-screen row across two observations: element ids change with every snapshot, so identity is the
    /// exact label at the same position.
    func isSame(as other: PreparedCandidate, tolerance: CGFloat = 2) -> Bool {
        runID == other.runID && window == other.window && role == other.role
            && PreparedText.key(label) == PreparedText.key(other.label)
            && abs(frame.minX - other.frame.minX) <= tolerance && abs(frame.minY - other.frame.minY) <= tolerance
            && abs(frame.width - other.frame.width) <= tolerance && abs(frame.height - other.frame.height) <= tolerance
    }
}

enum PreparedDecision: Sendable, Equatable {
    case wouldAct(PreparedCandidate)
    case refuse(PreparedRefusal)

    var candidate: PreparedCandidate? {
        if case .wouldAct(let candidate) = self { return candidate }
        return nil
    }

    var refusal: PreparedRefusal? {
        if case .refuse(let refusal) = self { return refusal }
        return nil
    }
}

enum PreparedText {
    static func key(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil)
            .split(whereSeparator: \.isWhitespace)
            .joined(separator: " ")
    }

    static func digest(_ text: String) -> Data {
        Data(SHA256.hash(data: Data(key(text).utf8)))
    }

    private static let sensitiveStems = [
        "delet", "remov", "eras", "discard", "trash", "send", "submit", "pay", "purchas", "buy", "order", "checkout",
        "confirm", "publish", "transfer", "withdraw", "uninstall", "install", "reset", "format", "clear",
        "unsubscri", "revok", "shar", "invit", "authoriz", "grant", "password", "passcode", "credential", "secret",
        "token", "signout", "logout", "quit", "wipe", "destroy", "overwrit", "replace", "archive", "deactivat",
    ]
    /// "Post" sends something. "Posters" and "Postcard" are only names.
    private static let sensitiveWords: Set<Substring> = ["post", "posts", "posted", "posting"]
    private static let sensitivePhrases = ["sign out", "log out", "sign off", "turn off", "empty trash", "factory"]

    /// Conservative on purpose: a refused label costs coverage, a wrong match costs a real mistake.
    static func isSensitive(_ text: String) -> Bool {
        let words = key(text).split(whereSeparator: { !$0.isLetter && !$0.isNumber })
        let spaced = words.joined(separator: " ")
        if sensitivePhrases.contains(where: spaced.contains) { return true }
        return words.contains { word in sensitiveWords.contains(word) || sensitiveStems.contains { word.hasPrefix($0) } }
    }
}

enum PreparedGuards {
    static let modalRoles: Set<String> = ["AXSheet", "AXDialog", "AXSystemDialog", "AXAlert", "AXPopover", "AXDrawer"]
    static let textFieldRoles: Set<String> = ["AXTextField", "AXSearchField", "AXComboBox", "AXTextArea"]
    static let buttonRoles: Set<String> = ["AXButton"]
    static let rowPriority: [String: Int] = ["AXLink": 0, "AXRow": 1, "AXOutlineRow": 2, "AXCell": 3, "AXStaticText": 4]
    static var rowRoles: Set<String> { Set(rowPriority.keys) }
    static let searchTerms = ["search", "find", "filter", "query"]

    static func isSearchField(role: String, label: String) -> Bool {
        guard textFieldRoles.contains(role) else { return false }
        let key = PreparedText.key(label)
        return searchTerms.contains { key.contains($0) }
    }
}

struct PreparedRuleState: Sendable {
    private(set) var remaining: Int
    private(set) var terminal: PreparedRefusal?
    private var sawUnsatisfied = false
    private var predatesQuery = false
    private var lastSequence = -1
    private var lastBounds: CGRect?

    /// `baseline` is the observation the intent was armed against. A target absent from it counts as the unsatisfied
    /// state, and a search result already present in it predates the query.
    init(_ intent: PreparedIntent, baseline: PreparedObservation? = nil) {
        remaining = intent.budget
        guard let baseline, baseline.runID == intent.runID, baseline.window == intent.window, baseline.treeComplete,
              let bounds = baseline.bounds, bounds.width > 0, bounds.height > 0,
              !baseline.elements.contains(where: { PreparedGuards.modalRoles.contains($0.role) }) else { return }
        lastSequence = baseline.sequence
        lastBounds = bounds
        switch intent.rule {
        case .searchResult:
            if Self.candidates(PreparedGuards.rowRoles, intent, baseline, bounds).isEmpty {
                sawUnsatisfied = true
            } else {
                predatesQuery = true
            }
        case .buttonEnabled:
            let found = Self.candidates(PreparedGuards.buttonRoles, intent, baseline, bounds)
            sawUnsatisfied = found.isEmpty || found.allSatisfy { $0.enabled == false }
        case .listRow:
            sawUnsatisfied = Self.candidates(PreparedGuards.rowRoles, intent, baseline, bounds).isEmpty
        }
    }

    mutating func revoke(_ reason: PreparedRevocation) {
        terminal = .revoked(reason)
    }

    /// `now` and `changeCount` are the clock and AX change count at decision time. An observation older than
    /// `maxEvidenceAge`, taken before arming, or followed by any AX change is stale and cannot be acted on.
    mutating func evaluate(
        _ intent: PreparedIntent, _ observation: PreparedObservation,
        now: Double, changeCount: Int?, maxEvidenceAge: Double = 1
    ) -> PreparedDecision {
        if let terminal { return .refuse(terminal) }
        if now >= intent.expiresAt { return end(.expired) }
        if remaining <= 0 { return end(.exhausted) }
        guard observation.runID == intent.runID else { return .refuse(.runMismatch) }
        guard observation.sequence > lastSequence else { return .refuse(.replayedObservation) }
        lastSequence = observation.sequence
        guard let window = observation.window else { return .refuse(.windowUnknown) }
        guard window == intent.window else { return .refuse(.windowMismatch) }
        if observation.at < intent.armedAt || now - observation.at > maxEvidenceAge { return .refuse(.staleEvidence) }
        if let seen = observation.changeCount, let current = changeCount, current > seen { return .refuse(.staleEvidence) }
        guard observation.treeComplete, let bounds = observation.bounds, bounds.width > 0, bounds.height > 0 else {
            return .refuse(.incompleteEvidence)
        }
        if let lastBounds, lastBounds != bounds {
            self.lastBounds = bounds
            cancelTransition()
            return .refuse(.geometryChanged)
        }
        lastBounds = bounds
        if observation.elements.contains(where: { PreparedGuards.modalRoles.contains($0.role) }) {
            cancelTransition()
            return .refuse(.modalPresent)
        }
        switch intent.rule {
        case .searchResult(let query): return searchResult(query, intent, observation, bounds)
        case .buttonEnabled: return buttonEnabled(intent, observation, bounds)
        case .listRow: return listRow(intent, observation, bounds)
        }
    }

    /// Re-checks a decision that already fired against a later observation. It spends no budget: the first firing
    /// earned the transition, so a later observation only has to show the same single target under every other guard.
    /// Revocation, expiry, staleness, geometry, modals and ambiguity all still refuse.
    mutating func confirm(
        _ candidate: PreparedCandidate, _ intent: PreparedIntent, _ observation: PreparedObservation,
        now: Double, changeCount: Int?, maxEvidenceAge: Double = 1
    ) -> PreparedDecision {
        let spent = remaining
        remaining = spent + 1
        sawUnsatisfied = true
        let decision = evaluate(intent, observation, now: now, changeCount: changeCount, maxEvidenceAge: maxEvidenceAge)
        remaining = spent
        guard case .wouldAct(let again) = decision else { return decision }
        guard again.isSame(as: candidate) else { return .refuse(.staleResult) }
        return decision
    }

    private mutating func end(_ refusal: PreparedRefusal) -> PreparedDecision {
        terminal = refusal
        return .refuse(refusal)
    }

    private mutating func cancelTransition() {
        sawUnsatisfied = false
        predatesQuery = false
    }

    private mutating func searchResult(
        _ query: PreparedQuery, _ intent: PreparedIntent, _ observation: PreparedObservation, _ bounds: CGRect
    ) -> PreparedDecision {
        let fields = observation.elements.filter {
            PreparedGuards.textFieldRoles.contains($0.role) && Self.inWindow($0, intent) && $0.value != nil
        }
        let found = Self.candidates(PreparedGuards.rowRoles, intent, observation, bounds)
        guard !fields.isEmpty else {
            return .refuse(.queryNotEchoed)
        }
        guard fields.contains(where: { query.matches($0.value ?? "") }) else {
            if !found.isEmpty { predatesQuery = true }
            return .refuse(.queryMismatch)
        }
        switch found.count {
        case 0:
            sawUnsatisfied = true
            predatesQuery = false
            return .refuse(.noMatch)
        case 1:
            if predatesQuery { return .refuse(.staleResult) }
            return fire(found[0], intent, observation)
        default:
            cancelTransition()
            return .refuse(.ambiguous(found.count))
        }
    }

    private mutating func buttonEnabled(
        _ intent: PreparedIntent, _ observation: PreparedObservation, _ bounds: CGRect
    ) -> PreparedDecision {
        let found = Self.candidates(PreparedGuards.buttonRoles, intent, observation, bounds)
        switch found.count {
        case 0:
            sawUnsatisfied = true
            return .refuse(.noMatch)
        case 1:
            switch found[0].enabled {
            case nil: return .refuse(.enabledUnknown)
            case false?:
                sawUnsatisfied = true
                return .refuse(.notEnabled)
            case true?: return fire(found[0], intent, observation)
            }
        default:
            cancelTransition()
            return .refuse(.ambiguous(found.count))
        }
    }

    private mutating func listRow(
        _ intent: PreparedIntent, _ observation: PreparedObservation, _ bounds: CGRect
    ) -> PreparedDecision {
        let found = Self.candidates(PreparedGuards.rowRoles, intent, observation, bounds)
        switch found.count {
        case 0:
            sawUnsatisfied = true
            return .refuse(.noMatch)
        case 1:
            return fire(found[0], intent, observation)
        default:
            cancelTransition()
            return .refuse(.ambiguous(found.count))
        }
    }

    private mutating func fire(
        _ element: PreparedElement, _ intent: PreparedIntent, _ observation: PreparedObservation
    ) -> PreparedDecision {
        if intent.requiresTransition, !sawUnsatisfied { return .refuse(.noTransition) }
        if PreparedText.isSensitive(element.label) { return .refuse(.sensitiveTarget) }
        remaining -= 1
        sawUnsatisfied = false
        return .wouldAct(PreparedCandidate(
            intentID: intent.id, runID: intent.runID, window: intent.window, elementID: element.id, role: element.role,
            label: element.label, frame: element.frame, action: intent.rule.action, sequence: observation.sequence
        ))
    }

    private static func inWindow(_ element: PreparedElement, _ intent: PreparedIntent) -> Bool {
        element.windowID.map { $0 == intent.window.windowID } ?? true
    }

    private static func candidates(
        _ roles: Set<String>, _ intent: PreparedIntent, _ observation: PreparedObservation, _ bounds: CGRect
    ) -> [PreparedElement] {
        let matches = observation.elements.filter { element in
            guard roles.contains(element.role), inWindow(element, intent),
                  element.frame.width > 0, element.frame.height > 0,
                  element.frame.minX.isFinite, element.frame.minY.isFinite,
                  bounds.intersects(element.frame) else { return false }
            if let scope = intent.scope, !scope.contains(CGPoint(x: element.frame.midX, y: element.frame.midY)) { return false }
            return intent.rule.matches(element.label)
        }
        let ranked = matches.sorted { (PreparedGuards.rowPriority[$0.role] ?? 9) < (PreparedGuards.rowPriority[$1.role] ?? 9) }
        var kept: [PreparedElement] = []
        for element in ranked where !kept.contains(where: { $0.frame.contains(element.frame) || element.frame.contains($0.frame) }) {
            kept.append(element)
        }
        return kept
    }
}
