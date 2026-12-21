import AppKit
import XCTest
@testable import Perry

private final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var flag: Bool
    private var count = 0

    init(_ value: Bool) { flag = value }

    func set(_ value: Bool) { lock.withLock { flag = value } }

    func read() -> Bool {
        lock.withLock {
            count += 1
            return flag
        }
    }

    var reads: Int { lock.withLock { count } }
}

private final class EventLog: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: [PerryReactionEvent] = []

    func append(_ event: PerryReactionEvent) { lock.withLock { stored.append(event) } }

    var events: [PerryReactionEvent] { lock.withLock { stored } }

    var hitCount: Int { events.reduce(0) { if case .hit = $1 { $0 + 1 } else { $0 } } }

    var effectCount: Int { events.reduce(0) { if case .effect = $1 { $0 + 1 } else { $0 } } }

    func refused(_ reason: PerryReactionRefusal) -> Int {
        events.reduce(0) { if case .refused(reason, _) = $1 { $0 + 1 } else { $0 } }
    }

    var unresolvedHits: [Int] {
        events.compactMap { if case .unresolved(let index) = $0 { index } else { nil } }
    }
}

private let fixtureColor = (r: 255, g: 0, b: 255)

@MainActor
private final class FixtureButton: NSButton {
    var downCount = 0
    var actionCount = 0
    var lastDownNs: UInt64 = 0
    var lastActionNs: UInt64 = 0
    var onDown: (() -> Void)?
    var hidesOnAction = false

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        NSColor(deviceRed: 1, green: 0, blue: 1, alpha: 1).setFill()
        bounds.fill()
    }

    override func mouseDown(with event: NSEvent) {
        downCount += 1
        lastDownNs = perryReactionNowNs()
        onDown?()
        super.mouseDown(with: event)
    }

    @objc func fired(_ sender: Any?) {
        actionCount += 1
        lastActionNs = perryReactionNowNs()
        if hidesOnAction { isHidden = true }
    }
}

@MainActor
private final class StrayCatcher: NSView {
    var strayDowns = 0

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func mouseDown(with event: NSEvent) { strayDowns += 1 }
}

@MainActor
private final class ReactionFixture {
    let window: NSWindow
    let catcher = StrayCatcher(frame: NSRect(x: 0, y: 0, width: 300, height: 200))
    let primary = FixtureButton(frame: NSRect(x: 190, y: 76, width: 48, height: 48))
    let decoy = FixtureButton(frame: NSRect(x: 60, y: 76, width: 48, height: 48))
    private let ticker = NSView(frame: NSRect(x: 8, y: 8, width: 16, height: 16))
    private var tickTask: Task<Void, Never>?

    init() {
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.title = "Perry reaction fixture"
        window.isReleasedWhenClosed = false
        window.animationBehavior = .none
        window.level = .normal
        window.tabbingMode = .disallowed
        window.backgroundColor = NSColor(deviceWhite: 0.16, alpha: 1)
        window.contentView = catcher
        for button in [primary, decoy] {
            button.isBordered = false
            button.title = ""
            button.target = button
            button.action = #selector(FixtureButton.fired(_:))
            catcher.addSubview(button)
        }
        decoy.isHidden = true
        ticker.wantsLayer = true
        catcher.addSubview(ticker)
        if let screen = NSScreen.screens.first {
            window.setFrameTopLeftPoint(NSPoint(x: screen.frame.minX + 280, y: screen.frame.maxY - 350))
        }
    }

    var windowID: CGWindowID { CGWindowID(window.windowNumber) }

    var totalActions: Int { primary.actionCount + decoy.actionCount }

    var baselineBounds: CGRect?

    var cgBounds: CGRect? {
        guard let raw = windowEntry?[kCGWindowBounds as String] as? NSDictionary else { return nil }
        return CGRect(dictionaryRepresentation: raw)
    }

    /// Stage Manager on the mini collapses a window whose app loses focus to an edge thumbnail, which moves its
    /// CGWindowList bounds (see scripts/lab/drill-target.swift). The tick keeps Perry frontmost, and its changing pixels
    /// keep ScreenCaptureKit delivering frames so a decision refused as stale is retried on the next one.
    func show() async -> Bool {
        bringForward()
        window.orderFrontRegardless()
        window.displayIfNeeded()
        tickTask = Task { @MainActor [weak self] in
            var light = false
            while !Task.isCancelled, let self {
                light.toggle()
                self.ticker.layer?.backgroundColor = NSColor(deviceWhite: light ? 0.55 : 0.35, alpha: 1).cgColor
                if !NSApp.isActive || !self.window.isKeyWindow { self.bringForward() }
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
        guard await settle(.seconds(3), { self.isOnScreen }) else { return false }
        return await awaitStableBounds()
    }

    func stopTicker() { tickTask?.cancel() }

    private func bringForward() {
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    private func awaitStableBounds() async -> Bool {
        var previous: CGRect?
        var identical = 0
        let deadline = ContinuousClock.now + .seconds(4)
        while ContinuousClock.now < deadline {
            let current = isOnScreen ? cgBounds : nil
            let fullSize = current.map { abs($0.width - window.frame.width) < 1 && abs($0.height - window.frame.height) < 1 } ?? false
            if fullSize, current == previous { identical += 1 } else { identical = 0 }
            previous = current
            if identical >= 3 {
                baselineBounds = current
                return true
            }
            try? await Task.sleep(for: .milliseconds(100))
        }
        return false
    }

    var windowEntry: [String: Any]? {
        (CGWindowListCopyWindowInfo([.optionIncludingWindow], windowID) as? [[String: Any]])?.first
    }

    var isOnScreen: Bool {
        guard let entry = windowEntry else { return false }
        return (entry[kCGWindowIsOnscreen as String] as? Bool) == true && (entry[kCGWindowLayer as String] as? Int) == 0
    }

    var windowDescription: String {
        guard let entry = windowEntry else { return "window \(windowID) not in CGWindowList" }
        let keys = [kCGWindowOwnerPID, kCGWindowLayer, kCGWindowAlpha, kCGWindowIsOnscreen, kCGWindowBounds]
        return "window \(windowID) " + keys.map { "\($0 as String)=\(entry[$0 as String].map { "\($0)" } ?? "nil")" }.joined(separator: " ")
            + " key=\(window.isKeyWindow) visible=\(window.isVisible) level=\(window.level.rawValue)"
    }

    /// Other apps' windows stacked above the fixture that contain the primary button's center, as the engine's
    /// cover check sees them.
    var windowsAbovePrimary: String {
        guard let bounds = cgBounds, let content = window.contentView else { return "bounds unknown" }
        let local = content.convert(NSPoint(x: primary.frame.midX, y: primary.frame.midY), to: nil)
        let point = CGPoint(x: bounds.minX + local.x, y: bounds.maxY - local.y)
        guard let above = PerryReactionSession.windowInfo(windowID, above: true) else { return "window list failed" }
        let hits = above.filter { $0.bounds.contains(point) }
        return "point=\(point) above=" + hits.map { "[pid \($0.processID) layer \($0.layer) alpha \($0.alpha) \($0.bounds)]" }.joined(separator: ", ")
    }

    func close() {
        tickTask?.cancel()
        tickTask = nil
        window.close()
    }
}

@MainActor
private func settle(_ timeout: Duration = .seconds(3), _ condition: () -> Bool) async -> Bool {
    let deadline = ContinuousClock.now + timeout
    while ContinuousClock.now < deadline {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return condition()
}

@MainActor
final class PerryReactionSafetyTests: XCTestCase {
    private var fixture: ReactionFixture!
    private var session: PerryReactionSession?
    private var lastReport: PerryReactionReport?
    private var boundsAtArm: CGRect?
    private let log = EventLog()

    override func setUp() async throws {
        try XCTSkipUnless(
            ProcessInfo.processInfo.environment["PERRY_LIVE_REACTION"] == "1",
            "Opt-in. Run on the Mac mini with TEST_RUNNER_PERRY_LIVE_REACTION=1 (see the command in the task report); it opens one disposable window and clicks only the test-owned button inside it"
        )
        fixture = ReactionFixture()
        let visible = await fixture.show()
        guard visible else {
            throw XCTSkip("Fixture window never became key, on screen at layer 0 with stable bounds; the mini needs a logged-in GUI session. \(fixture.windowDescription) baseline=\(String(describing: fixture.baselineBounds))")
        }
    }

    override func tearDown() async throws {
        if let active = session {
            active.revoke(.caller)
            lastReport = await active.finish()
            session = nil
        }
        if fixture != nil, let run = testRun, !run.hasSucceeded {
            let text = diagnostics()
            print("PerryReactionSafetyTests diagnostics for \(name)\n\(text)")
            let attachment = XCTAttachment(string: text)
            attachment.name = "reaction-diagnostics"
            attachment.lifetime = .keepAlways
            add(attachment)
        }
        fixture?.close()
    }

    private func diagnostics() -> String {
        var lines = [fixture.windowDescription]
        lines.append("windows over primary: \(fixture.windowsAbovePrimary)")
        lines.append("bounds stable baseline=\(String(describing: fixture.baselineBounds)) atArm=\(String(describing: boundsAtArm)) now=\(String(describing: fixture.cgBounds)) appActive=\(NSApp.isActive)")
        lines.append("fixture primary down=\(fixture.primary.downCount) action=\(fixture.primary.actionCount) hidden=\(fixture.primary.isHidden); decoy down=\(fixture.decoy.downCount) action=\(fixture.decoy.actionCount) hidden=\(fixture.decoy.isHidden); stray=\(fixture.catcher.strayDowns)")
        if let report = lastReport {
            lines.append("report frames=\(report.framesSeen) firstFrameNs=\(report.firstFrameNs) hits=\(report.hits.count) effects=\(report.effectNs.count) unresolved=\(String(describing: report.unresolvedHit)) end=\(report.endReason)")
            lines.append("report refusals=\(report.refusals.map { "\($0.key.rawValue)=\($0.value)" }.sorted().joined(separator: ","))")
        } else {
            lines.append("report: none (session not finished)")
        }
        let events = log.events
        lines.append("events(\(events.count)): " + events.prefix(40).map { "\($0)" }.joined(separator: " | "))
        return lines.joined(separator: "\n")
    }

    private func arm(
        maxActions: Int = 1,
        rearm: PerryRearm = .never,
        gap: Duration = .milliseconds(28),
        effectDeadline: Duration = .milliseconds(400),
        maxFrameAge: Duration = .milliseconds(40),
        consent: @escaping @Sendable () -> Bool = { true }
    ) async throws -> PerryReactionSession {
        let plan = PerryReactionPlan(
            runID: UUID(),
            window: PerryReactionWindow(processID: ProcessInfo.processInfo.processIdentifier, windowID: fixture.windowID),
            match: PerryPixelPatterns.uniqueBlob(color: fixtureColor, tolerance: 60, minArea: 200, maxArea: 20_000, mask: nil),
            policy: PerryReactionPolicy(
                maxActions: maxActions,
                expiresAfter: .seconds(20),
                downUpGap: gap,
                rearm: rearm,
                effectDeadline: effectDeadline,
                maxFrameAge: maxFrameAge
            ),
            consent: consent
        )
        let armed: PerryReactionSession
        boundsAtArm = fixture.cgBounds
        do {
            armed = try await PerryReactionEngine().arm(plan)
        } catch let error as PerryReactionError where error == .screenRecordingNotGranted || error == .accessibilityNotGranted {
            throw XCTSkip("Grant Perry Screen Recording and Accessibility on the mini: \(error)")
        }
        session = armed
        let sink = log
        Task.detached { for await event in armed.events { sink.append(event) } }
        return armed
    }

    private func finish() async throws -> PerryReactionReport {
        let active = try XCTUnwrap(session)
        session = nil
        let report = await active.finish()
        lastReport = report
        return report
    }

    private func assertQuiet(_ message: String, for duration: Duration = .milliseconds(600), file: StaticString = #filePath, line: UInt = #line) async {
        try? await Task.sleep(for: duration)
        XCTAssertEqual(fixture.totalActions, 0, message, file: file, line: line)
        XCTAssertEqual(fixture.primary.downCount + fixture.decoy.downCount, 0, message, file: file, line: line)
        XCTAssertEqual(fixture.catcher.strayDowns, 0, message, file: file, line: line)
        XCTAssertEqual(log.hitCount, 0, message, file: file, line: line)
    }

    private func isRevoked(_ reason: PerryReactionEndReason) -> Bool {
        switch reason {
        case .revoked, .refused(.revoked): true
        default: false
        }
    }

    func testTargetAppearingDuringMouseDownSurvivesReleaseWithoutAnotherFrame() async throws {
        fixture.primary.onDown = { [weak self] in
            self?.fixture.stopTicker()
            self?.fixture.primary.isHidden = true
            self?.fixture.decoy.isHidden = false
        }
        fixture.decoy.hidesOnAction = true
        _ = try await arm(maxActions: 2, rearm: .afterQuietFrame, gap: .milliseconds(160),
                          effectDeadline: .seconds(1), maxFrameAge: .milliseconds(400))
        let acted = await settle { self.fixture.decoy.actionCount == 1 }
        XCTAssertTrue(acted, diagnostics())
        let report = try await finish()
        XCTAssertEqual(report.hits.count, 2)
        guard report.hits.count == 2 else { return }
        XCTAssertLessThan(try XCTUnwrap(report.effectNs[0]), report.hits[0].upPostedNs)
        XCTAssertGreaterThanOrEqual(report.hits[1].downPostedNs, report.hits[0].upPostedNs)
        XCTAssertEqual(fixture.catcher.strayDowns, 0)
    }

    func testActionFiresOnMouseUpNotMouseDown() async throws {
        let gap = Duration.milliseconds(60)
        let consent = Flag(true)
        fixture.primary.hidesOnAction = true
        _ = try await arm(gap: gap) { consent.read() }

        let acted = await settle { self.fixture.primary.actionCount >= 1 }
        XCTAssertTrue(acted, "The fixture button never received the click")
        let seenEffect = await settle { self.log.effectCount >= 1 }
        XCTAssertTrue(seenEffect, "Target never reported gone after the click")
        try? await Task.sleep(for: .milliseconds(500))
        let report = try await finish()

        let button = fixture.primary
        XCTAssertEqual(button.actionCount, 1, "Exactly one action")
        XCTAssertEqual(button.downCount, 1)
        XCTAssertEqual(fixture.decoy.totalActionsAndDowns, 0)
        XCTAssertEqual(fixture.catcher.strayDowns, 0, "Nothing outside the button may be clicked")
        XCTAssertGreaterThanOrEqual(consent.reads, 1)
        let hit = try XCTUnwrap(report.hits.first)
        XCTAssertEqual(report.hits.count, 1)
        XCTAssertGreaterThanOrEqual(hit.upPostedNs, hit.downPostedNs + 20_000_000, "Up must follow down by about the configured gap")
        XCTAssertGreaterThanOrEqual(button.lastActionNs, button.lastDownNs + 20_000_000, "NSButton action must fire on mouse-up, not at mouse-down")
        XCTAssertGreaterThanOrEqual(button.lastActionNs, hit.downPostedNs + 20_000_000)
    }

    func testRevokeBeforeTargetAppearsPreventsAnyClick() async throws {
        fixture.primary.isHidden = true
        let armed = try await arm(maxActions: 5, rearm: .afterQuietFrame)
        try? await Task.sleep(for: .milliseconds(200))
        armed.revoke(.userStop)

        fixture.primary.isHidden = false
        fixture.primary.needsDisplay = true
        await assertQuiet("A revoked session must not click a target that appears afterwards")
        let report = try await finish()
        XCTAssertTrue(report.hits.isEmpty)
        XCTAssertTrue(isRevoked(report.endReason) || report.refusals[.revoked, default: 0] > 0, "End reason \(report.endReason)")
    }

    func testConsentWithdrawnRefusesEveryDispatch() async throws {
        let allow = Flag(false)
        _ = try await arm(maxActions: 5, rearm: .afterQuietFrame) { allow.read() }

        await assertQuiet("No consent, no click")
        XCTAssertGreaterThanOrEqual(allow.reads, 1, "Consent must be asked at dispatch")
        let report = try await finish()
        XCTAssertTrue(
            report.refusals[.consentLost, default: 0] > 0 || report.endReason == .refused(.consentLost),
            "refusals \(report.refusals) end \(report.endReason)"
        )
    }

    func testRevokeBetweenDownAndUpStillReleasesTheButton() async throws {
        let armed = try await arm(maxActions: 5, rearm: .afterQuietFrame, gap: .milliseconds(150))
        fixture.primary.onDown = { armed.revoke(.userStop) }

        let acted = await settle { self.fixture.primary.actionCount >= 1 }
        XCTAssertTrue(acted, "Up must still be posted after revoke so the button is not left pressed")
        try? await Task.sleep(for: .milliseconds(600))
        let report = try await finish()

        XCTAssertEqual(fixture.primary.downCount, 1)
        XCTAssertEqual(fixture.primary.actionCount, 1, "No second click after revoke")
        XCTAssertEqual(fixture.catcher.strayDowns, 0)
        XCTAssertEqual(report.hits.count, 1)
        XCTAssertTrue(isRevoked(report.endReason), "End reason \(report.endReason)")
    }

    func testStaleGeometryRefusesInsteadOfClicking() async throws {
        fixture.primary.isHidden = true
        _ = try await arm(maxActions: 5, rearm: .afterQuietFrame)
        try? await Task.sleep(for: .milliseconds(200))

        var frame = fixture.window.frame
        frame.size.width += 60
        fixture.window.setFrame(frame, display: true)
        try? await Task.sleep(for: .milliseconds(150))
        fixture.primary.isHidden = false
        fixture.primary.needsDisplay = true

        await assertQuiet("Bounds changed since arming, so the point is stale")
        let report = try await finish()
        XCTAssertTrue(
            report.refusals[.geometryChanged, default: 0] > 0 || report.endReason == .refused(.geometryChanged),
            "refusals \(report.refusals) end \(report.endReason)"
        )
    }

    func testSameTargetIsNotClickedTwiceWhileEffectIsUnresolved() async throws {
        _ = try await arm(maxActions: 5, rearm: .afterQuietFrame, effectDeadline: .milliseconds(150))

        let acted = await settle { self.fixture.primary.actionCount >= 1 }
        XCTAssertTrue(acted, "First click never landed")
        try? await Task.sleep(for: .milliseconds(1000))
        let report = try await finish()

        XCTAssertEqual(fixture.primary.actionCount, 1, "The unchanged target must not be clicked again")
        XCTAssertEqual(fixture.primary.downCount, 1)
        XCTAssertEqual(report.hits.count, 1)
        XCTAssertEqual(report.unresolvedHit, 0, "The missing effect must freeze the engine")
        XCTAssertEqual(fixture.catcher.strayDowns, 0)
    }

    func testTwoIdenticalTargetsAreRefusedUntilOneRemains() async throws {
        fixture.decoy.isHidden = false
        fixture.decoy.needsDisplay = true
        _ = try await arm()

        await assertQuiet("Two matching targets are ambiguous")
        let ambiguousSeen = log.refused(.ambiguous)
        XCTAssertGreaterThan(ambiguousSeen, 0, "Ambiguity must be reported as a refusal")

        fixture.decoy.isHidden = true
        let acted = await settle { self.fixture.totalActions >= 1 }
        XCTAssertTrue(acted, "Session must continue and click once a single target remains")
        try? await Task.sleep(for: .milliseconds(400))
        _ = try await finish()

        XCTAssertEqual(fixture.primary.actionCount, 1)
        XCTAssertEqual(fixture.decoy.actionCount, 0)
        XCTAssertEqual(fixture.decoy.downCount, 0)
        XCTAssertEqual(fixture.catcher.strayDowns, 0)
    }
}

private extension FixtureButton {
    var totalActionsAndDowns: Int { actionCount + downCount }
}
