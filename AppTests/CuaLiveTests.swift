import AppKit
import Foundation
import PerryBrain
import PerryCore
import XCTest
@testable import Perry

private let editorTarget = ScreenWindowTarget(
    bundleID: "com.example.Editor", processID: 42, windowID: 7, connectionGeneration: 0, sessionID: "test",
    title: "Notes", x: 10, y: 20, width: 400, height: 300, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
)

private func pngData(width: Int = 400, height: Int = 300) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
    )!
    return bitmap.representation(using: .png, properties: [:])!
}

private func liveReply(
    view: Int?,
    window: Int64 = 7,
    outline: String = "- [0] button \"OK\"\n- [1] text field \"Name\"",
    requested: Int = 0,
    attempted: Int = 0,
    completed: Int = 0,
    text: [String] = [],
    isError: Bool = false,
    missingReceipt: Bool = false,
    image: Bool = true
) -> JSONValue {
    var content: [JSONValue] = text.map { .object(["type": .string("text"), "text": .string($0)]) }
    if let view {
        content.append(.object(["type": .string("text"), "text": .string("Current view \(view) · window \(window)\n\(outline)")]))
        if image {
            content.append(.object([
                "type": .string("image"), "mimeType": .string("image/png"), "data": .string(pngData().base64EncodedString()),
            ]))
        }
    }
    return .object([
        "content": .array(content),
        "isError": .bool(isError),
        "_meta": .object(["ai.cua/live": .object([
            "view": view.map { .number(Double($0)) } ?? .null,
            "window": view == nil ? .null : .number(Double(window)),
            "source": .string("sampled"),
            "requested": .number(Double(requested)), "attempted": .number(Double(attempted)),
            "completed": .number(Double(completed)), "unattempted": .number(Double(requested - attempted)),
            "missing_receipt": .bool(missingReceipt),
            "timeline": .object(["duration_ms": .number(12), "steps": .array([]), "window_change_ms": .null]),
        ])]),
    ])
}

private final class TestClock: @unchecked Sendable {
    private let lock = NSLock()
    private var instant = ContinuousClock.now

    var now: ContinuousClock.Instant { lock.withLock { instant } }

    func advance(_ duration: Duration) { lock.withLock { instant = instant.advanced(by: duration) } }
}

private final class LaunchCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var value = -1

    func increment() -> Int { lock.withLock { value += 1; return value } }
}

private final class LaunchFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false

    var isSet: Bool { lock.withLock { value } }

    func set() { lock.withLock { value = true } }
}

private actor FakeLiveChannel: CuaLiveChannel {
    var version = "0.82.1"
    var hasComputer = true
    var schemaIsCurrent = true
    private var replies: [JSONValue]
    private(set) var calls: [JSONValue] = []
    private(set) var stopSignals = 0
    private(set) var terminated = false
    private var held: CheckedContinuation<JSONValue, Error>?
    private var holdNext = false
    private var failure: Error?
    private var terminateWaitsFor: LaunchFlag?
    private(set) var sawReplacementLaunchDuringTerminate = false

    init(replies: [JSONValue] = []) { self.replies = replies }

    func configure(version: String? = nil, hasComputer: Bool? = nil, schemaIsCurrent: Bool? = nil) {
        if let version { self.version = version }
        if let hasComputer { self.hasComputer = hasComputer }
        if let schemaIsCurrent { self.schemaIsCurrent = schemaIsCurrent }
    }

    func enqueue(_ reply: JSONValue) { replies.append(reply) }

    func terminateWaits(for flag: LaunchFlag) { terminateWaitsFor = flag }

    func holdNextCall() { holdNext = true }

    func failNextCall(with error: Error) { failure = error }

    var callCount: Int { calls.count }

    func initialize() async throws -> CuaLiveHandshake {
        CuaLiveHandshake(version: version, hasComputerTool: hasComputer, computerSchemaIsCurrent: schemaIsCurrent)
    }

    func computer(_ arguments: JSONValue, timeout: Duration) async throws -> JSONValue {
        calls.append(arguments)
        if let failure {
            self.failure = nil
            throw failure
        }
        if holdNext {
            holdNext = false
            return try await withCheckedThrowingContinuation { held = $0 }
        }
        guard !replies.isEmpty else { throw CuaLiveChannelError.closed }
        return replies.removeFirst()
    }

    func signalStop() async { stopSignals += 1 }

    func terminate() async throws {
        if let flag = terminateWaitsFor {
            for _ in 0..<200 where !flag.isSet { try? await Task.sleep(for: .milliseconds(5)) }
            sawReplacementLaunchDuringTerminate = flag.isSet
        }
        terminated = true
        held?.resume(throwing: CuaLiveChannelError.closed)
        held = nil
    }
}

private final class Tally: @unchecked Sendable {
    private let lock = NSLock()
    private var value = 0

    var count: Int { lock.withLock { value } }

    func bump() { lock.withLock { value += 1 } }
}

private func movedEditor(x: Double = 10, title: String = "Notes") -> ScreenWindowTarget {
    ScreenWindowTarget(
        bundleID: "com.example.Editor", processID: 42, windowID: 7, connectionGeneration: 0, sessionID: "test",
        title: title, x: x, y: 20, width: 400, height: 300, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
    )
}

private let editorHint = ScreenTargetHint(bundleID: "com.example.Editor", processID: 42, windowID: 7, windowTitle: "Notes")

final class CuaLiveTests: XCTestCase {
    override func setUp() {
        super.setUp()
        CuaLiveCapabilityCache.reset()
    }

    private func controller(
        _ channel: FakeLiveChannel,
        configuration: CuaLiveConfiguration = CuaLiveConfiguration(),
        driverURL: URL? = nil
    ) -> CuaLiveController {
        CuaLiveController(configuration: configuration, driverURL: driverURL, launcher: { _ in channel })
    }

    private func observed(_ live: CuaLiveController, _ channel: FakeLiveChannel, view: Int = 1) async throws -> ScreenLiveObservation {
        await channel.enqueue(liveReply(view: view))
        return try await live.observe(target: editorTarget)
    }

    func testALookAfterTheAppHadNoWindowStartsAFreshSession() async throws {
        let first = FakeLiveChannel(), second = FakeLiveChannel(), launches = Tally()
        let live = CuaLiveController(configuration: CuaLiveConfiguration(), driverURL: nil, launcher: { _ in
            launches.bump()
            return launches.count == 1 ? first : second
        })
        await first.enqueue(liveReply(view: nil, text: ["session ended"], isError: true))
        await second.enqueue(liveReply(view: 1))
        let view = try await live.observe(target: editorTarget)
        XCTAssertEqual(view.token.windowID, 7)
        XCTAssertEqual(launches.count, 2)
        let terminated = await first.terminated
        XCTAssertTrue(terminated)
    }

    func testALookThatHangsIsTriedOnceMoreInAFreshSession() async throws {
        let first = FakeLiveChannel(), second = FakeLiveChannel(), launches = Tally()
        let live = CuaLiveController(configuration: CuaLiveConfiguration(), driverURL: nil, launcher: { _ in
            launches.bump()
            return launches.count == 1 ? first : second
        })
        await first.failNextCall(with: CuaLiveChannelError.timedOut)
        await second.enqueue(liveReply(view: 1))
        let view = try await live.observe(target: editorTarget)
        XCTAssertEqual(view.token.windowID, 7)
        XCTAssertEqual(launches.count, 2)
    }

    func testObserveAsksForTheSelectedWindowAndReturnsAFreshSingleUseView() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let view = try await observed(live, channel)
        XCTAssertEqual(view.token.id, 1)
        XCTAssertEqual(view.token.windowID, 7)
        XCTAssertEqual(view.imageSize, CGSize(width: 400, height: 300))
        XCTAssertTrue(view.outline.contains("[1] text field \"Name\""))
        let calls = await channel.calls
        XCTAssertEqual(calls, [.object(["window": .number(7)])])
    }

    func testActionConsumesTheViewAndReturnsTheNextOneWithoutAnotherRead() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        await channel.enqueue(liveReply(
            view: 2, requested: 1, attempted: 1, completed: 1, text: ["1. click [0] ok (committed)"]
        ))
        let turn = try await live.act([.click(.point(x: 5, y: 6))], on: first.token)
        XCTAssertEqual(turn.outcome, .completed)
        XCTAssertEqual(turn.next?.token.id, 2)
        XCTAssertFalse(turn.sentUnconfirmed)
        let calls = await channel.calls
        XCTAssertEqual(calls.count, 2, "the next view came back with the receipt, so nothing was read again")
        XCTAssertEqual(calls[1], .object([
            "view": .number(1),
            "actions": .array([.object(["click": .object(["point": .array([.number(5), .number(6)])])])]),
        ]))
        do {
            _ = try await live.act([.click(.row(0))], on: first.token)
            XCTFail("a consumed view must never be used again")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .staleView)
        }
        let after = await channel.callCount
        XCTAssertEqual(after, 2)
    }

    func testSettleIsSentAsAnEventDrivenWaitNotASleep() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        await channel.enqueue(liveReply(view: 2, requested: 1, attempted: 1, completed: 1, text: ["1. click ok"]))
        _ = try await live.act([.click(.name("OK"))], on: first.token, settle: ScreenLiveSettle(trigger: .change, milliseconds: 300))
        let calls = await channel.calls
        XCTAssertEqual(calls[1]["wait_for"], .string("change"))
        XCTAssertEqual(calls[1]["wait_ms"], .number(300))
    }

    func testAViewOlderThanItsLifetimeIsRefusedBeforeAnythingIsSent() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel, configuration: CuaLiveConfiguration(maxViewAge: .milliseconds(1)))
        let view = try await observed(live, channel)
        try await Task.sleep(for: .milliseconds(30))
        do {
            _ = try await live.act([.key(.enter)], on: view.token)
            XCTFail("expected a stale view")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .staleView)
        }
        let count = await channel.callCount
        XCTAssertEqual(count, 1)
    }

    func testAnUncertainWriteIsNeverRetriedAndTheOldViewStaysDead() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let view = try await observed(live, channel)
        await channel.enqueue(liveReply(
            view: nil, requested: 2, attempted: 1, completed: 0,
            text: ["0/2 OK, 1 unattempted. Check effects before retrying.", "1. click [0] error: provider failed"], isError: true
        ))
        let turn = try await live.act([.click(.row(0)), .key(.enter)], on: view.token)
        XCTAssertEqual(turn.outcome, .uncertain)
        XCTAssertTrue(turn.mustNotRetry)
        XCTAssertNil(turn.next)
        let calls = await channel.callCount
        XCTAssertEqual(calls, 2)
        do {
            _ = try await live.act([.click(.row(0))], on: view.token)
            XCTFail("the controller must not resend on its own view")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .staleView)
        }
        let after = await channel.callCount
        XCTAssertEqual(after, 2)
    }

    func testAnyErrorAfterDispatchIsUncertainAndEndsTheSession() async throws {
        let errors: [Error] = [
            ScreenLiveError.unavailable("rpc"),
            ScreenLiveError.unsupported("rpc"),
            JSONRPCError(code: -32603, message: "internal"),
            CuaLiveChannelError.closed,
            CuaLiveChannelError.timedOut,
            URLError(.cannotParseResponse),
        ]
        for error in errors {
            let channel = FakeLiveChannel()
            let live = controller(channel)
            let view = try await observed(live, channel)
            await channel.failNextCall(with: error)
            do {
                _ = try await live.act([.click(.row(0))], on: view.token)
                XCTFail("\(error) must not look like success")
            } catch let thrown as ScreenLiveError {
                guard case .outcomeUncertain = thrown else { return XCTFail("\(error) became \(thrown)") }
            }
            let terminated = await channel.terminated
            XCTAssertTrue(terminated, "\(error) must end the session")
            do {
                _ = try await live.act([.click(.row(0))], on: view.token)
                XCTFail("the view must not be reusable")
            } catch let thrown as ScreenLiveError {
                XCTAssertEqual(thrown, .staleView)
            }
            let calls = await channel.callCount
            XCTAssertEqual(calls, 2, "\(error) must not be retried")
        }
    }

    func testADroppedLiveViewNeverFallsThroughToTheLegacyDriver() {
        let store = AgentObservationStore()
        let run = UUID()
        let token = ScreenLiveViewToken(id: 4, windowID: 7, processID: 1, session: UUID())
        store.store(
            AgentObservationStore.Snapshot(
                index: ElementIndex(elements: [], prefix: "e"), window: nil, screenshotData: nil,
                windowBoundsAX: nil, imageSize: CGSize(width: 10, height: 10), live: token
            ),
            runID: run
        )
        XCTAssertNotNil(store.snapshot(runID: run)?.live)
        XCTAssertEqual(store.snapshot(runID: run)?.liveDropped, false)
        store.dropLiveView(runID: run)
        XCTAssertNil(store.snapshot(runID: run)?.live)
        XCTAssertEqual(store.snapshot(runID: run)?.liveDropped, true)
        store.store(
            AgentObservationStore.Snapshot(index: ElementIndex(elements: [], prefix: "e"), window: nil, screenshotData: nil),
            runID: run
        )
        XCTAssertEqual(store.snapshot(runID: run)?.liveDropped, false, "a new observation clears the block")
    }

    func testARefusedActionIsReportedAsNotSentAndStoppedMidBatchIsNotUncertain() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        await channel.enqueue(liveReply(
            view: 2, requested: 1, attempted: 0, completed: 0,
            text: ["No actions sent.", "Windows changed before input (1 opened, 0 closed)."], isError: true
        ))
        let notSent = try await live.act([.click(.row(0))], on: first.token)
        XCTAssertEqual(notSent.outcome, .notSent)

        await channel.enqueue(liveReply(
            view: 3, requested: 2, attempted: 2, completed: 1,
            text: ["1/2 OK", "1. click [0] ok", "2. key refused: window changed"], isError: true
        ))
        let second = try XCTUnwrap(notSent.next)
        let partial = try await live.act([.click(.row(0)), .key(.enter)], on: second.token)
        XCTAssertEqual(partial.outcome, .stoppedBeforeNext)
        XCTAssertEqual(partial.completed, 1)
    }

    func testUnconfirmedSendsAreFlaggedSoNobodyReportsThemAsDone() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        await channel.enqueue(liveReply(
            view: 2, requested: 1, attempted: 1, completed: 1,
            text: ["Sent = outcome unconfirmed. Check the attached view. Do not repeat one-time actions.", "1. click [0] sent (possible no-op)"]
        ))
        let turn = try await live.act([.click(.row(0))], on: first.token)
        XCTAssertEqual(turn.outcome, .completed)
        XCTAssertTrue(turn.sentUnconfirmed)
    }

    func testClosedAdmissionSendsNothingAfterStop() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let view = try await observed(live, channel)
        live.gate.close()
        do {
            _ = try await live.act([.click(.row(0))], on: view.token)
            XCTFail("a stopped run must not send input")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .stopped)
        }
        let count = await channel.callCount
        XCTAssertEqual(count, 1)
        await live.stop()
        let signals = await channel.stopSignals
        let terminated = await channel.terminated
        XCTAssertEqual(signals, 1)
        XCTAssertTrue(terminated)
    }

    func testStopDuringAnInFlightActionReleasesTheDriverAndReportsUncertainty() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let view = try await observed(live, channel)
        await channel.holdNextCall()
        let acting = Task { try await live.act([.click(.row(0))], on: view.token) }
        while await channel.callCount < 2 { try await Task.sleep(for: .milliseconds(2)) }
        await live.stop()
        do {
            _ = try await acting.value
            XCTFail("the action was interrupted")
        } catch let error as ScreenLiveError {
            guard case .outcomeUncertain = error else { return XCTFail("expected uncertain, got \(error)") }
        }
        let signals = await channel.stopSignals
        let terminated = await channel.terminated
        XCTAssertEqual(signals, 1)
        XCTAssertTrue(terminated)
        XCTAssertFalse(live.gate.isOpen)
    }

    func testOnlyOneWriterRunsAtATime() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let view = try await observed(live, channel)
        await channel.holdNextCall()
        let first = Task { try await live.act([.click(.row(0))], on: view.token) }
        while await channel.callCount < 2 { try await Task.sleep(for: .milliseconds(2)) }
        do {
            _ = try await live.act([.click(.row(1))], on: view.token)
            XCTFail("a second writer must be refused")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .busy)
        }
        await live.stop()
        _ = try? await first.value
    }

    func testTextIsNeverSentToASecureFieldOrWithoutKnowingTheFocus() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        await channel.enqueue(liveReply(view: 1, outline: "- [0] button \"Go\"\n- [3] secure text field \"Password\""))
        let view = try await live.observe(target: editorTarget)
        for action in [
            ScreenLiveAction.type(.row(3), text: "hunter2"),
            .set(.name("Password"), value: "x"),
            .type(.point(x: 5, y: 5), text: "x"),
            .insert("x"),
        ] {
            do {
                _ = try await live.act([action], on: view.token)
                XCTFail("\(action) must be refused locally")
            } catch let error as ScreenLiveError {
                XCTAssertEqual(error, .protectedTarget)
            }
        }
        let count = await channel.callCount
        XCTAssertEqual(count, 1)
    }

    func testPointsOutsideTheViewImageAreRejectedLocally() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let view = try await observed(live, channel)
        for action in [
            ScreenLiveAction.click(.point(x: 400, y: 10)),
            .click(.point(x: -1, y: 10)),
            .drag(fromX: 1, fromY: 1, toX: 10, toY: 300),
            .scroll(x: 5, y: 999, direction: .down, amount: 1),
        ] {
            do {
                _ = try await live.act([action], on: view.token)
                XCTFail("\(action) is outside the picture")
            } catch let error as ScreenLiveError {
                guard case .invalidAction = error else { return XCTFail("expected invalid action, got \(error)") }
            }
        }
        let count = await channel.callCount
        XCTAssertEqual(count, 1)
        await channel.enqueue(liveReply(view: 2, requested: 1, attempted: 1, completed: 1, text: ["1. key ok"]))
        let retry = try await live.act([.key(.enter)], on: view.token)
        XCTAssertNotNil(retry, "a locally rejected request must not consume the view")
    }

    private func timedController(_ channel: FakeLiveChannel, clock: TestClock) -> CuaLiveController {
        CuaLiveController(
            configuration: CuaLiveConfiguration(), driverURL: nil, launcher: { _ in channel }, clock: { clock.now }
        )
    }

    func testAPinnedWindowReusesItsTargetPastTheTitleRecheckButAnUnpinnedHintDoesNot() async throws {
        let clock = TestClock()
        let channel = FakeLiveChannel()
        let live = timedController(channel, clock: clock)
        _ = try await observed(live, channel)
        let pinned = ScreenTargetHint(bundleID: "com.example.Editor", processID: 42, windowID: 7, windowTitle: nil)
        let loose = ScreenTargetHint(bundleID: "com.example.Editor")
        clock.advance(.seconds(1))
        let soon = await live.recentTarget(matching: loose)
        XCTAssertEqual(soon?.windowID, 7)
        clock.advance(.seconds(10))
        let looseLater = await live.recentTarget(matching: loose)
        XCTAssertNil(looseLater, "a hint that names no window must be re-resolved, the frontmost window may have changed")
        let nilLater = await live.recentTarget(matching: nil)
        XCTAssertNil(nilLater)
        let pinnedLater = await live.recentTarget(matching: pinned)
        XCTAssertEqual(pinnedLater?.windowID, 7, "an exact window id needs no listing round trip")
        let otherWindow = await live.recentTarget(matching: ScreenTargetHint(bundleID: "com.example.Editor", windowID: 8))
        XCTAssertNil(otherWindow)
        let renamed = await live.recentTarget(matching: ScreenTargetHint(windowID: 7, windowTitle: "Other"))
        XCTAssertNil(renamed, "a title that no longer matches falls back to resolving")
        clock.advance(.seconds(30))
        let expired = await live.recentTarget(matching: pinned)
        XCTAssertNil(expired)
    }

    func testAnActionRefreshesTheReusableTarget() async throws {
        let clock = TestClock()
        let channel = FakeLiveChannel()
        let live = timedController(channel, clock: clock)
        let first = try await observed(live, channel)
        clock.advance(.seconds(25))
        await channel.enqueue(liveReply(view: 2, requested: 1, attempted: 1, completed: 1, text: ["1. key ok"]))
        _ = try await live.act([.key(.enter)], on: first.token)
        clock.advance(.seconds(25))
        let pinned = ScreenTargetHint(windowID: 7)
        let reused = await live.recentTarget(matching: pinned)
        XCTAssertNotNil(reused, "the reply to the action confirmed the window 25 seconds ago, not 50")
    }

    func testSwitchingAppsLaunchesTheNextDriverWhileTheOldOneIsStillExiting() async throws {
        let launched = LaunchFlag()
        let old = FakeLiveChannel()
        await old.terminateWaits(for: launched)
        let replacement = FakeLiveChannel()
        let other = ScreenWindowTarget(
            bundleID: "com.example.Other", processID: 43, windowID: 9, connectionGeneration: 0, sessionID: "test",
            title: "Other", x: 0, y: 0, width: 400, height: 300, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
        )
        let channels = [old, replacement]
        let next = LaunchCounter()
        let live = CuaLiveController(configuration: CuaLiveConfiguration(), driverURL: nil, launcher: { _ in
            let index = next.increment()
            if index == 1 { launched.set() }
            return channels[index]
        })
        await old.enqueue(liveReply(view: 1))
        _ = try await live.observe(target: editorTarget)
        await replacement.enqueue(liveReply(view: 1, window: 9))
        let view = try await live.observe(target: other)
        XCTAssertEqual(view.token.windowID, 9)
        let overlapped = await old.sawReplacementLaunchDuringTerminate
        let oldTerminated = await old.terminated
        XCTAssertTrue(overlapped, "the old driver's exit must not delay the new launch")
        XCTAssertTrue(oldTerminated, "the old driver is still ended before observe returns")
    }

    func testTheControllerKeepsNoScreenshotAfterTheViewIsHandedOver() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        await channel.enqueue(liveReply(view: 1, outline: "- [0] button \"Go\"\n- [3] secure text field \"Password\""))
        let view = try await live.observe(target: editorTarget)
        await channel.enqueue(liveReply(
            view: 2, outline: "- [0] button \"Go\"\n- [3] secure text field \"Password\"",
            requested: 1, attempted: 1, completed: 1, text: ["1. click ok"]
        ))
        let turn = try await live.act([.click(.row(3))], on: view.token)
        XCTAssertEqual(turn.outcome, .completed, "a click on a secure row is allowed, only writing is refused")
        XCTAssertEqual(turn.next?.token.id, 2)
        let second = try XCTUnwrap(turn.next)
        do {
            _ = try await live.act([.type(.row(3), text: "x")], on: second.token)
            XCTFail("the secure row must still block writing from the slim view")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .protectedTarget)
        }
    }

    func testAVerifiedDriverSchemaIsRememberedPerBinaryAndVersion() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-schema-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let binary = directory.appendingPathComponent("cua-driver")
        try Data("a".utf8).write(to: binary)
        let key = CuaLiveCapabilityCache.schemaKey(executable: binary, version: "0.82.1")
        XCTAssertNotNil(key)
        XCTAssertFalse(CuaLiveCapabilityCache.isSchemaVerified(key))
        CuaLiveCapabilityCache.markSchemaVerified(key)
        XCTAssertTrue(CuaLiveCapabilityCache.isSchemaVerified(key))
        XCTAssertFalse(CuaLiveCapabilityCache.isSchemaVerified(CuaLiveCapabilityCache.schemaKey(executable: binary, version: "0.83.0")))
        try FileManager.default.setAttributes([.modificationDate: Date(timeIntervalSinceNow: 60)], ofItemAtPath: binary.path)
        XCTAssertFalse(
            CuaLiveCapabilityCache.isSchemaVerified(CuaLiveCapabilityCache.schemaKey(executable: binary, version: "0.82.1")),
            "a replaced binary is checked again"
        )
        XCTAssertNil(CuaLiveCapabilityCache.schemaKey(executable: binary, version: ""), "an unknown version is never trusted")
        CuaLiveCapabilityCache.reset()
        XCTAssertFalse(CuaLiveCapabilityCache.isSchemaVerified(key))
    }

    func testAnOldDriverIsUnsupportedAndRememberedWithoutRelaunching() async throws {
        let channel = FakeLiveChannel()
        await channel.configure(version: "0.38.0")
        let driver = URL(fileURLWithPath: "/tmp/perry-cua-live-test-driver")
        let live = controller(channel, driverURL: driver)
        do {
            _ = try await live.observe(target: editorTarget)
            XCTFail("expected unsupported")
        } catch let error as ScreenLiveError {
            guard case .unsupported = error else { return XCTFail("expected unsupported, got \(error)") }
        }
        let terminated = await channel.terminated
        XCTAssertTrue(terminated)
        let other = controller(FakeLiveChannel(), driverURL: driver)
        let availability = await other.availability()
        guard case .unsupported = availability else { return XCTFail("expected a remembered rejection") }
    }

    func testAChangedComputerSchemaIsUnsupported() async throws {
        let channel = FakeLiveChannel()
        await channel.configure(schemaIsCurrent: false)
        let live = controller(channel)
        do {
            _ = try await live.observe(target: editorTarget)
            XCTFail("expected unsupported")
        } catch let error as ScreenLiveError {
            guard case .unsupported = error else { return XCTFail("expected unsupported, got \(error)") }
        }
    }

    func testWindowNumberingThatDisagreesFallsBackAndStopsTryingAfterTwoMisses() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        for _ in 0..<2 {
            await channel.enqueue(liveReply(view: nil, text: ["window outside authorized app"], isError: true))
            do {
                _ = try await live.observe(target: editorTarget)
                XCTFail("expected a window mismatch")
            } catch let error as ScreenLiveError {
                XCTAssertEqual(error, .windowMismatch)
            }
        }
        let availability = await live.availability()
        guard case .unsupported = availability else { return XCTFail("expected live to be switched off, got \(availability)") }
    }

    func testAProtectedWindowTitleDiscardsTheFrameAndTheView() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let view = try await observed(live, channel)
        await channel.enqueue(liveReply(
            view: 2, window: 9, requested: 1, attempted: 1, completed: 1,
            text: ["1. click ok", "Windows: {\"9\":{\"title\":\"Sign in to your bank\",\"bounds\":{\"x\":0,\"y\":0,\"width\":400,\"height\":300}}}"]
        ))
        let turn = try await live.act([.click(.row(0))], on: view.token)
        XCTAssertNil(turn.next, "a window that turned sensitive must not reach the model")
        XCTAssertTrue(turn.summary.contains("sensitive"))
    }

    func testReportedWindowBoundsReplaceStaleOnes() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        await channel.enqueue(liveReply(
            view: 2, requested: 1, attempted: 1, completed: 1,
            text: ["1. key ok", "Windows: {\"7\":{\"title\":\"Notes\",\"bounds\":{\"x\":50,\"y\":60,\"width\":420,\"height\":310}}}"]
        ))
        let turn = try await live.act([.key(.enter)], on: first.token)
        let next = try XCTUnwrap(turn.next)
        XCTAssertEqual(next.target.x, 50)
        XCTAssertEqual(next.target.width, 420)
        XCTAssertFalse(next.windowChanged)
    }

    func testReplyParsingClassifiesEveryOutcome() {
        let ok = CuaLiveReply(liveReply(view: 2, requested: 2, attempted: 2, completed: 2, text: ["1. click [0] ok", "2. key ok (read back)"]))
        XCTAssertEqual(ok.outcome, .completed)
        XCTAssertEqual(ok.receipts.map(\.status), [.confirmed, .confirmed])
        let missing = CuaLiveReply(liveReply(view: nil, requested: 1, attempted: 1, completed: 0, isError: true, missingReceipt: true))
        XCTAssertEqual(missing.outcome, .uncertain)
        let none = CuaLiveReply(liveReply(view: nil, requested: 1, attempted: 0, completed: 0, isError: true))
        XCTAssertEqual(none.outcome, .notSent)
        let partial = CuaLiveReply(liveReply(
            view: 2, requested: 3, attempted: 1, completed: 1, text: ["1. click ok"], isError: true
        ))
        XCTAssertEqual(partial.outcome, .stoppedBeforeNext)
        let errored = CuaLiveReply(liveReply(
            view: nil, requested: 2, attempted: 2, completed: 1, text: ["1. click ok", "2. type partial: half typed"], isError: true
        ))
        XCTAssertEqual(errored.outcome, .uncertain)
        XCTAssertEqual(ScreenLiveAction.insert("x").wire, .object(["insert": .string("x")]))
    }

    func testActionsEncodeTheTypedControlForms() {
        XCTAssertEqual(ScreenLiveAction.click(.row(3)).wire, .object(["click": .object(["row": .number(3)])]))
        XCTAssertEqual(
            ScreenLiveAction.type(.name("Title"), text: "Draft").wire,
            .object(["type": .object(["name": .string("Title"), "value": .string("Draft")])])
        )
        XCTAssertEqual(
            ScreenLiveAction.set(.row(0), value: "Blue").wire,
            .object(["set": .object(["row": .number(0), "value": .string("Blue")])])
        )
        XCTAssertEqual(
            ScreenLiveAction.drag(fromX: 1, fromY: 2, toX: 3, toY: 4).wire,
            .object(["drag": .array([.number(1), .number(2), .number(3), .number(4)])])
        )
        XCTAssertEqual(ScreenLiveAction.shortcut(.selectAll).wire, .object(["shortcut": .string("select_all")]))
    }

    func testDriverVersionsCompareNumerically() {
        XCTAssertTrue(CuaLiveVersion.atLeast([0, 82, 1], [0, 82, 0]))
        XCTAssertTrue(CuaLiveVersion.atLeast([0, 100, 0], [0, 82, 0]))
        XCTAssertFalse(CuaLiveVersion.atLeast([0, 38, 0], [0, 82, 0]))
        XCTAssertNil(CuaLiveVersion.parse("latest"))
        XCTAssertEqual(CuaLiveVersion.parse("0.82.1"), [0, 82, 1])
        XCTAssertEqual(CuaLiveVersion.parse("0.82.1-experimental"), [0, 82, 1])
        XCTAssertFalse(CuaLiveVersion.atLeast([0, 81, 1], CuaLiveConfiguration().minimumDriverVersion))
        XCTAssertFalse(CuaLiveVersion.atLeast([0, 81, 2], CuaLiveConfiguration().minimumDriverVersion))
        XCTAssertTrue(CuaLiveVersion.atLeast([0, 82, 0], CuaLiveConfiguration().minimumDriverVersion))
    }

    func testDriver0811ReceiptsPredateTheCompactFormatSoItIsUnsupported() async throws {
        let channel = FakeLiveChannel()
        await channel.configure(version: "0.81.1")
        let live = controller(channel)
        do {
            _ = try await live.observe(target: editorTarget)
            XCTFail("0.81.1 must not be driven: compact receipts arrived in 0.81.2 and old tools left in 0.82.0")
        } catch let error as ScreenLiveError {
            guard case .unsupported(let reason) = error else { return XCTFail("expected unsupported, got \(error)") }
            XCTAssertTrue(reason.contains("0.81.1"))
        }
        let calls = await channel.callCount
        XCTAssertEqual(calls, 0, "nothing is sent to a driver below the floor")
    }

    private func processChannel() -> (channel: CuaLiveProcessChannel, commands: FileHandle, cleanup: () -> Void) {
        let input = Pipe()
        let output = Pipe()
        let rpc = JSONRPCConnection(
            readHandle: output.fileHandleForReading, writeHandle: input.fileHandleForWriting, stampsVersion: true
        )
        let manifest = FileManager.default.temporaryDirectory.appendingPathComponent("perry-live-\(UUID().uuidString).yaml")
        let channel = CuaLiveProcessChannel(
            process: Process(), rpc: rpc, input: input.fileHandleForWriting,
            output: output.fileHandleForReading, manifestURL: manifest
        )
        return (channel, input.fileHandleForReading, { try? output.fileHandleForWriting.close() })
    }

    private func stopRequests(in data: Data) -> Int {
        String(decoding: data, as: UTF8.self).split(separator: "\n").filter {
            guard let value = try? JSONValue(parsing: Data($0.utf8)) else { return false }
            return value["method"]?.stringValue == "tools/call"
                && value["params"]?["name"]?.stringValue == "computer"
                && value["params"]?["arguments"]?["stop"]?.boolValue == true
        }.count
    }

    func testStopRequestIsOnTheWireBeforeTheDriverPipeCloses() async throws {
        let (channel, commands, cleanup) = processChannel()
        defer { cleanup() }
        await channel.signalStop()
        try await channel.terminate()
        let written = try commands.readToEnd() ?? Data()
        XCTAssertEqual(stopRequests(in: written), 1, "terminate closed the pipe before the stop request was written")
    }

    func testStopFromAnAlreadyCancelledTaskStillWritesTheStopRequest() async throws {
        let (channel, commands, cleanup) = processChannel()
        defer { cleanup() }
        let stopping = Task {
            while !Task.isCancelled { await Task.yield() }
            await channel.signalStop()
            try await channel.terminate()
        }
        stopping.cancel()
        try await stopping.value
        let written = try commands.readToEnd() ?? Data()
        XCTAssertEqual(stopRequests(in: written), 1, "a cancelled run must still tell the driver to stop")
    }

    func testLiveManifestNamesOneAppAndNoDesktop() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("CuaLiveManifest-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: directory) }
        let url = try XCTUnwrap(CuaCapabilityManifest.materializeLive(
            into: directory, hostBundleID: "dev.perry.Perry", targetBundleID: "com.example.Editor"
        ))
        let yaml = try String(contentsOf: url, encoding: .utf8)
        XCTAssertTrue(yaml.contains("display: false"))
        XCTAssertEqual(yaml.components(separatedBy: "bundle_id:").count - 1, 1)
        XCTAssertTrue(yaml.contains("bundle_id: \"com.example.Editor\""))
        XCTAssertTrue(yaml.contains("launch: false"))
        for forbidden in ["launch_app", "kill_app", "hotkey", "invoke_menu", "bring_to_front", "get_desktop_state", "clipboard"] {
            XCTAssertFalse(yaml.contains(forbidden), "\(forbidden) must stay out of a live session")
        }
        XCTAssertNil(CuaCapabilityManifest.materializeLive(into: directory, hostBundleID: "dev.perry.Perry", targetBundleID: "dev.perry.Perry"))
        XCTAssertNil(CuaCapabilityManifest.materializeLive(into: directory, hostBundleID: "dev.perry.Perry", targetBundleID: "com.agilebits.onepassword7"))
        XCTAssertNil(CuaCapabilityManifest.materializeLive(into: directory, hostBundleID: "dev.perry.Perry", targetBundleID: "x\"\ninjected: true"))
    }

    func testLiveProcessIsLockedToOnePidInBoundedEmbeddedMode() {
        XCTAssertEqual(CuaLiveProcessChannel.arguments(processID: 42), ["mcp", "--direct", "--pid", "42"])
        let configuration = CuaDriverConfiguration(
            executableURL: URL(fileURLWithPath: "/tmp/cua-driver"),
            capabilityManifestURL: URL(fileURLWithPath: "/tmp/static.yaml"),
            hostBundleID: "dev.perry.Perry"
        )
        let environment = CuaLiveProcessChannel.environment(
            configuration: configuration, manifestURL: URL(fileURLWithPath: "/tmp/live.yaml")
        )
        XCTAssertEqual(environment["CUA_DRIVER_PERMISSION_MODE"], "bounded")
        XCTAssertEqual(environment["CUA_DRIVER_EMBEDDED"], "1")
        XCTAssertEqual(environment["CUA_DRIVER_CAPABILITY_MANIFEST_FILE"], "/tmp/live.yaml")
        XCTAssertEqual(environment["CUA_DRIVER_RS_TELEMETRY_ENABLED"], "0")
        XCTAssertNil(environment["CUA_DRIVER_WINDOW_CHANGE_TIMEOUT_MS"])
    }

    func testToolRouteRejectsBadCoordinatesInsteadOfClampingOrTrapping() throws {
        let size = CGSize(width: 400, height: 300)
        for point in [
            ComputerCoordinates(x: 400, y: 10), ComputerCoordinates(x: -0.5, y: 10), ComputerCoordinates(x: 10, y: 300),
            ComputerCoordinates(x: .nan, y: 1), ComputerCoordinates(x: 1, y: .infinity), ComputerCoordinates(x: 1e300, y: 1),
        ] {
            XCTAssertThrowsError(try LiveToolRoute.actions(for: .click(.point(point)), viewSize: size)) {
                XCTAssertEqual($0 as? LiveToolRouteError, .outsideView, "\(point)")
            }
        }
        XCTAssertThrowsError(try LiveToolRoute.actions(
            for: .drag(from: ComputerCoordinates(x: 1, y: 1), to: ComputerCoordinates(x: 500, y: 1), durationMilliseconds: nil, steps: nil),
            viewSize: size
        ))
        let ok = try LiveToolRoute.actions(for: .click(.point(ComputerCoordinates(x: 399.9, y: 0))), viewSize: size)
        XCTAssertEqual(ok, [.click(.point(x: 399, y: 0))])
    }

    func testToolRouteMapsTargetsWithoutGuessing() throws {
        let size = CGSize(width: 400, height: 300)
        XCTAssertEqual(
            try LiveToolRoute.actions(for: .click(.label("Save", point: nil)), viewSize: size),
            [.click(.name("Save"))]
        )
        XCTAssertEqual(
            try LiveToolRoute.actions(for: .click(.label("Save", point: ComputerCoordinates(x: 5, y: 6))), viewSize: size),
            [.click(.point(x: 5, y: 6))],
            "the point came from this very view, so it wins over a name that could match twice"
        )
        XCTAssertEqual(try LiveToolRoute.actions(for: .typeText(text: "hi", target: nil), viewSize: size), [.insert("hi")])
        XCTAssertEqual(try LiveToolRoute.actions(for: .pressKey(key: "return", modifiers: nil, target: nil), viewSize: size), [.key(.enter)])
        XCTAssertEqual(try LiveToolRoute.actions(for: .hotkey(keys: ["cmd", "s"], target: nil), viewSize: size), [.shortcut(.save)])
        XCTAssertThrowsError(try LiveToolRoute.actions(for: .hotkey(keys: ["cmd", "q"], target: nil), viewSize: size))
        XCTAssertThrowsError(try LiveToolRoute.actions(for: .pressKey(key: "a", modifiers: ["cmd", "shift"], target: nil), viewSize: size))
        XCTAssertThrowsError(try LiveToolRoute.actions(for: .setValue(value: "x", target: .point(ComputerCoordinates(x: 1, y: 1))), viewSize: size))
        XCTAssertThrowsError(try LiveToolRoute.actions(for: .steps([]), viewSize: size))
        XCTAssertThrowsError(try LiveToolRoute.actions(for: .steps(Array(repeating: .pressKey(key: "tab", modifiers: nil, target: nil), count: 13)), viewSize: size))
    }

    func testToolRouteRefusesSemanticsLiveCannotHonour() throws {
        let size = CGSize(width: 400, height: 300)
        let point = ComputerCoordinates(x: 10, y: 10)
        let unsupported: [ComputerAction.Operation] = [
            .pressKey(key: "tab", modifiers: nil, target: .label("Name", point: nil)),
            .hotkey(keys: ["cmd", "s"], target: .point(point)),
            .scroll(direction: .down, amount: 3, by: .page, target: nil),
            .scroll(direction: .down, amount: 3, by: nil, target: .label("List", point: nil)),
            .scroll(direction: .down, amount: 3, by: nil, target: .element(id: "e1", label: nil, point: point)),
            .drag(from: point, to: ComputerCoordinates(x: 20, y: 20), durationMilliseconds: 500, steps: nil),
            .drag(from: point, to: ComputerCoordinates(x: 20, y: 20), durationMilliseconds: nil, steps: 8),
            .setValue(value: "x", target: .label("Name", point: point)),
            .setValue(value: "x", target: .element(id: "e1", label: "Name", point: nil)),
            .click(.element(id: "e1", label: "Save", point: nil)),
            .click(.label("  ", point: nil)),
        ]
        for operation in unsupported {
            XCTAssertThrowsError(try LiveToolRoute.actions(for: operation, viewSize: size), "\(operation)") {
                XCTAssertEqual($0 as? LiveToolRouteError, .unsupported, "\(operation)")
            }
        }
        XCTAssertEqual(
            try LiveToolRoute.actions(for: .scroll(direction: .down, amount: 3, by: .line, target: .point(point)), viewSize: size),
            [.scroll(x: 10, y: 10, direction: .down, amount: 3)]
        )
        XCTAssertEqual(
            try LiveToolRoute.actions(for: .setValue(value: "x", target: .label("Name", point: nil)), viewSize: size),
            [.set(.name("Name"), value: "x")]
        )
        for bad in [CGSize(width: CGFloat.infinity, height: 10), CGSize(width: CGFloat.nan, height: 10), CGSize(width: 1e300, height: 1e300)] {
            XCTAssertThrowsError(try LiveToolRoute.actions(for: .scroll(direction: .up, amount: 1, by: nil, target: nil), viewSize: bad))
        }
    }

    func testMalformedLiveMetadataIsUncertainNotATrap() {
        for bad in [Double.nan, .infinity, 1e300, -1e300, 0.5] {
            var reply = liveReply(view: 2, requested: 1, attempted: 1, completed: 1, text: ["1. click ok"])
            guard case .object(var top) = reply, case .object(var meta)? = top["_meta"],
                  case .object(var live)? = meta["ai.cua/live"] else { return XCTFail("shape") }
            live["completed"] = .number(bad)
            live["view"] = .number(bad)
            meta["ai.cua/live"] = .object(live)
            top["_meta"] = .object(meta)
            reply = .object(top)
            let parsed = CuaLiveReply(reply)
            XCTAssertNil(parsed.meta.view, "\(bad)")
            XCTAssertEqual(parsed.outcome, .uncertain, "\(bad)")
        }
    }

    func testClickSettlesOnAChangeAndKeysOnAShorterOne() {
        XCTAssertEqual(LiveToolRoute.settle(for: .click(.point(ComputerCoordinates(x: 1, y: 1)))), ScreenLiveSettle(trigger: .change, milliseconds: 300))
        XCTAssertEqual(LiveToolRoute.settle(for: .pressKey(key: "tab", modifiers: nil, target: nil)), ScreenLiveSettle(trigger: .change, milliseconds: 250))
        XCTAssertNil(LiveToolRoute.settle(for: .typeText(text: "x", target: nil)))
    }

    private func prewarmingController(
        _ channel: FakeLiveChannel, launches: Tally, delay: Duration = .milliseconds(60),
        probe: @escaping CuaLiveWindowProbe.Read = { _ in nil }
    ) -> CuaLiveController {
        CuaLiveController(configuration: CuaLiveConfiguration(), driverURL: nil, launcher: { _ in
            launches.bump()
            try? await Task.sleep(for: delay)
            return channel
        }, windowProbe: probe)
    }

    func testPrewarmStartsTheDriverOnceAndTheObserveJoinsItInsteadOfLaunchingAgain() async throws {
        let channel = FakeLiveChannel()
        let launches = Tally()
        let live = prewarmingController(channel, launches: launches)
        await live.prewarm(for: editorHint)
        await live.prewarm(for: editorHint)
        await channel.enqueue(liveReply(view: 1))
        let view = try await live.observe(target: editorTarget)
        XCTAssertEqual(view.token.windowID, 7)
        XCTAssertEqual(launches.count, 1, "a second prewarm and the observe share the one launch")
        let calls = await channel.calls
        XCTAssertEqual(calls, [.object(["window": .number(7)])], "prewarming captures nothing; only observe asks for a view")
    }

    func testPrewarmNeedsAProcessABundleAnOpenGateAnAllowedAppAndNoSession() async throws {
        let channel = FakeLiveChannel()
        let launches = Tally()
        let live = prewarmingController(channel, launches: launches, delay: .zero)
        await live.prewarm(for: nil)
        await live.prewarm(for: ScreenTargetHint(bundleID: "com.example.Editor"))
        await live.prewarm(for: ScreenTargetHint(processID: 42))
        await live.prewarm(for: ScreenTargetHint(bundleID: "com.bitwarden.desktop", processID: 42))
        await live.prewarm(for: ScreenTargetHint(bundleID: "com.example.Editor", processID: 42, windowTitle: "Sign in to your bank"))
        try await Task.sleep(for: .milliseconds(40))
        XCTAssertEqual(launches.count, 0)
        await channel.enqueue(liveReply(view: 1))
        _ = try await live.observe(target: editorTarget)
        XCTAssertEqual(launches.count, 1)
        await live.prewarm(for: editorHint)
        try await Task.sleep(for: .milliseconds(40))
        XCTAssertEqual(launches.count, 1, "a session already exists, so nothing more starts")
        await live.stop()
        let stoppedLaunches = Tally()
        let stopped = prewarmingController(FakeLiveChannel(), launches: stoppedLaunches, delay: .zero)
        stopped.gate.close()
        await stopped.prewarm(for: editorHint)
        try await Task.sleep(for: .milliseconds(40))
        XCTAssertEqual(stoppedLaunches.count, 0, "a stopped run never starts a driver")
    }

    func testStopDuringAPrewarmEndsTheDriverThatFinishesLaunchingAndKeepsItOut() async throws {
        let channel = FakeLiveChannel()
        let launches = Tally()
        let live = prewarmingController(channel, launches: launches, delay: .milliseconds(80))
        await live.prewarm(for: editorHint)
        try await Task.sleep(for: .milliseconds(20))
        await live.stop()
        try await Task.sleep(for: .milliseconds(160))
        let terminated = await channel.terminated
        XCTAssertTrue(terminated, "the driver that finished launching after Stop must be ended")
        await channel.enqueue(liveReply(view: 1))
        do {
            _ = try await live.observe(target: editorTarget)
            XCTFail("a stopped run must not observe")
        } catch let error as ScreenLiveError {
            XCTAssertTrue(error == .stopped || error == .unavailable("screen control was stopped"), "\(error)")
        }
        let calls = await channel.callCount
        XCTAssertEqual(calls, 0)
    }

    func testAReusedTargetThatStillMatchesIsServedAndTheProbeRanOnce() async throws {
        let channel = FakeLiveChannel()
        let probes = Tally()
        let live = prewarmingController(channel, launches: Tally(), delay: .zero, probe: { _ in
            probes.bump()
            return movedEditor()
        })
        await channel.enqueue(liveReply(view: 1))
        let view = try await live.observe(target: editorTarget, reused: true)
        XCTAssertEqual(view.token.id, 1)
        XCTAssertEqual(probes.count, 1)
    }

    func testAFreshlyResolvedTargetNeverPaysForTheProbe() async throws {
        let channel = FakeLiveChannel()
        let probes = Tally()
        let live = prewarmingController(channel, launches: Tally(), delay: .zero, probe: { _ in
            probes.bump()
            return nil
        })
        _ = try await observed(live, channel)
        XCTAssertEqual(probes.count, 0)
    }

    func testAReusedTargetWhoseWindowMovedOrRenamedIsDroppedAndAuthorizesNothing() async throws {
        for fresh in [movedEditor(x: 90), movedEditor(title: "Sign in")] {
            let channel = FakeLiveChannel()
            let live = prewarmingController(channel, launches: Tally(), delay: .zero, probe: { _ in fresh })
            await channel.enqueue(liveReply(view: 1))
            do {
                _ = try await live.observe(target: editorTarget, reused: true)
                XCTFail("a changed window must not be served from a reused target")
            } catch let error as ScreenLiveError {
                XCTAssertEqual(error, .staleView)
            }
            let reusable = await live.recentTarget(matching: ScreenTargetHint(windowID: 7))
            XCTAssertNil(reusable, "the next observe must resolve the window again")
            await channel.enqueue(liveReply(view: 2, requested: 1, attempted: 1, completed: 1, text: ["1. key ok"]))
            do {
                _ = try await live.act([.key(.enter)], on: ScreenLiveViewToken(id: 1, windowID: 7, processID: 42, session: UUID()))
                XCTFail("the dropped view must not be actable")
            } catch let error as ScreenLiveError {
                XCTAssertEqual(error, .staleView)
            }
            let calls = await channel.callCount
            XCTAssertEqual(calls, 1, "only the observe reached the driver")
        }
    }

    func testAReusedTargetThatCannotBeProvedNeedsTheDriverToReportItsWindow() async throws {
        let silent = FakeLiveChannel()
        let unprovable = prewarmingController(silent, launches: Tally(), delay: .zero)
        await silent.enqueue(liveReply(view: 1))
        do {
            _ = try await unprovable.observe(target: editorTarget, reused: true)
            XCTFail("nothing vouched for the reused title and frame")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .staleView)
        }
        await silent.enqueue(liveReply(view: 2, text: [#"Windows: {"7":{"title":"Notes"}}"#]))
        do {
            _ = try await unprovable.observe(target: editorTarget, reused: true)
            XCTFail("A title alone cannot prove the reused frame")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .staleView)
        }
        let reporting = FakeLiveChannel()
        let reported = prewarmingController(reporting, launches: Tally(), delay: .zero)
        await reporting.enqueue(liveReply(
            view: 1, text: ["Windows: {\"7\":{\"title\":\"Notes\",\"bounds\":{\"x\":10,\"y\":20,\"width\":400,\"height\":300}}}"]
        ))
        let view = try await reported.observe(target: editorTarget, reused: true)
        XCTAssertEqual(view.token.windowID, 7)
    }

    func testAReusedTargetBlockedBySensitiveTitleStaysBlockedEvenWhenTheProbeAgrees() async throws {
        let channel = FakeLiveChannel()
        let live = prewarmingController(channel, launches: Tally(), delay: .zero, probe: { _ in movedEditor(title: "Sign in to your bank") })
        await channel.enqueue(liveReply(
            view: 1, text: ["Windows: {\"7\":{\"title\":\"Sign in to your bank\",\"bounds\":{\"x\":10,\"y\":20,\"width\":400,\"height\":300}}}"]
        ))
        do {
            _ = try await live.observe(target: editorTarget, reused: true)
            XCTFail("a protected title must never reach the model")
        } catch let error as ScreenLiveError {
            XCTAssertEqual(error, .protectedTarget)
        }
    }

    func testProbeAgreementIsExactOnIdentityAndTitleAndTolerantOnlyOfRounding() {
        XCTAssertTrue(CuaLiveWindowProbe.agrees(movedEditor(), editorTarget))
        XCTAssertTrue(CuaLiveWindowProbe.agrees(movedEditor(x: 10.4), editorTarget))
        XCTAssertFalse(CuaLiveWindowProbe.agrees(movedEditor(x: 11), editorTarget))
        XCTAssertFalse(CuaLiveWindowProbe.agrees(movedEditor(title: "notes"), editorTarget))
        let otherWindow = ScreenWindowTarget(
            bundleID: "com.example.Editor", processID: 42, windowID: 8, connectionGeneration: 0, sessionID: "test",
            title: "Notes", x: 10, y: 20, width: 400, height: 300, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
        )
        XCTAssertFalse(CuaLiveWindowProbe.agrees(otherWindow, editorTarget))
        let otherProcess = ScreenWindowTarget(
            bundleID: "com.example.Editor", processID: 43, windowID: 7, connectionGeneration: 0, sessionID: "test",
            title: "Notes", x: 10, y: 20, width: 400, height: 300, zIndex: 0, isOnScreen: true, isOnCurrentSpace: true
        )
        XCTAssertFalse(CuaLiveWindowProbe.agrees(otherProcess, editorTarget))
    }

    func testTheProbeReadsNothingForAWindowThatDoesNotExist() {
        let missing = ScreenWindowTarget(
            bundleID: "com.example.Missing", processID: 1, windowID: 999_999_999, connectionGeneration: 0, sessionID: "test",
            title: "", x: 0, y: 0, width: 10, height: 10, zIndex: nil, isOnScreen: true, isOnCurrentSpace: true
        )
        XCTAssertNil(CuaLiveWindowProbe.current(missing))
    }

    func testTheWorkerPrewarmStartsTheLiveDriverForAHintedTargetAndNotWithoutOne() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-live-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let launches = Tally()
        let channel = FakeLiveChannel()
        let service = ScreenWorkerService(
            configuration: CuaDriverConfiguration(
                executableURL: URL(fileURLWithPath: "/usr/bin/true"),
                capabilityManifestURL: directory.appendingPathComponent("manifest.yaml"),
                hostBundleID: "dev.perry.PerryTests"
            ),
            liveConfiguration: CuaLiveConfiguration(),
            liveLauncher: { _ in
                launches.bump()
                return channel
            }
        )
        try await service.withWorker(scope: .background, resources: []) { handle in
            await handle.prewarmDriver()
            XCTAssertEqual(launches.count, 0, "no target, so no live driver")
            await handle.prewarmDriver(target: editorHint)
            for _ in 0..<100 where launches.count == 0 { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertEqual(launches.count, 1)
        }
    }

    func testWorkerRetirementClosesLiveAdmissionBeforeAnythingElse() async throws {
        let channel = FakeLiveChannel()
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-live-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let service = ScreenWorkerService(
            configuration: CuaDriverConfiguration(
                executableURL: URL(fileURLWithPath: "/usr/bin/true"),
                capabilityManifestURL: directory.appendingPathComponent("manifest.yaml"),
                hostBundleID: "dev.perry.PerryTests"
            ),
            liveConfiguration: CuaLiveConfiguration(),
            liveLauncher: { _ in channel }
        )
        let probed = expectation(description: "worker parked")
        let task = Task {
            try await service.withWorker(scope: .background, resources: []) { handle in
                let before = await handle.liveAvailability()
                XCTAssertEqual(before, .available)
                probed.fulfill()
                try await Task.sleep(for: .seconds(30))
            }
        }
        await fulfillment(of: [probed], timeout: 2)
        task.cancel()
        _ = await task.result
        let guide = try await service.withWorker(scope: .guide, resources: []) { await $0.liveAvailability() }
        XCTAssertEqual(guide, .disabled, "only run workers get a live session")
    }

    /// Runs one click through the live tool route and returns what the model is told and what Perry would tell the user.
    private func liveClick(_ after: JSONValue, finish: JSONValue = .object([:])) async throws -> (result: ToolResult, finished: String?) {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        let store = AgentObservationStore(), run = UUID()
        _ = LiveToolRoute.present(first, observations: store, runID: run)
        await channel.enqueue(after)
        let turn = try await live.act([.click(.point(x: 5, y: 6))], on: first.token)
        let result = LiveToolRoute.report(
            turn, callID: "c", name: "ui.click", message: "Clicked.", finish: FinishClaim(finish),
            before: store.snapshot(runID: run)?.liveRows, observations: store, runID: run
        )
        return (result, store.finishedText(callID: "c", runID: run))
    }

    private let clicked = "1. click sent"
    private let done = JSONValue.object(["doneWhen": .string("Sound output"), "say": .string("Opened Sound.")])

    func testARowNumberOnlyWorksInTheViewItWasReadFrom() async throws {
        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        let store = AgentObservationStore(), run = UUID()
        _ = LiveToolRoute.present(first, observations: store, runID: run)
        let shown = try XCTUnwrap(store.snapshot(runID: run))
        let (row, name) = try XCTUnwrap(shown.liveNames.first)
        for id in ["\(row)", "[\(row)]", "\(first.token.id):\(row)", "\(first.token.id):[\(row)]"] {
            XCTAssertEqual(shown.liveControl(id, sawLatest: false)?.name, name, id)
        }
        for id in ["e\(row)", "99", "\(first.token.id):99", "\(first.token.id + 1):\(row)", "-1", "", "1:2:3"] {
            XCTAssertNil(shown.liveControl(id, sawLatest: false), id)
        }

        await channel.enqueue(liveReply(view: first.token.id + 1, outline: "- [\(row)] AXButton \"Delete\"", requested: 1, attempted: 1, completed: 1, text: [clicked]))
        let turn = try await live.act([.click(.row(row))], on: first.token)
        _ = LiveToolRoute.present(try XCTUnwrap(turn.next), observations: store, runID: run)
        let next = try XCTUnwrap(store.snapshot(runID: run))
        XCTAssertNil(next.liveControl("\(row)", sawLatest: false), "the same number is a different control now")
        XCTAssertNil(next.liveControl("\(first.token.id):\(row)", sawLatest: true))
        XCTAssertEqual(next.liveControl("\(row)", sawLatest: true)?.name, "Delete")
        XCTAssertEqual(next.liveControl("\(first.token.id + 1):\(row)", sawLatest: false)?.name, "Delete")

        store.dropLiveView(runID: run)
        XCTAssertNil(store.snapshot(runID: run)?.liveControl("\(first.token.id + 1):\(row)", sawLatest: false))

        let size = CGSize(width: 400, height: 300)
        XCTAssertEqual(try LiveToolRoute.actions(for: .click(.element(id: "4", label: "OK", point: nil)), viewSize: size), [.click(.row(4))])
        XCTAssertThrowsError(try LiveToolRoute.actions(for: .click(.element(id: "e4", label: "OK", point: nil)), viewSize: size))
    }

    func testAnUnconfirmedClickIsAnErrorOnlyWhenTheWindowLooksTheSame() async throws {
        let same = try await liveClick(liveReply(view: 2, requested: 1, attempted: 1, completed: 1, text: [clicked]), finish: done)
        XCTAssertTrue(same.result.isError)
        XCTAssertNil(same.finished)
        let moved = "- [4] button \"OK\" @(3,4) 20x10\n- [9] text field \"Name\""
        let shifted = try await liveClick(liveReply(view: 2, outline: moved, requested: 1, attempted: 1, completed: 1, text: [clicked]))
        XCTAssertTrue(shifted.result.isError, "new row numbers and positions are not a change")
        let changed = try await liveClick(liveReply(view: 2, outline: "- [0] AXHeading \"Sound output\"", requested: 1, attempted: 1, completed: 1, text: [clicked]))
        XCTAssertFalse(changed.result.isError)
        XCTAssertNil(changed.finished, "the model did not say it was done")
        guard case .text(let told)? = changed.result.content.first else { return XCTFail("no text") }
        XCTAssertTrue(told.contains("the window changed"))
        guard case .text(let still)? = same.result.content.first else { return XCTFail("no text") }
        XCTAssertTrue(still.contains(LiveToolRoute.noChange))
    }

    func testAnOpenMenuComesWithItsChoices() async {
        let menu = ToolResult.text("1", "done. controls: window_id=4 pid=6 size=96x285 elements=0 ui_tree_revision=1")
        let named = await LiveToolRoute.addingMenu(to: menu) { "In front: TextEdit\nmenu choice: None | Bullet" }
        guard case .text(let told)? = named.content.last else { return XCTFail("no choices") }
        XCTAssertTrue(told.hasSuffix("menu choice: None | Bullet"))
        let unread = await LiveToolRoute.addingMenu(to: menu) { "In front: TextEdit" }
        XCTAssertEqual(unread.content.count, 1)
        let window = await LiveToolRoute.addingMenu(to: .text("1", "done. size=96x285 elements=12 ")) { "menu choice: None" }
        XCTAssertEqual(window.content.count, 1)
    }

    func testOneFailedLookDoesNotGiveUpTheFastWay() {
        let store = AgentObservationStore(), runID = UUID()
        for _ in 0..<2 { store.disableLive(runID: runID) }
        XCTAssertFalse(store.isLiveOff(runID: runID))
        store.disableLive(runID: runID)
        XCTAssertTrue(store.isLiveOff(runID: runID))
        store.remove(runID: runID)
        XCTAssertFalse(store.isLiveOff(runID: runID))
        store.disableLive(runID: runID, forGood: true)
        XCTAssertTrue(store.isLiveOff(runID: runID))
    }

    func testStepsTheDriverHasNoWordForAreReworded() {
        XCTAssertEqual([0, 3, 50, 480, .max].map(LiveToolRoute.lines), [1, 3, 50, 12, 50])
        XCTAssertNotNil(LiveToolRoute.problem(.steps([.click(.point(.init(x: 1, y: 2))), .hotkey(keys: ["cmd", "a"], target: .element(id: "4", label: nil, point: nil))])))
        XCTAssertNotNil(LiveToolRoute.problem(.scroll(direction: .down, amount: 3, by: nil, target: .element(id: "4", label: nil, point: nil))))
        XCTAssertNil(LiveToolRoute.problem(.scroll(direction: .down, amount: 3, by: nil, target: .point(.init(x: 1, y: 2)))))

        let outline = "- [1] AXTextArea = \"Hi\"\n- [2] AXButton \"Save\""
        func step(_ row: String) -> JSONValue { .object(["action": .string("hotkey"), "keys": .array([.string("cmd"), .string("a")]), "elementID": .string(row)]) }
        let split = UIStepsExecutor.clickingFirst([step("7:1"), step("2")], in: outline)
        XCTAssertEqual(split.map { $0["action"]?.stringValue }, ["click", "hotkey", "hotkey"])
        XCTAssertNil(split[1]["elementID"])
        XCTAssertEqual(split[2]["elementID"], .string("2"), "clicking a button would press it")

        let scaled = UIStepsExecutor.scaled([.object(["action": .string("click"), "x": .number(100), "y": .number(51)])], by: 1.5)
        XCTAssertEqual(scaled[0]["x"], .number(150))
        XCTAssertEqual(scaled[0]["y"], .number(77))
    }

    func testTheControlListKeepsNamesAndDropsNoise() {
        let list = """
        - [0] AXWindow [id=_NS:11 actions=[raise]]
          - [6] AXRulerMarker
          - [22] AXPopUpButton = "Text Colour" [id=_NS:18 help="Choose a colour [any]" actions=[press]]
          - [40] AXMenuButton (Insert) [help="Add breaks" actions=[press] custom_actions=["Move previous","Move next"]]
          - [41] AXButton "Save" [id=save actions=[press]]
          - AXStaticText = ""
        """
        XCTAssertEqual(LiveToolRoute.slim(list), """
        - [0] AXWindow
          - [22] AXPopUpButton = "Text Colour" [help="Choose a colour [any]"]
          - [40] AXMenuButton (Insert) [help="Add breaks"]
          - [41] AXButton "Save" [id=save]
        """)
    }

    func testARefusedActionIsAimedAgainOnlyWhileItsTargetIsStillThere() async throws {
        let seen = "- [0] AXWindow\n- [3] AXButton \"Save\" @(3,4) 20x10\n- [4] AXButton \"None\"\n- [5] AXButton \"None\""
        XCTAssertEqual(LiveRows.row(3, of: seen, in: "- [0] AXWindow\n- [1] AXStaticText = \"2 s ago\"\n- [7] AXButton \"Save\" @(9,9) 20x10"), 7)
        XCTAssertNil(LiveRows.row(3, of: seen, in: "- [0] AXWindow\n- [3] AXButton \"Don't Save\""), "gone")
        XCTAssertNil(LiveRows.row(3, of: seen, in: "- [3] AXButton \"Save\"\n- [4] AXButton \"Save\""), "two of them now")
        XCTAssertNil(LiveRows.row(4, of: seen, in: "- [4] AXButton \"None\""), "there were two")

        let channel = FakeLiveChannel()
        let live = controller(channel)
        let first = try await observed(live, channel)
        let store = AgentObservationStore(), run = UUID()
        _ = LiveToolRoute.present(first, observations: store, runID: run)
        let before = try XCTUnwrap(store.snapshot(runID: run))
        func again(_ outline: String, window: Int64 = 7, _ actions: [ScreenLiveAction]) async throws -> [ScreenLiveAction]? {
            await channel.enqueue(liveReply(view: 2, window: window, outline: outline))
            return LiveToolRoute.reaimed(actions, from: before, to: try await live.observe(target: editorTarget))
        }
        let ticked = "- [0] AXStaticText = \"0:02\"\n- [1] button \"OK\"\n- [2] text field \"Name\""
        let moved = try await again(ticked, [.click(.row(0)), .click(.point(x: 5, y: 6))])
        XCTAssertEqual(moved, [.click(.row(1)), .click(.point(x: 5, y: 6))])
        let asked = try await again("- [0] AXSheet \"Delete?\"\n" + ticked.replacing("[0]", with: "[3]"), [.click(.row(0))])
        XCTAssertNil(asked, "a dialog came up")
        let gone = try await again("- [0] text field \"Name\"", [.click(.row(0))])
        XCTAssertNil(gone)

        func rest(_ outline: String, _ next: ScreenLiveAction) async throws -> [ScreenLiveAction]? {
            await channel.enqueue(liveReply(view: 2, outline: outline))
            return LiveToolRoute.afterFilling([.set(.row(1), value: "Ann"), next], done: 1, from: before, to: try await live.observe(target: editorTarget))
        }
        let filled = "- [0] text field = \"Ann\"\n- [1] button \"OK\""
        let pressed = try await rest(filled, .click(.row(0)))
        XCTAssertEqual(pressed, [.click(.row(1))])
        let keyed = try await rest(filled, .key(.enter))
        XCTAssertNil(keyed, "the cursor may be somewhere else")
        let refused = try await rest("- [0] text field = \"\"\n- [1] button \"OK\"", .click(.row(0)))
        XCTAssertNil(refused)
    }

    func testReceiptsDropTheDriversHedges() {
        XCTAssertEqual(LiveToolRoute.plain("1/1 OK, 0 unattempted. Check effects before retrying. Outcome unconfirmed. Do not repeat one-time actions."), "")
        XCTAssertEqual(LiveToolRoute.plain("Step 1 refused: pixels changed. Observe again before continuing."), "Step 1 refused: pixels changed.")
    }

    func testATaskEndsOnlyWhenWhatTheModelPromisedAppears() async throws {
        let heading = "- [0] button \"OK\"\n- [2] AXHeading \"Sound output\""
        let proven = try await liveClick(liveReply(view: 2, outline: heading, requested: 1, attempted: 1, completed: 1, text: [clicked]), finish: done)
        XCTAssertEqual(proven.finished, "Opened Sound.")
        for (outline, why) in [
            ("- [0] AXHeading \"Display\"", "something else appeared"),
            ("- [0] AXHeading \"Sound outputs\"", "part of a longer word"),
            ("- [0] AXSheet \"Sound output\"\n- [1] button \"Allow\"", "a dialog wants an answer"),
        ] {
            let open = try await liveClick(liveReply(view: 2, outline: outline, requested: 1, attempted: 1, completed: 1, text: [clicked]), finish: done)
            XCTAssertNil(open.finished, why)
        }
        let cut = try await liveClick(liveReply(
            view: 2, outline: heading, requested: 1, attempted: 1, completed: 1, text: [clicked, "Partial accessibility context."]
        ), finish: done)
        XCTAssertNil(cut.finished, "a cut list can show old rows as new")
        let elsewhere = try await liveClick(liveReply(view: 2, window: 8, outline: heading, requested: 1, attempted: 1, completed: 1, text: [clicked]), finish: done)
        XCTAssertNil(elsewhere.finished, "another window came forward")
        let stopped = try await liveClick(liveReply(view: 2, outline: heading, requested: 1, attempted: 1, completed: 0, text: ["1. click error"], isError: true), finish: done)
        XCTAssertNil(stopped.finished)
    }

    func testAClickThatOpensAnotherWindowComesBackWithItsPicture() async {
        func told(_ result: ToolResult) -> String { if case .text(let text)? = result.content.first { text } else { "" } }
        let blind = ToolResult(callID: "c", content: [.text("ui.steps: sent.\nNo fresh view came back. Run screen.observe before the next step.\noutcome: {}")], isError: true)
        let picture = ModelContentPart.image(data: Data([1]), mimeType: "image/jpeg")
        let seen = await LiveToolRoute.addingView(to: blind) { [picture] }
        XCTAssertEqual(seen.content.count, 2)
        XCTAssertTrue(seen.isError)
        XCTAssertFalse(told(seen).contains("screen.observe"))
        XCTAssertTrue(told(seen).contains("outcome: {}"))
        let failed = await LiveToolRoute.addingView(to: .text("c", "ui.steps: I couldn’t find that control.", isError: true)) { [picture] }
        XCTAssertEqual(failed.content.count, 2)
        let fine = await LiveToolRoute.addingView(to: .text("c", "done")) { XCTFail("nothing failed"); return [] }
        XCTAssertEqual(fine.content.count, 1)
        let still = await LiveToolRoute.addingView(to: blind) { throw CancellationError() }
        XCTAssertEqual(told(still), told(blind))
        let pictured = await LiveToolRoute.addingView(to: seen) { XCTFail("It has a picture already"); return [] }
        XCTAssertEqual(pictured.content.count, 2)
    }

    func testTextThatWasAlreadyThereProvesNothing() {
        let before = LiveRows(windowID: 1, title: "Settings", outline: "- [1] AXRow \"Sound\"\n- [2] AXRow \"Display\"")
        let clock = LiveRows(windowID: 1, title: "Settings", outline: "- [1] AXRow \"Sound\"\n- [2] AXRow \"Display\"\n- static = \"10:42\"")
        XCTAssertFalse(clock.proves("Sound", since: before))
        XCTAssertTrue(LiveRows(windowID: 1, title: "Sound", outline: "- [1] AXRow \"Sound\"\n- [2] AXRow \"Display\"").proves("sound", since: before))
        XCTAssertTrue(LiveRows(windowID: 1, title: "Settings", outline: "- [1] AXRow \"Sound\" (selected)").proves("Sound", since: before))
    }

    func testAFinishClaimNeedsBothHalves() {
        XCTAssertNil(FinishClaim(.object(["doneWhen": .string("Sound")])))
        XCTAssertNil(FinishClaim(.object(["say": .string("Done.")])))
        XCTAssertNil(FinishClaim(.object(["doneWhen": .string(" "), "say": .string("Done.")])))
        XCTAssertNotNil(FinishClaim(done))
    }
}
