import ApplicationServices
import CoreGraphics
import CoreMedia
import CoreVideo
import Foundation
import OSLog
import ScreenCaptureKit
import Security

/// Experimental, isolated reaction path. Nothing in the signed Cua route constructs this.
struct PerryReactionEngine: Sendable {
    /// Direct use arms and enables dispatch. A worker passes `inert: true` and calls `session.enable()` once it owns the session.
    func arm(_ plan: PerryReactionPlan, inert: Bool = false) async throws -> PerryReactionSession {
        try Task.checkCancellation()
        guard CGPreflightScreenCaptureAccess() else { throw PerryReactionError.screenRecordingNotGranted }
        guard AXIsProcessTrusted() else { throw PerryReactionError.accessibilityNotGranted }
        guard PerryReactionSession.windowTargetingAvailable else { throw PerryReactionError.windowTargetingUnavailable }
        guard let target = PerryReactionSession.windowInfo(plan.window.windowID, above: false)?.first, target.isOnScreen else {
            throw PerryReactionError.windowNotFound
        }
        guard target.processID == plan.window.processID else { throw PerryReactionError.windowOwnerMismatch }
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let window = content.windows.first(where: { $0.windowID == plan.window.windowID }) else {
            throw PerryReactionError.windowNotFound
        }
        let session = PerryReactionSession(plan: plan, baseline: target.bounds)
        do {
            try await session.start(window: window)
            try Task.checkCancellation()
            if !inert, !session.enable() { throw CancellationError() }
        } catch {
            await session.abort()
            throw error
        }
        return session
    }
}

final class PerryReactionSession: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    struct WindowInfo {
        let id: CGWindowID
        let bounds: CGRect
        let processID: pid_t
        let layer: Int
        let alpha: Double
        let isOnScreen: Bool
    }

    private struct RawFrame {
        let pixels: CVPixelBuffer
        let sequence: UInt64
        let receivedNs: UInt64
        let displayTimeNs: UInt64?
        let contentRect: CGRect
        let dirtyRects: [CGRect]?
    }

    private enum FirstFrame {
        case waiting(CheckedContinuation<UInt64, Error>?)
        case ready(UInt64)
        case failed(Error)
    }

    let events: AsyncStream<PerryReactionEvent>
    private let continuation: AsyncStream<PerryReactionEvent>.Continuation
    private let plan: PerryReactionPlan
    private let baseline: CGRect
    private let capture = DispatchQueue(label: "perry.reaction.capture", qos: .userInteractive)
    private let work = DispatchQueue(label: "perry.reaction.work", qos: .userInteractive)
    private let inputQueue = DispatchQueue(label: "perry.reaction.input", qos: .userInteractive)
    private let source = CGEventSource(stateID: .hidSystemState)
    private let expiresNs: UInt64
    private let maxFrameAgeNs: UInt64
    private let ownPID = ProcessInfo.processInfo.processIdentifier
    private static let ticks: (numer: UInt64, denom: UInt64) = {
        var info = mach_timebase_info_data_t()
        mach_timebase_info(&info)
        return (UInt64(info.numer), UInt64(info.denom))
    }()

    private let lock = NSLock()
    private let gestureGroup = DispatchGroup()
    private var revokedReason: PerryReactionRevocation?
    private var ended = false
    private var gestureInFlight = false
    private var frameDeferredUntilRelease = false
    private var report = PerryReactionReport()
    private var stream: SCStream?
    private var stopTask: Task<Void, Never>?
    private var firstFrame = FirstFrame.waiting(nil)
    private var pending: RawFrame?
    private var latestRaw: RawFrame?
    private var draining = false
    private var enabled = false
    private var arrivals: UInt64 = 0
    private var expiryItem: DispatchWorkItem?
    private var coverLog: [String] = []
    private var shellWindows: [CGWindowID: (pid: pid_t, layer: Int)] = [:]
    private static let logger = Logger(subsystem: "app.perry", category: "reaction")

    private var expectedPixels = (width: 0, height: 0)
    private var awaiting: (index: Int, identity: UInt64, downNs: UInt64, deadlineNs: UInt64)?
    private var lastIdentity: UInt64?
    private var lastDownNs: UInt64 = 0
    private var transitionSeen = true
    private var effectResolved = true
    private var actionCount = 0

    var firstFrameNs: UInt64 { lock.withLock { report.firstFrameNs } }
    var isEnded: Bool { lock.withLock { ended } }

    init(plan: PerryReactionPlan, baseline: CGRect) {
        self.plan = plan
        self.baseline = baseline
        let made = AsyncStream.makeStream(of: PerryReactionEvent.self, bufferingPolicy: .unbounded)
        events = made.stream
        continuation = made.continuation
        expiresNs = perryReactionNowNs() + plan.policy.expiresAfter.nanoseconds
        maxFrameAgeNs = plan.policy.maxFrameAge.nanoseconds
        super.init()
    }

    func start(window: SCWindow) async throws {
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let scale = Double(filter.pointPixelScale)
        let configuration = SCStreamConfiguration()
        configuration.width = Int((baseline.width * scale).rounded())
        configuration.height = Int((baseline.height * scale).rounded())
        configuration.pixelFormat = kCVPixelFormatType_32BGRA
        configuration.queueDepth = 5
        configuration.showsCursor = false
        configuration.capturesAudio = false
        configuration.ignoreShadowsSingleWindow = true
        configuration.minimumFrameInterval = CMTime(value: 1, timescale: 120)
        expectedPixels = (configuration.width, configuration.height)
        let stream = SCStream(filter: filter, configuration: configuration, delegate: self)
        lock.withLock { self.stream = stream }
        scheduleExpiry()
        try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: capture)
        // Only signature checks overlap stream setup. The covering windows and AX hit are read again at dispatch.
        work.async { [weak self] in
            guard let self, !isEnded, let above = Self.windowInfo(plan.window.windowID, above: true) else { return }
            for window in above where window.bounds.intersects(baseline) {
                _ = isVerifiedShellOverlay(window)
            }
        }
        do {
            try await stream.startCapture()
        } catch {
            throw PerryReactionError.streamFailed(String(describing: error))
        }
        let first = try await waitForFirstFrame()
        continuation.yield(.armed(firstFrameNs: first))
    }

    /// Ends the session and waits for capture to stop. Safe to call more than once.
    func abort() async {
        end(.streamError("arm failed"))
        let task = lock.withLock { stopTask }
        await task?.value
    }

    private func waitForFirstFrame() async throws -> UInt64 {
        let timeout = DispatchWorkItem { [weak self] in self?.resolveFirstFrame(.failure(PerryReactionError.noFirstFrame)) }
        capture.asyncAfter(deadline: .now() + .seconds(2), execute: timeout)
        defer { timeout.cancel() }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (c: CheckedContinuation<UInt64, Error>) in
                lock.lock()
                switch firstFrame {
                case .ready(let ns):
                    lock.unlock()
                    c.resume(returning: ns)
                case .failed(let error):
                    lock.unlock()
                    c.resume(throwing: error)
                case .waiting:
                    firstFrame = .waiting(c)
                    lock.unlock()
                }
            }
        } onCancel: {
            self.resolveFirstFrame(.failure(CancellationError()))
        }
    }

    private func resolveFirstFrame(_ result: Result<UInt64, Error>) {
        let waiter: CheckedContinuation<UInt64, Error>? = lock.withLock {
            guard case .waiting(let c) = firstFrame else { return nil }
            switch result {
            case .success(let ns): firstFrame = .ready(ns)
            case .failure(let error): firstFrame = .failed(error)
            }
            return c
        }
        waiter?.resume(with: result)
    }

    private func scheduleExpiry() {
        let item = DispatchWorkItem { [weak self] in self?.refuse(.expired, endsSession: true) }
        lock.withLock { expiryItem = item }
        let remaining = expiresNs > perryReactionNowNs() ? expiresNs - perryReactionNowNs() : 0
        work.asyncAfter(deadline: .now() + .nanoseconds(Int(min(remaining, UInt64(Int.max / 2)))), execute: item)
    }

    /// Starts frame processing and dispatch. Synchronous, so an owner can validate and enable with no await between.
    /// Returns false, and the session stays inert, if it already ended or was revoked. The newest frame captured while
    /// inert is kept and processed first.
    @discardableResult
    func enable() -> Bool {
        let schedule: Bool? = lock.withLock {
            guard !ended, revokedReason == nil else { return nil }
            enabled = true
            guard pending != nil, !draining else { return false }
            draining = true
            return true
        }
        guard let schedule else { return false }
        if schedule { work.async { self.drain() } }
        return true
    }

    /// Synchronous and thread safe. After this returns no new gesture starts. A mouse-down already posted still gets its release.
    @discardableResult
    func revoke(_ reason: PerryReactionRevocation) -> Bool {
        let inFlight = lock.withLock { () -> Bool in
            if revokedReason == nil { revokedReason = reason }
            return gestureInFlight
        }
        end(.revoked(reason.rawValue))
        return inFlight
    }

    /// Ends the session, then waits for the capture stop, any pending mouse-up and queued frame work.
    func finish() async -> PerryReactionReport {
        end(.finished)
        let task = lock.withLock { stopTask }
        await task?.value
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            gestureGroup.notify(queue: work) { c.resume() }
        }
        return lock.withLock { report }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        end(.streamError(String(describing: error)))
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        let received = perryReactionNowNs()
        guard type == .screen, sampleBuffer.isValid,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let info = attachments.first,
              let rawStatus = info[.status] as? Int, SCFrameStatus(rawValue: rawStatus) == .complete,
              let pixels = sampleBuffer.imageBuffer else { return }
        let display = (info[.displayTime] as? NSNumber).map { $0.uint64Value * Self.ticks.numer / Self.ticks.denom }
        let content = (info[.contentRect] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0 as CFDictionary) } ?? .zero
        let dirty = (info[.dirtyRects] as? [Any])?.compactMap { ($0 as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0 as CFDictionary) } }
        var isFirst = false
        let schedule: Bool = lock.withLock {
            guard !ended else { return false }
            arrivals += 1
            report.framesSeen = arrivals
            if report.firstFrameNs == 0 {
                report.firstFrameNs = received
                isFirst = true
            }
            if pending != nil { report.framesCoalesced += 1 }
            let raw = RawFrame(pixels: pixels, sequence: arrivals, receivedNs: received, displayTimeNs: display, contentRect: content, dirtyRects: dirty)
            pending = raw
            latestRaw = raw
            guard enabled, !draining else { return false }
            draining = true
            return true
        }
        if isFirst { resolveFirstFrame(.success(received)) }
        if schedule { work.async { self.drain() } }
    }

    private func drain() {
        while true {
            let next: RawFrame? = lock.withLock {
                guard enabled, !ended, let frame = pending else { draining = false; return nil }
                pending = nil
                return frame
            }
            guard let next else { return }
            process(next)
        }
    }

    private func hasNewerFrame() -> Bool { lock.withLock { pending != nil } }

    private func deferUntilRelease() -> Bool {
        lock.withLock {
            if gestureInFlight { frameDeferredUntilRelease = true }
            return gestureInFlight
        }
    }

    private func process(_ raw: RawFrame) {
        if hasNewerFrame() { lock.withLock { report.framesCoalesced += 1 }; return }
        if awaiting == nil, deferUntilRelease() { return }
        guard Self.contentFills(raw.contentRect, pixels: expectedPixels, window: baseline.size) else {
            refuse(.geometryChanged, endsSession: false)
            return
        }
        guard let frame = makeFrame(raw) else {
            refuse(.geometryChanged, endsSession: true)
            return
        }
        let decision = plan.match(frame)
        let matched = perryReactionNowNs()
        let absent = decision == nil
        let unique = decision?.unique == true

        if let pending = awaiting {
            if raw.receivedNs > pending.deadlineNs {
                markUnresolved(pending.index)
                return
            }
            if raw.receivedNs >= pending.downNs {
                let gone: Bool
                switch plan.effect {
                case .targetGone: gone = absent || (unique && decision!.identity != pending.identity)
                case .custom(let check): gone = check(frame)
                }
                if gone {
                    awaiting = nil
                    effectResolved = true
                    lock.withLock { report.effectNs[pending.index] = matched }
                    continuation.yield(.effect(hitIndex: pending.index, observedNs: matched))
                    if actionCount >= plan.policy.maxActions {
                        end(.budgetSpent)
                        return
                    }
                }
            }
        }
        if raw.receivedNs >= lastDownNs, let last = lastIdentity, absent || (unique && decision!.identity != last) {
            transitionSeen = true
        }
        guard let decision else { return }
        guard decision.unique else { refuse(.ambiguous, endsSession: false); return }
        guard awaiting == nil, effectResolved, !deferUntilRelease() else { return }
        switch plan.policy.rearm {
        case .never: if actionCount > 0 { return }
        case .afterQuietFrame: if !transitionSeen { return }
        }
        fire(decision, frame: frame, matchedNs: matched)
    }

    private enum Verdict { case go, ended, refuse(PerryReactionRefusal, ends: Bool) }

    private func fire(_ decision: PerryReactionDecision, frame: PerryReactionFrame, matchedNs: UInt64) {
        if actionCount >= plan.policy.maxActions { end(.budgetSpent); return }
        if perryReactionNowNs() >= expiresNs { refuse(.expired, endsSession: true); return }
        guard let global = preflight(decision) else { return }
        let group = Int64(truncatingIfNeeded: perryReactionNowNs() % 1_000_000_000)
        let local = decision.point
        guard let primer = mouseEvent(.mouseMoved, at: global, local: local, clickState: 0, group: group),
              let down = mouseEvent(.leftMouseDown, at: global, local: local, clickState: 1, group: group),
              let up = mouseEvent(.leftMouseUp, at: global, local: local, clickState: 1, group: group) else {
            refuse(.postFailed, endsSession: true)
            return
        }

        let admittedNs = perryReactionNowNs()
        let pid = plan.window.processID
        let immediate = plan.policy.primerSettle == .zero
        var posted: PerryReactionHit?
        let verdict: Verdict = lock.withLock {
            if ended || !enabled { return .ended }
            if revokedReason != nil { return .refuse(.revoked, ends: true) }
            if gestureInFlight { return .refuse(.inFlight, ends: false) }
            if arrivals != frame.sequence || admittedNs - frame.receivedNs > maxFrameAgeNs { return .refuse(.stale, ends: false) }
            gestureInFlight = true
            gestureGroup.enter()
            primer.postToPid(pid)
            if immediate {
                posted = postDownLocked(decision, frame: frame, matchedNs: matchedNs, admittedNs: admittedNs, down: down, pid: pid)
            }
            return .go
        }
        switch verdict {
        case .ended: return
        case .refuse(let reason, let ends): refuse(reason, endsSession: ends); return
        case .go: break
        }
        if let posted {
            didPostDown(posted, up: up, pid: pid)
            return
        }
        let settle = Int(min(plan.policy.primerSettle.nanoseconds, UInt64(Int.max / 2)))
        work.asyncAfter(deadline: .now() + .nanoseconds(settle)) { [weak self] in
            self?.completeGesture(decision, frame: frame, matchedNs: matchedNs, admittedNs: admittedNs, global: global, down: down, up: up)
        }
    }

    /// Caller holds `lock`.
    private func postDownLocked(
        _ decision: PerryReactionDecision, frame: PerryReactionFrame, matchedNs: UInt64, admittedNs: UInt64,
        down: CGEvent, pid: pid_t
    ) -> PerryReactionHit {
        down.postToPid(pid)
        let hit = PerryReactionHit(
            index: actionCount, identity: decision.identity, point: decision.point, frameSequence: frame.sequence,
            displayTimeNs: frame.displayTimeNs, receivedNs: frame.receivedNs, matchedNs: matchedNs,
            admittedNs: admittedNs, downPostedNs: perryReactionNowNs(), upPostedNs: 0
        )
        report.hits.append(hit)
        return hit
    }

    private func didPostDown(_ hit: PerryReactionHit, up: CGEvent, pid: pid_t) {
        actionCount += 1
        lastIdentity = hit.identity
        lastDownNs = hit.downPostedNs
        transitionSeen = false
        effectResolved = false
        let deadline = hit.downPostedNs + plan.policy.effectDeadline.nanoseconds
        awaiting = (hit.index, hit.identity, hit.downPostedNs, deadline)
        let gap = Int(min(plan.policy.downUpGap.nanoseconds, UInt64(Int.max / 2)))
        inputQueue.asyncAfter(deadline: .now() + .nanoseconds(gap)) {
            up.postToPid(pid)
            let upNs = perryReactionNowNs()
            let resume = self.lock.withLock {
                self.report.hits[hit.index].upPostedNs = upNs
                self.gestureInFlight = false
                defer { self.frameDeferredUntilRelease = false }
                return self.frameDeferredUntilRelease
            }
            self.gestureGroup.leave()
            if resume { self.kickDrain() }
        }
        continuation.yield(.hit(hit))
        let wait = Int(min(deadline - hit.downPostedNs, UInt64(Int.max / 2)))
        work.asyncAfter(deadline: .now() + .nanoseconds(wait + 1_000_000)) { [weak self] in
            guard let self, let pending = self.awaiting, pending.index == hit.index else { return }
            self.markUnresolved(hit.index)
        }
    }

    /// Runs on the work queue after the move primer settled. Re-validates window state and the pixels, posts the down under
    /// the admission lock, and schedules the matching up. If anything fails here only a mouse-move was sent, so no release
    /// is owed, and the newest frame is reconsidered from scratch.
    private func completeGesture(
        _ decision: PerryReactionDecision, frame: PerryReactionFrame, matchedNs: UInt64, admittedNs: UInt64,
        global: CGPoint, down: CGEvent, up: CGEvent
    ) {
        func abandon() {
            lock.withLock { gestureInFlight = false; frameDeferredUntilRelease = false }
            gestureGroup.leave()
            kickDrain()
        }
        if perryReactionNowNs() >= expiresNs { refuse(.expired, endsSession: true); abandon(); return }
        guard let again = preflight(decision), abs(again.x - global.x) <= 0.5, abs(again.y - global.y) <= 0.5 else {
            abandon()
            return
        }
        guard confirmEvidence(decision, original: frame) else {
            lock.withLock { report.refusals[.stale, default: 0] += 1 }
            continuation.yield(.refused(.stale, sequence: lock.withLock { arrivals }))
            abandon()
            return
        }
        let pid = plan.window.processID
        var posted: PerryReactionHit?
        let verdict: Verdict = lock.withLock {
            if ended || !enabled { return .ended }
            if revokedReason != nil { return .refuse(.revoked, ends: true) }
            posted = postDownLocked(decision, frame: frame, matchedNs: matchedNs, admittedNs: admittedNs, down: down, pid: pid)
            return .go
        }
        switch verdict {
        case .ended: abandon(); return
        case .refuse(let reason, let ends): refuse(reason, endsSession: ends); abandon(); return
        case .go: break
        }
        guard let hit = posted else { abandon(); return }
        didPostDown(hit, up: up, pid: pid)
    }

    /// After the primer delay the pixels must still show the same single target. The newest frame, if one arrived, is matched
    /// again and must agree in identity and position; it is consumed on success and left in the mailbox for normal
    /// processing on failure. With no newer frame the original stays valid for `maxFrameAge` plus the settle time.
    private func confirmEvidence(_ decision: PerryReactionDecision, original: PerryReactionFrame) -> Bool {
        let now = perryReactionNowNs()
        guard let newest = lock.withLock({ latestRaw }), newest.sequence != original.sequence else {
            return now - original.receivedNs <= maxFrameAgeNs + plan.policy.primerSettle.nanoseconds
        }
        guard now - newest.receivedNs <= maxFrameAgeNs, Self.contentFills(newest.contentRect, pixels: expectedPixels, window: baseline.size),
              let latest = makeFrame(newest),
              let again = plan.match(latest), again.unique, again.identity == decision.identity,
              abs(again.point.x - decision.point.x) <= 2, abs(again.point.y - decision.point.y) <= 2 else { return false }
        lock.withLock { if pending?.sequence == newest.sequence { pending = nil } }
        return true
    }

    private func kickDrain() {
        let schedule = lock.withLock { () -> Bool in
            guard enabled, !ended else { return false }
            if pending == nil { pending = latestRaw }
            guard pending != nil, !draining else { return false }
            draining = true
            return true
        }
        if schedule { work.async { self.drain() } }
    }

    /// A frame whose reported content rect is clearly not the whole window was scaled, letterboxed or captured mid-resize, so its
    /// pixel-to-point mapping is wrong and no decision from it may be posted. The rect's unit is accepted as pixels or points; an
    /// unreported (zero) rect is trusted. The tolerance absorbs rounding, not a resize.
    static func contentFills(_ rect: CGRect, pixels: (width: Int, height: Int), window: CGSize) -> Bool {
        guard !rect.isNull, rect != .zero else { return true }
        guard rect.width.isFinite, rect.height.isFinite, rect.minX.isFinite, rect.minY.isFinite else { return false }
        func close(_ a: CGFloat, _ b: CGFloat) -> Bool { abs(a - b) <= max(4, b * 0.02) }
        func fills(_ width: CGFloat, _ height: CGFloat) -> Bool {
            close(rect.minX, 0) && close(rect.minY, 0) && close(rect.width, width) && close(rect.height, height)
        }
        return fills(CGFloat(pixels.width), CGFloat(pixels.height)) || fills(window.width, window.height)
    }

    private func makeFrame(_ raw: RawFrame) -> PerryReactionFrame? {
        guard CVPixelBufferGetWidth(raw.pixels) == expectedPixels.width, CVPixelBufferGetHeight(raw.pixels) == expectedPixels.height else { return nil }
        return PerryReactionFrame(
            buffer: raw.pixels, sequence: raw.sequence, displayTimeNs: raw.displayTimeNs, receivedNs: raw.receivedNs,
            scale: Double(expectedPixels.width) / Double(baseline.width),
            contentRect: raw.contentRect, dirtyRects: raw.dirtyRects
        )
    }

    /// Fresh consent, permissions, window and cover checks. Returns the global click point, or nil after refusing.
    private func preflight(_ decision: PerryReactionDecision) -> CGPoint? {
        guard plan.consent() else { refuse(.consentLost, endsSession: true); return nil }
        guard CGPreflightScreenCaptureAccess(), AXIsProcessTrusted() else { refuse(.permission, endsSession: true); return nil }
        guard let listed = Self.windowInfo(plan.window.windowID, above: true, includingTarget: true) else { refuse(.windowListFailed, endsSession: true); return nil }
        guard let target = listed.last, target.id == plan.window.windowID, target.isOnScreen, target.processID == plan.window.processID,
              target.layer == 0, target.alpha > 0.05 else {
            refuse(.windowGone, endsSession: true)
            return nil
        }
        let tolerance = plan.policy.geometryTolerance
        guard abs(target.bounds.minX - baseline.minX) <= tolerance, abs(target.bounds.minY - baseline.minY) <= tolerance,
              abs(target.bounds.width - baseline.width) <= tolerance, abs(target.bounds.height - baseline.height) <= tolerance else {
            refuse(.geometryChanged, endsSession: true)
            return nil
        }
        guard decision.point.x >= 0, decision.point.y >= 0,
              decision.point.x < target.bounds.width, decision.point.y < target.bounds.height else {
            refuse(.ambiguous, endsSession: false)
            return nil
        }
        let global = CGPoint(x: target.bounds.minX + decision.point.x, y: target.bounds.minY + decision.point.y)
        let above = listed.dropLast()
        var covered = false
        var proof: Bool?
        for window in above where window.processID != ownPID && window.alpha > 0.05 && window.bounds.contains(global) {
            guard plan.policy.mindsOtherApps || window.processID == target.processID else { continue }
            if isVerifiedShellOverlay(window) {
                let proved = proof ?? hitTestProvesTarget(at: global, targetBounds: target.bounds)
                proof = proved
                recordCover(window, verdict: proved ? "shell-overlay-passed-ax" : "shell-overlay-blocked-ax")
                if !proved { covered = true }
            } else {
                recordCover(window, verdict: "blocked")
                covered = true
            }
        }
        if covered { refuse(.covered, endsSession: true); return nil }
        return global
    }

    /// Debug aid: the last few cover decisions as pid, layer, alpha, rounded rect and verdict. No names or titles.
    var coverDiagnostics: [String] { lock.withLock { coverLog } }

    private func recordCover(_ window: WindowInfo, verdict: String) {
        let b = window.bounds
        let line = "cover pid=\(window.processID) layer=\(window.layer) alpha=\(String(format: "%.2f", window.alpha)) "
            + "rect=(\(Int(b.minX)),\(Int(b.minY)),\(Int(b.width)),\(Int(b.height))) \(verdict)"
        lock.withLock {
            coverLog.append(line)
            if coverLog.count > 16 { coverLog.removeFirst(coverLog.count - 16) }
        }
        Self.logger.debug("\(line, privacy: .public)")
    }

    // macOS 27 reports a display-sized Notification Center surface directly above the Dock.
    // Neither signature permits a click without a separate system-wide AX hit on the exact target.
    private func isVerifiedShellOverlay(_ window: WindowInfo) -> Bool {
        let dock = Int(CGWindowLevelForKey(.dockWindow))
        guard window.layer == dock || window.layer == dock + 1, Self.coversWholeDisplay(window.bounds) else { return false }
        if let cached = shellWindows[window.id], cached.pid == window.processID, cached.layer == window.layer { return true }
        guard Self.isSignedShell(processID: window.processID, layer: window.layer) else { return false }
        shellWindows[window.id] = (window.processID, window.layer)
        return true
    }

    static func isSignedShell(processID: pid_t, layer: Int) -> Bool {
        let dock = Int(CGWindowLevelForKey(.dockWindow))
        let identifier: String
        switch layer {
        case dock: identifier = "com.apple.dock"
        case dock + 1: identifier = "com.apple.notificationcenterui"
        default: return false
        }
        var code: SecCode?
        var requirement: SecRequirement?
        let rule = "anchor apple and identifier \"\(identifier)\""
        guard SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributePid: processID] as CFDictionary, [], &code) == errSecSuccess,
              let code, SecRequirementCreateWithString(rule as CFString, [], &requirement) == errSecSuccess,
              let requirement, SecCodeCheckValidity(code, [], requirement) == errSecSuccess else { return false }
        return true
    }

    private static func coversWholeDisplay(_ bounds: CGRect) -> Bool {
        var count: UInt32 = 0
        var ids = [CGDirectDisplayID](repeating: 0, count: 16)
        guard CGGetActiveDisplayList(16, &ids, &count) == .success else { return false }
        return ids.prefix(Int(count)).contains {
            let d = CGDisplayBounds($0)
            return abs(d.minX - bounds.minX) <= 1 && abs(d.minY - bounds.minY) <= 1
                && abs(d.width - bounds.width) <= 1 && abs(d.height - bounds.height) <= 1
        }
    }

    /// Asks the accessibility server which element receives a click at `point`, system-wide. True only when it belongs to the
    /// target process and its window frame is the target window's frame. Any error, timeout or mismatch is false.
    /// Calls are bounded by a short messaging timeout, so a target in this process whose main thread is blocked fails closed.
    private func hitTestProvesTarget(at point: CGPoint, targetBounds: CGRect) -> Bool {
        let timeout: Float = 0.05
        let systemWide = AXUIElementCreateSystemWide()
        AXUIElementSetMessagingTimeout(systemWide, timeout)
        var hit: AXUIElement?
        guard AXUIElementCopyElementAtPosition(systemWide, Float(point.x), Float(point.y), &hit) == .success, let hit else { return false }
        AXUIElementSetMessagingTimeout(hit, timeout)
        var pid: pid_t = 0
        guard AXUIElementGetPid(hit, &pid) == .success, pid == plan.window.processID else { return false }
        var window: AXUIElement = hit
        var role: CFTypeRef?
        let isWindow = AXUIElementCopyAttributeValue(hit, kAXRoleAttribute as CFString, &role) == .success
            && (role as? String) == kAXWindowRole
        if !isWindow {
            var ref: CFTypeRef?
            guard AXUIElementCopyAttributeValue(hit, kAXWindowAttribute as CFString, &ref) == .success,
                  let ref, CFGetTypeID(ref) == AXUIElementGetTypeID() else { return false }
            window = ref as! AXUIElement
            AXUIElementSetMessagingTimeout(window, timeout)
        }
        guard AXQuery.windowID(window) == Int64(plan.window.windowID) else { return false }
        var positionRef: CFTypeRef?, sizeRef: CFTypeRef?
        var position = CGPoint.zero, size = CGSize.zero
        guard AXUIElementCopyAttributeValue(window, kAXPositionAttribute as CFString, &positionRef) == .success,
              AXUIElementCopyAttributeValue(window, kAXSizeAttribute as CFString, &sizeRef) == .success,
              let positionRef, CFGetTypeID(positionRef) == AXValueGetTypeID(),
              let sizeRef, CFGetTypeID(sizeRef) == AXValueGetTypeID() else { return false }
        let positionValue = positionRef as! AXValue, sizeValue = sizeRef as! AXValue
        guard AXValueGetType(positionValue) == .cgPoint, AXValueGetType(sizeValue) == .cgSize,
              AXValueGetValue(positionValue, .cgPoint, &position),
              AXValueGetValue(sizeValue, .cgSize, &size) else { return false }
        let tolerance = plan.policy.geometryTolerance + 1
        return abs(position.x - targetBounds.minX) <= tolerance && abs(position.y - targetBounds.minY) <= tolerance
            && abs(size.width - targetBounds.width) <= tolerance && abs(size.height - targetBounds.height) <= tolerance
    }

    private typealias SetIntegerField = @convention(c) (UnsafeMutableRawPointer, UInt32, Int64) -> Void
    private typealias SetWindowLocation = @convention(c) (UnsafeMutableRawPointer, Double, Double) -> Void
    private static let skyLight = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_LAZY)
    private static func symbol(_ name: String) -> UnsafeMutableRawPointer? {
        dlsym(skyLight ?? UnsafeMutableRawPointer(bitPattern: -2), name) ?? dlsym(UnsafeMutableRawPointer(bitPattern: -2), name)
    }
    private static let setIntegerField = symbol("SLEventSetIntegerValueField").map { unsafeBitCast($0, to: SetIntegerField.self) }
    private static let setWindowLocation = symbol("CGEventSetWindowLocation").map { unsafeBitCast($0, to: SetWindowLocation.self) }

    /// Window-addressed targeting needs both private symbols. Without them nothing is posted.
    static var windowTargetingAvailable: Bool { setIntegerField != nil && setWindowLocation != nil }

    /// Window-addressed event stamped like Cua's `post_mouse_event_with_mode`: window-local point, click state (1),
    /// button number (3), touch subtype (7), window number (51), click group (58), window under pointer (91, 92), target pid (40).
    private func mouseEvent(_ type: CGEventType, at point: CGPoint, local: CGPoint, clickState: Int64, group: Int64) -> CGEvent? {
        Self.mouseEvent(type, at: point, local: local, clickState: clickState, group: group, target: plan.window, source: source)
    }

    static func mouseEvent(
        _ type: CGEventType, at point: CGPoint, local: CGPoint, clickState: Int64, group: Int64,
        target: PerryReactionWindow, source: CGEventSource?, button: CGMouseButton = .left
    ) -> CGEvent? {
        guard let setField = Self.setIntegerField, let setLocation = Self.setWindowLocation,
              let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button) else { return nil }
        let raw = Unmanaged.passUnretained(event).toOpaque()
        setLocation(raw, Double(local.x), Double(local.y))
        let window = Int64(target.windowID)
        let fields: [(UInt32, Int64)] = [
            (1, clickState), (3, Int64(button.rawValue)), (7, 3), (51, window), (58, group), (91, window), (92, window), (40, Int64(target.processID)),
        ]
        for (field, value) in fields { setField(raw, field, value) }
        return event
    }

    /// One line, the way a mouse wheel sends it.
    static func wheelEvent(_ lines: (x: Int32, y: Int32), at point: CGPoint, local: CGPoint, target: PerryReactionWindow, source: CGEventSource?) -> CGEvent? {
        guard let setField = Self.setIntegerField, let setLocation = Self.setWindowLocation,
              let event = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 2, wheel1: lines.y, wheel2: lines.x, wheel3: 0) else { return nil }
        event.location = point
        let raw = Unmanaged.passUnretained(event).toOpaque()
        setLocation(raw, Double(local.x), Double(local.y))
        let window = Int64(target.windowID)
        for (field, value) in [(51, window), (91, window), (92, window), (40, Int64(target.processID))] as [(UInt32, Int64)] { setField(raw, field, value) }
        return event
    }

    private func markUnresolved(_ index: Int) {
        awaiting = nil
        lock.withLock { report.unresolvedHit = index }
        continuation.yield(.unresolved(hitIndex: index))
        end(.refused(.unresolved))
    }

    private func refuse(_ reason: PerryReactionRefusal, endsSession: Bool) {
        let sequence = lock.withLock { () -> UInt64 in
            report.refusals[reason, default: 0] += 1
            return arrivals
        }
        continuation.yield(.refused(reason, sequence: sequence))
        if endsSession { end(.refused(reason)) }
    }

    private func end(_ reason: PerryReactionEndReason) {
        lock.lock()
        guard !ended else { lock.unlock(); return }
        ended = true
        report.endReason = reason
        pending = nil
        latestRaw = nil
        expiryItem?.cancel()
        expiryItem = nil
        if let stream {
            stopTask = Task { _ = try? await stream.stopCapture() }
        }
        lock.unlock()
        resolveFirstFrame(.failure(PerryReactionError.noFirstFrame))
        continuation.yield(.ended(reason))
        continuation.finish()
    }

    /// nil means the window list could not be read or an entry was malformed; callers must fail closed.
    static func windowInfo(_ windowID: CGWindowID, above: Bool, includingTarget: Bool = false) -> [WindowInfo]? {
        var options: CGWindowListOption = above ? [.optionOnScreenAboveWindow] : [.optionIncludingWindow]
        if includingTarget { options.insert(.optionIncludingWindow) }
        guard let list = WindowList.copy(options, windowID) else { return nil }
        var result: [WindowInfo] = []
        for entry in list {
            guard let boundsDict = entry[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation: boundsDict as CFDictionary),
                  let pid = (entry[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
                  let number = (entry[kCGWindowNumber as String] as? NSNumber)?.uint32Value else { return nil }
            if !above, number != windowID { continue }
            result.append(WindowInfo(
                id: number, bounds: bounds, processID: pid,
                layer: (entry[kCGWindowLayer as String] as? NSNumber)?.intValue ?? 0,
                alpha: (entry[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 1,
                isOnScreen: (entry[kCGWindowIsOnscreen as String] as? NSNumber)?.boolValue ?? false
            ))
        }
        return result
    }
}

extension Duration {
    var nanoseconds: UInt64 {
        UInt64(max(0, components.seconds)) * 1_000_000_000 + UInt64(max(0, components.attoseconds / 1_000_000_000))
    }
}
