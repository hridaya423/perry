import Foundation
import os

public enum TrustTier: String, Codable, Sendable, Comparable {
    case green
    case yellow
    case orange
    case red

    private var rank: Int {
        switch self {
        case .green: return 0
        case .yellow: return 1
        case .orange: return 2
        case .red: return 3
        }
    }

    public static func < (lhs: TrustTier, rhs: TrustTier) -> Bool {
        lhs.rank < rhs.rank
    }
}

public struct WindowContext: Equatable, Sendable {
    public let appBundleID: String
    public let title: String

    public init(appBundleID: String, title: String) {
        self.appBundleID = appBundleID
        self.title = title
    }
}

public struct TrustGuard: Sendable {
    /// What macOS asks here, such as whether an app may use the microphone, is only ever answered by the user.
    public static let systemPromptBundleIDs: Set<String> = [
        "com.apple.usernotificationcenter",
        "com.apple.securityagent",
        "com.apple.coreservices.uiagent",
        "com.apple.corelocationagent",
        "com.apple.tcc.authorizationpromptservice",
        "com.apple.localauthentication.uiagent",
    ]

    public static let defaultBlockedBundleIDs: Set<String> = systemPromptBundleIDs.union([
        "com.apple.KeychainAccess",
        "com.agilebits.onepassword-osx",
        "com.agilebits.onepassword7",
        "com.lastpass.LastPass",
        "com.bitwarden.desktop",
        "com.dashlane.dashlanephonehome",
        "com.keepersecurity.KeeperDesktop",
    ])

    public static let defaultSensitiveTitleKeywords: Set<String> = [
        "checkout",
        "payment",
        "billing",
        "bank",
        "sign in",
        "log in",
        "password",
    ]

    public let blockedBundleIDs: Set<String>
    public let sensitiveTitleKeywords: Set<String>
    private let keywordRegexes: [NSRegularExpression]?

    private static let bankHolidays = #/(?i)\bbank holidays?\b/#
    private static let defaultKeywordRegexes = defaultSensitiveTitleKeywords.map(keywordRegex)

    private static func keywordRegex(_ keyword: String) -> NSRegularExpression {
        let pattern = "\\b\(NSRegularExpression.escapedPattern(for: keyword))(?:s|ing)?\\b"
        return try! NSRegularExpression(pattern: pattern, options: [.caseInsensitive])
    }

    public init(
        blockedBundleIDs: Set<String> = TrustGuard.defaultBlockedBundleIDs,
        sensitiveTitleKeywords: Set<String> = TrustGuard.defaultSensitiveTitleKeywords
    ) {
        self.blockedBundleIDs = Set(blockedBundleIDs.map { $0.lowercased() })
        let keywords = Set(sensitiveTitleKeywords.map { $0.lowercased() })
        self.sensitiveTitleKeywords = keywords
        keywordRegexes = keywords == Self.defaultSensitiveTitleKeywords ? nil : keywords.map(Self.keywordRegex)
    }

    /// Never looked at or used, whatever the user says.
    public func isAppBlocked(_ bundleID: String) -> Bool { blockedBundleIDs.contains(bundleID.lowercased()) }

    /// A bank, a payment or a sign-in page, by its title. Perry asks the user before it looks at one.
    public func asksFirst(_ window: WindowContext) -> Bool {
        guard !isAppBlocked(window.appBundleID), isPrivate(window.title) else { return false }
        return !Self.allowed.withLock { $0.values.contains { $0.contains(window.appBundleID.lowercased()) } }
    }

    public func isWindowBlocked(_ window: WindowContext?) -> Bool {
        guard let window else { return false }
        return isAppBlocked(window.appBundleID) || asksFirst(window)
    }

    public func isPrivate(_ title: String) -> Bool {
        let title = title.replacing(Self.bankHolidays, with: "")
        let range = NSRange(title.startIndex..., in: title)
        return (keywordRegexes ?? Self.defaultKeywordRegexes).contains {
            $0.firstMatch(in: title, options: [], range: range) != nil
        }
    }

    /// The apps whose private windows the user has said yes to, for as long as the task lasts.
    private static let allowed = OSAllocatedUnfairLock(initialState: [UUID: Set<String>]())

    public static func allow(_ bundleID: String, for task: UUID) {
        allowed.withLock { _ = $0[task, default: []].insert(bundleID.lowercased()) }
    }

    public static func forget(_ task: UUID) { allowed.withLock { $0[task] = nil } }
}
