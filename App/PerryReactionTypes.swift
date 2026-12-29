import CoreGraphics
import CoreVideo
import Foundation

struct PerryReactionWindow: Sendable, Equatable {
    let processID: pid_t
    let windowID: CGWindowID
}

enum PerryReactionError: Error, Equatable {
    case screenRecordingNotGranted
    case accessibilityNotGranted
    case windowNotFound
    case windowOwnerMismatch
    case windowTargetingUnavailable
    case noFirstFrame
    case streamFailed(String)
}

enum PerryReactionRefusal: String, Sendable, Equatable {
    case ambiguous, covered, geometryChanged, consentLost, expired, budget
    case permission, windowGone, revoked, inFlight, unresolved, postFailed
    case stale, windowListFailed
}

enum PerryReactionRevocation: String, Sendable {
    case userStop, pause, userOverride, workerRetired, caller
}

enum PerryReactionEndReason: Sendable, Equatable {
    case finished
    case refused(PerryReactionRefusal)
    case revoked(String)
    case budgetSpent
    case streamError(String)
}

enum PerryRearm: Sendable {
    case never
    /// Needs the prior effect resolved and a later frame whose decision is absent or has a different identity.
    case afterQuietFrame
}

enum PerryEffectCheck: @unchecked Sendable {
    /// Effect holds when the frame no longer yields the hit's identity.
    case targetGone
    case custom(@Sendable (PerryReactionFrame) -> Bool)
}

struct PerryReactionPolicy: Sendable {
    var maxActions: Int
    var expiresAfter: Duration
    var downUpGap: Duration = .milliseconds(8)
    var rearm: PerryRearm = .afterQuietFrame
    var effectDeadline: Duration = .milliseconds(300)
    var geometryTolerance: CGFloat = 0.5
    /// A decision is dropped, never posted, when its frame is older than this or a newer frame has arrived.
    var maxFrameAge: Duration = .milliseconds(40)
    /// Time between the window-addressed mouse-move primer and the mouse-down. AppKit controls ignore a down with no prior move.
    var primerSettle: Duration = .milliseconds(12)
    /// Whether another app's window over the point ends it. The clicks are addressed to the target window, so they can't land on the other one.
    var mindsOtherApps = true

    static func chase(times: Int) -> Self {
        Self(maxActions: times, expiresAfter: .seconds(max(60, times)), effectDeadline: .seconds(1), mindsOtherApps: false)
    }
}

struct PerryReactionDecision: Sendable {
    /// Window-local points, origin top-left of the captured window.
    let point: CGPoint
    /// Same value on consecutive frames means the same target. Use `identity(for:)` unless the target has a better key.
    let identity: UInt64
    /// True only when the matcher verified exactly one candidate.
    let unique: Bool

    init(point: CGPoint, identity: UInt64? = nil, unique: Bool) {
        self.point = point
        self.identity = identity ?? Self.identity(for: point)
        self.unique = unique
    }

    static func identity(for point: CGPoint, cell: CGFloat = 8) -> UInt64 {
        let x = UInt64(UInt32(bitPattern: Int32((point.x / cell).rounded())))
        let y = UInt64(UInt32(bitPattern: Int32((point.y / cell).rounded())))
        return (x << 32) | y
    }
}

typealias PerryPixelMatcher = @Sendable (PerryReactionFrame) -> PerryReactionDecision?

/// A frozen, user-approved intent: one window, one predicate, one reversible click, a budget and an expiry.
struct PerryReactionPlan: Sendable {
    let runID: UUID
    let window: PerryReactionWindow
    let match: PerryPixelMatcher
    var effect: PerryEffectCheck = .targetGone
    let policy: PerryReactionPolicy
    /// Called at every dispatch. Return false on pause, stop, user override or lost approval.
    let consent: @Sendable () -> Bool
}

struct PerryReactionHit: Sendable {
    let index: Int
    let identity: UInt64
    let point: CGPoint
    let frameSequence: UInt64
    let displayTimeNs: UInt64?
    let receivedNs: UInt64
    let matchedNs: UInt64
    let admittedNs: UInt64
    let downPostedNs: UInt64
    var upPostedNs: UInt64
}

enum PerryReactionEvent: Sendable {
    case armed(firstFrameNs: UInt64)
    case hit(PerryReactionHit)
    case refused(PerryReactionRefusal, sequence: UInt64)
    case effect(hitIndex: Int, observedNs: UInt64)
    case unresolved(hitIndex: Int)
    case ended(PerryReactionEndReason)
}

struct PerryReactionReport: Sendable {
    var hits: [PerryReactionHit] = []
    var effectNs: [Int: UInt64] = [:]
    var refusals: [PerryReactionRefusal: Int] = [:]
    var framesSeen: UInt64 = 0
    var framesCoalesced: UInt64 = 0
    var firstFrameNs: UInt64 = 0
    var endReason: PerryReactionEndReason = .finished
    var unresolvedHit: Int?
}

/// One captured window frame. Valid only inside the matcher call.
final class PerryReactionFrame: @unchecked Sendable {
    let sequence: UInt64
    let displayTimeNs: UInt64?
    let receivedNs: UInt64
    let pixelWidth: Int
    let pixelHeight: Int
    let bytesPerRow: Int
    let scale: Double
    let contentRect: CGRect
    let dirtyRects: [CGRect]?
    private let buffer: CVPixelBuffer

    init(
        buffer: CVPixelBuffer, sequence: UInt64, displayTimeNs: UInt64?, receivedNs: UInt64,
        scale: Double, contentRect: CGRect, dirtyRects: [CGRect]?
    ) {
        self.buffer = buffer
        self.sequence = sequence
        self.displayTimeNs = displayTimeNs
        self.receivedNs = receivedNs
        self.scale = scale
        self.contentRect = contentRect
        self.dirtyRects = dirtyRects
        pixelWidth = CVPixelBufferGetWidth(buffer)
        pixelHeight = CVPixelBufferGetHeight(buffer)
        bytesPerRow = CVPixelBufferGetBytesPerRow(buffer)
    }

    /// 32BGRA, row stride `bytesPerRow`. The base address is locked for the body only.
    func withBGRA<R>(_ body: (UnsafeBufferPointer<UInt8>) -> R) -> R {
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(buffer) else { return body(UnsafeBufferPointer(start: nil, count: 0)) }
        let bytes = base.assumingMemoryBound(to: UInt8.self)
        return body(UnsafeBufferPointer(start: bytes, count: bytesPerRow * pixelHeight))
    }

    func pixel(x: Int, y: Int) -> (b: UInt8, g: UInt8, r: UInt8, a: UInt8)? {
        guard x >= 0, y >= 0, x < pixelWidth, y < pixelHeight else { return nil }
        return withBGRA { p in
            let i = y * bytesPerRow + x * 4
            return (p[i], p[i + 1], p[i + 2], p[i + 3])
        }
    }
}

@inline(__always) func perryReactionNowNs() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
