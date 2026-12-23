import Foundation
import Darwin
import XCTest
import PerryBrain
import PerryGuide
import PerryRuntimes
@testable import Perry

private enum CuaTestError: Error {
    case timeout(String)
}

private final class NativeCaptureRecorder: @unchecked Sendable {
    enum Behavior {
        case image(NativeWindowImage?)
        case fail(Error)
        case stall
    }

    private let lock = NSLock()
    private var recorded: [ScreenWindowTarget] = []
    private let behavior: Behavior

    init(behavior: Behavior) { self.behavior = behavior }
    convenience init(image: NativeWindowImage?) { self.init(behavior: .image(image)) }
    convenience init(error: ScreenDriverError) { self.init(behavior: .fail(error)) }

    var targets: [ScreenWindowTarget] { lock.withLock { recorded } }

    var capture: NativeWindowCapture {
        { [self] target in
            lock.withLock { recorded.append(target) }
            switch behavior {
            case .image(let image): return image
            case .fail(let error): throw error
            case .stall:
                try await Task.sleep(for: .seconds(60))
                return nil
            }
        }
    }
}

private extension CuaDriverClient {
    func captureModelWindow(target: ScreenTargetHint, sessionID: String) async throws -> ScreenCapturedWindow {
        let window = try await resolveTarget(target, sessionID: sessionID)
        return try await capture(resolvedTarget: window, sessionID: sessionID, purpose: .guide)
    }
}

final class CuaDriverClientTests: XCTestCase {
    func testNativeInputRoutingIsIndependentOfPreparedTools() {
        let enabled = ProcessInfo.processInfo.environment["PERRY_NATIVE_INPUT"] != "0"
        XCTAssertEqual(NativeDocumentInput.supports(.typeText(text: "hello", target: nil)), enabled)
        XCTAssertEqual(NativeDocumentInput.supports(.hotkey(keys: ["cmd", "s"], target: nil)), enabled)
        XCTAssertFalse(NativeDocumentInput.supports(.hotkey(keys: ["cmd", "w"], target: nil)))
    }

    private let driverScript = #"""
    #!/bin/sh
    set -eu
    root=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
    if [ "${1:-}" = "serve" ]; then
        shift
        socket=""
        while [ "$#" -gt 0 ]; do
            if [ "$1" = "--socket" ]; then
                shift
                socket="$1"
                break
            fi
            shift
        done
        [ -n "$socket" ]
        : > "$socket"
        trap 'exit 0' TERM
        while :; do sleep 0.05; done
    fi
    starts="$root/starts"
    log="$root/requests.log"
    count=0
    if [ -f "$starts" ]; then
        count=$(cat "$starts")
    fi
    count=$((count + 1))
    printf '%s\n' "$count" > "$starts"
    printf '%s\n' "$$" > "$root/pid-$count"
    initialized=0
    trap '' TERM
    if [ -f "$root/child-worker" ]; then
        /bin/sh -c 'trap "" TERM; printf "%s\n" "$$" > "$1/pid-99"; while [ ! -f "$1/release-child" ]; do sleep 0.01; done' _ "$root" &
        trap 'exit 0' TERM
    fi
    while IFS= read -r line; do
        printf '%s\n' "$line" >> "$log"
        id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
        if printf '%s\n' "$line" | grep -Fq '"method":"initialize"'; then
                if [ "$count" -eq 1 ] && [ -f "$root/delay-initialize" ]; then
                    while [ ! -f "$root/release-initialize" ]; do sleep 0.01; done
                fi
                printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
        elif printf '%s\n' "$line" | grep -Fq '"method":"notifications'; then
            initialized=1
        elif printf '%s\n' "$line" | grep -Fq '"method":"tools'; then
                name=$(printf '%s\n' "$line" | sed -n 's/.*"name":"\([^"]*\)".*/\1/p')
                if [ "$initialized" -eq 0 ]; then
                    printf '{"jsonrpc":"2.0","id":%s,"error":{"message":"not initialized"}}\n' "$id"
                elif [ "$name" = "check_permissions" ]; then
                    if [ "$count" -eq 2 ] && [ -f "$root/delay-second-check" ]; then
                        while [ ! -f "$root/release-second-check" ]; do sleep 0.01; done
                    fi
                    printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"accessibility":true,"screen_recording":true,"source":{"attribution":"host","embedded":true}},"content":[]}}\n' "$id"
                    if [ "$count" -eq 1 ] && [ -f "$root/hold-old" ]; then
                        while [ ! -f "$root/exit-old" ]; do sleep 0.01; done
                        printf '%s\n' exiting > "$root/old-exited"
                        exit 0
                    fi
                elif [ "$name" = "list_windows" ] && [ -f "$root/delay-session" ]; then
                    ( while [ ! -f "$root/release-session" ] && [ -d "$root" ]; do sleep 0.01; done
                      printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"windows":[{"bundle_id":"com.example.Editor","pid":4242,"window_id":1001,"title":"Draft","bounds":{"x":10,"y":10,"width":800,"height":600}}]},"content":[]}}\n' "$id" ) &
                elif [ "$name" = "start_session" ] && [ -f "$root/delay-session" ]; then
                    ( while [ ! -f "$root/release-session" ] && [ -d "$root" ]; do sleep 0.01; done
                      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[]}}\n' "$id" ) &
                elif [ "$name" = "start_session" ] || [ "$name" = "end_session" ]; then
                    printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[]}}\n' "$id"
                elif [ "$name" = "list_windows" ]; then
                    printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"windows":[{"bundle_id":"com.example.Editor","pid":4242,"window_id":1003,"layer":21,"title":"Helper","bounds":{"x":0,"y":0,"width":900,"height":700},"z_index":99},{"bundle_id":"com.example.Editor","pid":4242,"window_id":1001,"title":"Editor - Draft","bounds":{"x":10,"y":10,"width":800,"height":600},"z_index":20,"is_on_screen":true,"on_current_space":true},{"bundle_id":"com.example.Editor","pid":4242,"window_id":1002,"title":"Editor - Other","bounds":{"x":40,"y":40,"width":1200,"height":900},"z_index":10,"is_on_screen":true,"on_current_space":true}]},"content":[]}}\n' "$id" | { if [ -f "$root/finder" ]; then sed "s/com.example.Editor/com.apple.finder/g"; elif [ -f "$root/blocked-app" ]; then sed "s/com.example.Editor/com.bitwarden.desktop/g"; else cat; fi; }
                elif [ "$name" = "get_window_state" ]; then
                    if [ -f "$root/no-frame" ] && printf '%s\n' "$line" | grep -Fq '"include_screenshot":true'; then
                        rm "$root/no-frame"
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"image","mimeType":"image/png","data":"iVBORw0KGgoAAAANSUhEUgAAAFAAAAA8CAAAAADUTGJQAAAALElEQVR4nO3MMQEAAAwCIPuX1hI7dkAA0mMRCoVCoVAoFAqFQqFQKBQKf4QD/EquT7o/WkYAAAAASUVORK5CYII="}]}}\n' "$id"
                    elif [ -f "$root/large-image" ]; then
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"image","mimeType":"image/png","data":"' "$id"
                        cat "$root/large-image"
                        printf '"}]}}\n'
                    elif [ -f "$root/snapshot-tokens" ]; then
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"snapshot_id":"s0001","elements":[{"element_token":"s0001:4","role":"AXTextArea","label":"","frame":{"x":20,"y":20,"width":300,"height":200}}]},"content":[{"type":"image","mimeType":"image/png","data":"AQI="}]}}\n' "$id"
                    elif [ -f "$root/truncated-tree" ]; then
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"snapshot_id":"snapshot-cut","truncated":true,"elements":[{"element_token":"s1","role":"AXButton","label":"Save","frame":{"x":20,"y":20,"width":80,"height":24}}]},"content":[{"type":"image","data":"AQI=","mimeType":"image/png"}]}}\n' "$id"
                    elif [ -f "$root/secure-fields" ]; then
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"snapshot_id":"snapshot-secure","elements":[{"element_token":"pw","role":"AXSecureTextField","label":"Password","value":"bullets","frame":{"x":20,"y":60,"width":160,"height":24}},{"element_token":"note","role":"AXTextField","value":"draft text","frame":{"x":20,"y":90,"width":160,"height":24}}]},"content":[{"type":"image","data":"AQI=","mimeType":"image/png"}]}}\n' "$id"
                    else
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"snapshot_id":"snapshot-1","elements":[{"element_token":"s1","role":"AXButton","label":"Save","frame":{"x":20,"y":20,"width":80,"height":24}}]},"content":[{"type":"image","data":"AQI=","mimeType":"image/png"}]}}\n' "$id"
                    fi
                elif [ "$name" = "verify_state" ]; then
                    mode="status-verified"
                    if [ -f "$root/verification-mode" ]; then
                        mode=$(cat "$root/verification-mode")
                    fi
                    if [ "$mode" = "text-only" ]; then
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"verified"}]}}\n' "$id"
                    elif [ "$mode" = "status-complete" ]; then
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"status":"complete"},"content":[{"type":"text","text":"verified"}]}}\n' "$id"
                    else
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"status":"verified"},"content":[{"type":"text","text":"verified"}]}}\n' "$id"
                    fi
                elif [ "$name" = "type_text" ]; then
                    if [ -f "$root/unverified-type" ]; then
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"effect":"unverifiable","verified":false},"content":[]}}\n' "$id"
                    else
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"effect":"confirmed","verified":true},"content":[]}}\n' "$id"
                    fi
                elif [ -f "$root/no-frame" ] && [ "$name" = "click" ]; then
                    printf '{"jsonrpc":"2.0","id":%s,"result":{"isError":true,"content":[{"type":"text","text":"No screenshot frame for window 1001: its latest read had no screenshot"}]}}\n' "$id"
                elif [ -f "$root/refuse-background" ] && [ "$name" = "click" ] && printf '%s\n' "$line" | grep -Fq '"delivery_mode":"background"'; then
                    printf '{"jsonrpc":"2.0","id":%s,"result":{"isError":true,"content":[{"type":"text","text":"Background input refused (window_not_key): window 1001 is not key"}]}}\n' "$id"
                elif [ -f "$root/delay-action" ] && [ "$name" = "click" ]; then
                    if [ ! -f "$root/action-delayed" ]; then
                        : > "$root/action-delayed"
                        while [ ! -f "$root/release-action" ]; do sleep 0.01; done
                        : > "$root/late-response"
                    fi
                    printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[]}}\n' "$id"
                else
                    printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[]}}\n' "$id"
                fi
        fi
    done
    """#

    private var testDirectory: URL!
    private var driverURL: URL!

    override func setUpWithError() throws {
        try super.setUpWithError()
        testDirectory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-cua-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: testDirectory, withIntermediateDirectories: true)
        driverURL = testDirectory.appendingPathComponent("cua-driver")
        try driverScript
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .write(to: driverURL, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: driverURL.path)
    }

    override func tearDownWithError() throws {
        if let testDirectory {
            try? FileManager.default.removeItem(at: testDirectory)
        }
        testDirectory = nil
        driverURL = nil
        try super.tearDownWithError()
    }

    func testEmbeddedEnvironmentDisablesUpstreamNetworkOperations() {
        let configuration = CuaDriverConfiguration(
            executableURL: driverURL,
            capabilityManifestURL: testDirectory.appendingPathComponent("capabilities.yaml"),
            hostBundleID: "dev.perry.Perry"
        )
        let environment = CuaDriverClient.embeddedEnvironment(configuration: configuration)

        XCTAssertEqual(environment["CUA_DRIVER_RS_UPDATE_CHECK"], "0")
        XCTAssertEqual(environment["CUA_DRIVER_RS_TELEMETRY_ENABLED"], "0")
        XCTAssertEqual(environment["CUA_DRIVER_PERMISSION_MODE"], "bounded")
        XCTAssertEqual(environment["CUA_DRIVER_CAPABILITY_MANIFEST_FILE"], configuration.capabilityManifestURL.path)
        XCTAssertEqual(environment["CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED"], "1")
        XCTAssertEqual(environment["CUA_DRIVER_WINDOW_CHANGE_TIMEOUT_MS"], "200")
    }

    func testConcurrentHealthCallsShareInitialization() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        try createMarker("delay-initialize")

        let first = Task { await client.health() }
        try await waitForRequest(containing: "\"method\":\"initialize\"")
        let second = Task { await client.health() }
        try await Task.sleep(nanoseconds: 100_000_000)
        try createMarker("release-initialize")

        let firstHealth = await first.value
        let secondHealth = await second.value
        XCTAssertTrue(firstHealth.ready, "\(firstHealth.summary); requests=\(requestLines())")
        XCTAssertTrue(secondHealth.ready, "\(secondHealth.summary); requests=\(requestLines())")

        let lines = requestLines()
        let notificationIndex = try XCTUnwrap(lines.firstIndex { $0.contains("\"method\":\"notifications") })
        let checkIndex = try XCTUnwrap(lines.firstIndex { $0.contains("\"name\":\"check_permissions\"") })
        XCTAssertLessThan(notificationIndex, checkIndex)
    }

    func testPrewarmOnlyInitializesTheDriver() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }

        await client.prewarm()
        try await waitForRequest(containing: "\"method\":\"notifications")

        XCTAssertEqual(startCount(), 1)
        let lines = requestLines()
        XCTAssertTrue(lines.contains { $0.contains("\"method\":\"initialize\"") })
        XCTAssertTrue(lines.contains { $0.contains("\"method\":\"notifications") })
        XCTAssertFalse(lines.contains { $0.contains("\"method\":\"tools") }, "prewarm sent \(lines)")
    }

    func testCaptureRacingPrewarmSharesOneDriverAndInitialization() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        try createMarker("delay-initialize")

        let prewarm = Task { await client.prewarm() }
        try await waitForRequest(containing: "\"method\":\"initialize\"")
        let capture = Task {
            try await client.capture(
                target: ScreenTargetHint(bundleID: "com.example.Editor", windowTitle: "Editor - Draft"),
                sessionID: "racing-prewarm"
            )
        }
        try await Task.sleep(nanoseconds: 100_000_000)
        XCTAssertFalse(requestLines().contains { $0.contains("\"method\":\"tools") }, "a tool call ran before initialization finished")
        try createMarker("release-initialize")

        await prewarm.value
        let captured = try await capture.value
        XCTAssertEqual(captured.target.windowID, 1001)
        XCTAssertEqual(startCount(), 1)
        let lines = requestLines()
        XCTAssertEqual(lines.filter { $0.contains("\"method\":\"initialize\"") }.count, 1)
        let notification = try XCTUnwrap(lines.firstIndex { $0.contains("\"method\":\"notifications") })
        let firstTool = try XCTUnwrap(lines.firstIndex { $0.contains("\"method\":\"tools") })
        XCTAssertLessThan(notification, firstTool)
    }

    func testCancelledPrewarmDoesNotPoisonTheNextCapture() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        try createMarker("delay-initialize")

        let prewarm = Task { await client.prewarm() }
        try await waitForRequest(containing: "\"method\":\"initialize\"")
        prewarm.cancel()
        try createMarker("release-initialize")
        await prewarm.value

        let captured = try await client.capture(
            target: ScreenTargetHint(bundleID: "com.example.Editor", windowTitle: "Editor - Draft"),
            sessionID: "after-cancelled-prewarm"
        )
        XCTAssertEqual(captured.target.windowID, 1001)
        XCTAssertEqual(startCount(), 1)
    }

    func testPrewarmAfterRetirementStartsNothing() async throws {
        let client = makeClient()
        try await retireWithinDeadline(client)
        await client.prewarm()
        XCTAssertEqual(startCount(), 0)
    }

    func testLargeCapturePreservesEveryByteAcrossPipeReads() async throws {
        let expected = Data((0..<1_048_576).map { UInt8(truncatingIfNeeded: ($0 * 31) ^ ($0 >> 8)) })
        try expected.base64EncodedString().write(
            to: testDirectory.appendingPathComponent("large-image"), atomically: true, encoding: .utf8
        )
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        for index in 0..<3 {
            let capture = try await client.capture(
                target: ScreenTargetHint(bundleID: "com.example.Editor", windowTitle: "Editor - Draft"),
                sessionID: "large-capture-\(index)"
            )
            XCTAssertEqual(capture.screenshotData, expected)
        }
    }

    func testPersistedWindowIDMustExistInsteadOfSelectingFallback() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        do {
            _ = try await client.capture(
                target: ScreenTargetHint(processID: 4242, windowID: 9999, windowTitle: "Editor - Draft"),
                sessionID: "missing-window"
            )
            XCTFail("capture should reject a missing persisted window ID")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .noTargetWindow)
        } catch {
            XCTFail("unexpected error: \(error)")
        }

        let missingTarget = await client.target(for: "missing-window")
        XCTAssertNil(missingTarget)
        XCTAssertTrue(requestLines().contains { $0.contains("\"name\":\"list_windows\"") })
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testProcessLookupExcludesAccessoryWindows() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let target = try await client.resolveTarget(ScreenTargetHint(processID: 4242), sessionID: "accessory")
        XCTAssertEqual(target.windowID, 1001)
    }

    func testResolveTargetDoesNotRequestWindowState() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        let target = try await client.resolveTarget(
            ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "resolve-only"
        )

        XCTAssertEqual(target.windowID, 1001)
        XCTAssertTrue(requestLines().contains { $0.contains("\"name\":\"list_windows\"") })
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testSessionHandshakeOverlapsWindowListing() async throws {
        let client = makeClient()
        try createMarker("delay-session")
        addTeardownBlock {
            try? self.createMarker("release-session")
            await client.shutdown()
        }

        let resolving = Task {
            try await client.resolveTarget(ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "overlap")
        }
        try await waitForRequest(containing: "\"name\":\"list_windows\"")
        try await waitForRequest(containing: "\"name\":\"start_session\"")
        try createMarker("release-session")

        let target = try await resolving.value
        XCTAssertEqual(target.windowID, 1001)
        XCTAssertEqual(target.sessionID, "overlap")
        let capture = try await client.capture(resolvedTarget: target, sessionID: "overlap")
        XCTAssertEqual(capture.target, target)
    }

    func testUnlistedWindowStillFailsWhileTheSessionHandshakeOverlaps() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        do {
            _ = try await client.resolveTarget(ScreenTargetHint(processID: 4242, windowID: 9999), sessionID: "missing-window")
            XCTFail("a window the driver does not list must not resolve")
        } catch {
            XCTAssertEqual(error as? ScreenDriverError, .noTargetWindow)
        }
        let target = try await client.resolveTarget(ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "missing-window")
        XCTAssertEqual(target.windowID, 1001)
    }

    func testLocalWindowReadServesEveryNamedAppAndNotOnlyPinnedWindows() {
        let pinned = ScreenTargetHint(bundleID: "com.example.Editor", processID: 4242, windowID: 1001)
        let loose = ScreenTargetHint(bundleID: "com.example.Editor", processID: 4242)
        XCTAssertTrue(CuaDriverClient.wantsLocalWindow(pinned, forInsertion: false, nativeCapture: true))
        XCTAssertTrue(CuaDriverClient.wantsLocalWindow(loose, forInsertion: false, nativeCapture: true))
        XCTAssertTrue(CuaDriverClient.wantsLocalWindow(loose, forInsertion: true, nativeCapture: false))
        XCTAssertFalse(CuaDriverClient.wantsLocalWindow(loose, forInsertion: false, nativeCapture: false))
        XCTAssertFalse(CuaDriverClient.wantsLocalWindow(nil, forInsertion: true, nativeCapture: true))
        XCTAssertFalse(CuaDriverClient.wantsLocalWindow(ScreenTargetHint(bundleID: "com.example.Editor"), forInsertion: true, nativeCapture: true))
        XCTAssertFalse(CuaDriverClient.wantsLocalWindow(ScreenTargetHint(processID: 4242), forInsertion: true, nativeCapture: true))
    }

    func testLocalWindowFactsProveOnlyTheSameWindowInTheSamePlace() {
        let facts = FocusedWindowFacts(
            bundleID: "com.example.Editor", processID: 4242, windowID: 1001, title: "Draft",
            frame: CGRect(x: 10, y: 20, width: 800, height: 600), zIndex: 3
        )
        func target(
            bundle: String = "com.example.Editor", pid: Int32 = 4242, window: Int64 = 1001, title: String = "Draft",
            x: Double = 10, width: Double = 800, zIndex: Int? = 9, onScreen: Bool = true, onSpace: Bool = true
        ) -> ScreenWindowTarget {
            ScreenWindowTarget(
                bundleID: bundle, processID: pid, windowID: window, connectionGeneration: 4, sessionID: "s", title: title,
                x: x, y: 20, width: width, height: 600, zIndex: zIndex, isOnScreen: onScreen, isOnCurrentSpace: onSpace
            )
        }
        XCTAssertTrue(facts.proves(target()), "stacking order alone never invalidates a window")
        XCTAssertTrue(facts.proves(target(bundle: "COM.EXAMPLE.EDITOR", x: 10.4)))
        XCTAssertFalse(facts.proves(target(bundle: "com.example.Other")))
        XCTAssertFalse(facts.proves(target(pid: 4243)))
        XCTAssertFalse(facts.proves(target(window: 1002)))
        XCTAssertFalse(facts.proves(target(title: "Draft 2")))
        XCTAssertFalse(facts.proves(target(x: 12)))
        XCTAssertFalse(facts.proves(target(width: 900)))
        XCTAssertFalse(facts.proves(target(onScreen: false)))
        XCTAssertFalse(facts.proves(target(onSpace: false)))
        XCTAssertTrue(facts.proves(facts.target(generation: 1, sessionID: "other")))
    }

    func testCaptureAsksForElementsBecauseTheDriverDefaultsToMarkdown() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        _ = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "tree-format"
        )

        let stateRequests = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
        XCTAssertFalse(stateRequests.isEmpty)
        XCTAssertTrue(stateRequests.allSatisfy { $0.contains("\"tree_format\":\"elements\"") })
    }

    func testNativeWindowImageOverlapsAScreenshotFreeWindowState() async throws {
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7, 8, 9]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }

        let capture = try await client.captureModelWindow(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "native-capture"
        )

        XCTAssertEqual(capture.screenshotData, Data([7, 8, 9]))
        XCTAssertEqual(capture.screenshotMIMEType, "image/jpeg")
        XCTAssertEqual(capture.snapshotID, "snapshot-1")
        XCTAssertEqual(capture.target.windowID, 1001)
        XCTAssertEqual(capture.target.width, 800)
        XCTAssertEqual(capture.target.height, 600)
        XCTAssertEqual(recorder.targets.map(\.windowID), [1001])
        XCTAssertEqual(recorder.targets.map(\.processID), [4242])
        let stateRequests = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
        XCTAssertEqual(stateRequests.count, 1)
        XCTAssertTrue(stateRequests[0].contains("\"include_screenshot\":false"))
        XCTAssertTrue(stateRequests[0].contains("\"tree_format\":\"elements\""))
        let generation = await client.target(for: "native-capture")?.connectionGeneration
        XCTAssertEqual(generation, capture.target.connectionGeneration)
    }

    func testPerryTakesItsOwnPictureOnceTheDriversHaveHung() async throws {
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7, 8, 9]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        CuaDriverClient.driverPicturesHang.withLock { $0 = true }
        addTeardownBlock {
            CuaDriverClient.driverPicturesHang.withLock { $0 = false }
            await client.shutdown()
        }

        let capture = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "own-picture")

        XCTAssertEqual(capture.screenshotData, Data([7, 8, 9]))
        XCTAssertEqual(capture.snapshotID, "snapshot-1", "the driver still names the controls")
        let stateRequests = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
        XCTAssertEqual(stateRequests.count, 1)
        XCTAssertTrue(stateRequests[0].contains("\"include_screenshot\":false"), "asking the driver for a picture would hang again")
    }

    func testAPixelClickStillLandsAfterPerryTookThePictureItself() async throws {
        let picture = try XCTUnwrap(Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAACgAAAAeCAAAAAB7tgMBAAAAGElEQVR4nGP4TyRgGFU4qnBU4ajCwawQADpGq43Q1D75AAAAAElFTkSuQmCC"))
        let client = makeClient(windowImageCapture: NativeCaptureRecorder(image: NativeWindowImage(data: picture, mimeType: "image/png")).capture)
        CuaDriverClient.driverPicturesHang.withLock { $0 = true }
        addTeardownBlock {
            CuaDriverClient.driverPicturesHang.withLock { $0 = false }
            await client.shutdown()
        }
        try Data().write(to: testDirectory.appendingPathComponent("no-frame"))
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "own-frame")
        let result = try await client.execute(
            ComputerAction(stepID: "click", operation: .click(.point(ComputerCoordinates(x: 10, y: 15)))), sessionID: "own-frame")

        XCTAssertTrue(result.success)
        let clicks = requestLines().filter { $0.contains("\"name\":\"click\"") }
        XCTAssertEqual(clicks.count, 2)
        XCTAssertTrue(clicks[1].contains("\"x\":20") && clicks[1].contains("\"y\":30"), "the driver's picture is twice as wide")
        XCTAssertFalse(CuaDriverClient.driverPicturesHang.withLock { $0 })
    }

    func testDriverCaptureStaysUnchangedWithoutANativeCapturer() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }

        let capture = try await client.captureModelWindow(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "driver-capture"
        )

        XCTAssertEqual(capture.screenshotData, Data([1, 2]))
        XCTAssertEqual(capture.screenshotMIMEType, "image/png")
        let stateRequests = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
        XCTAssertEqual(stateRequests.count, 1)
        XCTAssertTrue(stateRequests[0].contains("\"include_screenshot\":true"))
    }

    func testNativeCaptureFallsBackToTheDriverScreenshotWhenTheWindowCannotBeCapturedAlone() async throws {
        let recorder = NativeCaptureRecorder(image: nil)
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }

        let capture = try await client.captureModelWindow(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "native-unavailable"
        )

        XCTAssertEqual(recorder.targets.count, 1)
        XCTAssertEqual(capture.screenshotData, Data([1, 2]))
        XCTAssertEqual(capture.screenshotMIMEType, "image/png")
        let flags = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
            .map { $0.contains("\"include_screenshot\":true") }
        XCTAssertEqual(flags, [false, true])
        XCTAssertTrue(requestLines().last { $0.contains("get_window_state") }?.contains("\"include_accessibility_tree\":false") == true)
    }

    func testPreviewSkipsAccessibilityAndNeverPublishesAnActionSnapshot() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let target = try await client.resolveTarget(ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "preview")
        let preview = try await client.capture(resolvedTarget: target, sessionID: "preview", purpose: .preview)
        XCTAssertNil(preview.snapshotID)
        XCTAssertFalse(preview.screenshotData.isEmpty)
        let reads = requestLines().filter { $0.contains("get_window_state") }
        XCTAssertEqual(reads.count, 1)
        let request = try XCTUnwrap(reads.first)
        XCTAssertTrue(request.contains("\"include_accessibility_tree\":false"))
        XCTAssertTrue(request.contains("\"display_only\":true"))
    }

    func testInteractiveCaptureKeepsDriverPixelFrameEvenWithNativeCaptureAvailable() async throws {
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }
        let capture = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "pixel")
        XCTAssertTrue(recorder.targets.isEmpty)
        XCTAssertEqual(capture.screenshotData, Data([1, 2]))
    }

    func testNativeCaptureNeverKeepsAnImageOfAWindowWithSecureFields() async throws {
        FileManager.default.createFile(atPath: testDirectory.appendingPathComponent("secure-fields").path, contents: Data())
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7, 8, 9]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }

        let capture = try await client.captureModelWindow(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "native-secure"
        )

        XCTAssertEqual(capture.screenshotData, Data([1, 2]))
        XCTAssertEqual(capture.snapshotID, "snapshot-secure")
        XCTAssertNil(capture.elementDetails["pw"]?.value)
        let flags = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
            .map { $0.contains("\"include_screenshot\":true") }
        XCTAssertEqual(flags, [false, true])
    }

    func testFirstEvidenceBoundsAXWithoutLosingTheDriverFrameOrShorteningExplicitReads() async throws {
        FileManager.default.createFile(atPath: testDirectory.appendingPathComponent("truncated-tree").path, contents: Data())
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let target = try await client.resolveTarget(ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "first")
        let first = try await client.capture(resolvedTarget: target, sessionID: "first", purpose: .firstEvidence)
        XCTAssertFalse(first.treeComplete)
        XCTAssertEqual(first.snapshotID, "snapshot-cut")
        XCTAssertEqual(first.screenshotData, Data([1, 2]))
        _ = try await client.capture(resolvedTarget: target, sessionID: "first")
        let requests = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
        let budgets = try requests.map { try JSONValue(parsing: Data($0.utf8))["params"]?["arguments"]?["timeout_ms"]?.doubleValue }
        XCTAssertEqual(budgets, [100, 3000])
    }

    func testNativeCaptureNeverKeepsAnImageWhenTheTreeCannotProveNoSecureField() async throws {
        FileManager.default.createFile(atPath: testDirectory.appendingPathComponent("truncated-tree").path, contents: Data())
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7, 8, 9]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }

        let capture = try await client.captureModelWindow(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "native-truncated"
        )

        XCTAssertEqual(capture.screenshotData, Data([1, 2]))
        XCTAssertFalse(capture.treeComplete)
        XCTAssertEqual(capture.snapshotID, "snapshot-cut")
        XCTAssertEqual(requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }.count, 2)
    }

    func testNativeCaptureThatRefusesAProtectedWindowFailsTheCaptureWithoutAnImageOrState() async throws {
        let recorder = NativeCaptureRecorder(error: .protectedTarget)
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }

        do {
            _ = try await client.captureModelWindow(
                target: ScreenTargetHint(processID: 4242, windowID: 1001),
                sessionID: "native-protected"
            )
            XCTFail("a protected window must not be captured")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .protectedTarget)
        }

        let remembered = await client.target(for: "native-protected")
        XCTAssertNil(remembered)
        XCTAssertEqual(requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }.count, 1)
    }

    func testTrustBlockedAppIsRefusedBeforeAnyNativeCapture() async throws {
        FileManager.default.createFile(atPath: testDirectory.appendingPathComponent("blocked-app").path, contents: Data())
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }

        do {
            _ = try await client.captureModelWindow(
                target: ScreenTargetHint(processID: 4242, windowID: 1001),
                sessionID: "native-blocked"
            )
            XCTFail("a trust-blocked app must not be captured")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .protectedTarget)
        }

        XCTAssertTrue(recorder.targets.isEmpty)
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testNativeCaptureFailureAndStallBothFallBackToTheDriverScreenshot() async throws {
        struct Boom: Error {}
        for (name, behavior) in [("native-throws", NativeCaptureRecorder.Behavior.fail(Boom())), ("native-stalls", .stall)] {
            let recorder = NativeCaptureRecorder(behavior: behavior)
            let client = makeClient(windowImageCapture: recorder.capture)
            addTeardownBlock { await client.shutdown() }

            let capture = try await client.captureModelWindow(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: name)

            XCTAssertEqual(capture.screenshotData, Data([1, 2]), name)
            XCTAssertEqual(recorder.targets.count, 1, name)
        }
    }

    func testNothingCapturesNativelyBeforeAnActualCaptureRequest() async throws {
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }

        await client.prewarm()
        let target = try await client.resolveTarget(ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "no-speculation")
        XCTAssertTrue(recorder.targets.isEmpty)

        let stateOnly = try await client.capture(resolvedTarget: target, sessionID: "no-speculation", purpose: .elements)
        XCTAssertTrue(recorder.targets.isEmpty)
        XCTAssertEqual(stateOnly.snapshotID, "snapshot-1")
        let flags = requestLines().filter { $0.contains("\"name\":\"get_window_state\"") }
            .map { $0.contains("\"include_screenshot\":true") }
        XCTAssertEqual(flags, [false])
    }

    func testNativeCaptureOfAStaleGenerationIsRejectedBeforeAnyRead() async throws {
        let recorder = NativeCaptureRecorder(image: NativeWindowImage(data: Data([7]), mimeType: "image/jpeg"))
        let client = makeClient(windowImageCapture: recorder.capture)
        addTeardownBlock { await client.shutdown() }
        let target = try await client.resolveTarget(ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "native-stale")
        await client.shutdown()

        do {
            _ = try await client.capture(resolvedTarget: target, sessionID: "native-stale", purpose: .guide)
            XCTFail("a stale generation must not be captured")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .processExited)
        }

        XCTAssertTrue(recorder.targets.isEmpty)
    }

    func testCaptureSeparatesSecureAndUnknownFieldValues() async throws {
        FileManager.default.createFile(
            atPath: testDirectory.appendingPathComponent("secure-fields").path,
            contents: Data()
        )
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        let capture = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "secure-capture"
        )
        XCTAssertEqual(capture.snapshotID, "snapshot-secure")
        let snapshot = try XCTUnwrap(capture.accessibilitySnapshotModel)

        let password = try XCTUnwrap(snapshot.element(withStableID: "pw"))
        XCTAssertEqual(password.role, .textField)
        XCTAssertEqual(password.rawRole, "AXSecureTextField")
        XCTAssertEqual(password.sensitivity, .secure)
        XCTAssertNil(password.value)

        let note = try XCTUnwrap(snapshot.element(withStableID: "note"))
        XCTAssertEqual(note.sensitivity, .unknown)
        XCTAssertNil(note.value)
        XCTAssertNil(note.label)
    }

    func testCaptureKeepsOrdinaryFieldValuesForTheAgentButNeverSecureOnes() async throws {
        FileManager.default.createFile(atPath: testDirectory.appendingPathComponent("secure-fields").path, contents: Data())
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        let capture = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: "field-values")

        XCTAssertEqual(capture.elementDetails["note"]?.value, "draft text")
        XCTAssertNotNil(capture.elementDetails["pw"])
        XCTAssertNil(capture.elementDetails["pw"]?.value)
        XCTAssertNil(try XCTUnwrap(capture.accessibilitySnapshotModel?.element(withStableID: "note")).value)
        XCTAssertTrue(capture.treeComplete)
    }

    func testSetValueIsRefusedForSecureFieldsSingleAndInABatchButTypingIsNot() async throws {
        FileManager.default.createFile(atPath: testDirectory.appendingPathComponent("secure-fields").path, contents: Data())
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "secure-set-value"
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
        let password = ComputerTarget.label("Password", point: nil)

        for operation in [
            ComputerAction.Operation.setValue(value: "hunter2", target: password),
            .steps([.setValue(value: "hunter2", target: password)]),
        ] {
            do {
                _ = try await client.execute(ComputerAction(stepID: "secure", operation: operation), sessionID: sessionID)
                XCTFail("a password field must not take set_value: \(operation)")
            } catch let error as ScreenDriverError {
                XCTAssertEqual(error, CuaDriverClient.secureFieldNeedsTheUser)
            }
        }
        let sent = requestLines()
        XCTAssertFalse(sent.contains { $0.contains("\"name\":\"set_value\"") || $0.contains("\"name\":\"run_steps\"") })
        XCTAssertFalse(sent.contains { $0.contains("hunter2") }, "the refused value must never reach the driver")

        _ = try await client.execute(
            ComputerAction(stepID: "typed", operation: .typeText(text: "typed", target: password)),
            sessionID: sessionID
        )
        let typing = try XCTUnwrap(requestLines().last { $0.contains("\"name\":\"type_text\"") })
        XCTAssertTrue(typing.contains("\"element_token\":\"pw\""), typing)
    }

    func testSetValueStillWorksOnOrdinaryFields() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "ordinary-set-value"
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
        _ = try await client.execute(
            ComputerAction(stepID: "set", operation: .setValue(value: "42", target: .label("Save", point: nil))),
            sessionID: sessionID
        )
        let set = try XCTUnwrap(requestLines().last { $0.contains("\"name\":\"set_value\"") })
        XCTAssertTrue(set.contains("\"element_token\":\"s1\""), set)
    }

    func testSecureSubroleCountsAsSecureAndNeverExposesItsValue() throws {
        let json = #"""
        {"snapshot_id":"s9","elements":[
          {"element_token":"s9:1","role":"AXTextField","subrole":"AXSecureTextField","label":"PIN","value":"1234"},
          {"element_token":"s9:2","role":"AXSecureTextField","label":"Password","value":"hunter2"},
          {"element_token":"s9:3","role":"AXTextField","subrole":"AXSearchField","label":"Search","value":"cats"}
        ]}
        """#
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let state = try decoder.decode(CuaWindowState.self, from: Data(json.utf8))
        XCTAssertEqual(state.info["s9:1"]?.isSecure, true)
        XCTAssertEqual(state.info["s9:2"]?.isSecure, true)
        XCTAssertEqual(state.info["s9:3"]?.isSecure, false)
        XCTAssertNil(state.info["s9:1"]?.value)
        XCTAssertNil(state.info["s9:2"]?.value)
        XCTAssertEqual(state.info["s9:3"]?.value, "cats")
        XCTAssertNil(state.details["s9:1"]?.value)
        XCTAssertNil(state.details["s9:2"]?.value)
        XCTAssertEqual(state.details["s9:3"]?.value, "cats")
    }

    @MainActor
    func testFinderRenameIsScopedToTheObservedWindowAndNeverSearchesOthers() throws {
        var scripts: [String] = []
        let renamed = try CuaFinderRename.rename("a.txt", to: "b.txt", windowID: 77, windowTitle: "Docs \"Q3\"") {
            scripts.append($0)
            return "renamed"
        }
        XCTAssertTrue(renamed)
        let script = try XCTUnwrap(scripts.first)
        XCTAssertEqual(scripts.count, 1)
        XCTAssertTrue(script.contains("every Finder window whose id is 77"))
        XCTAssertFalse(script.contains("every Finder window)"), "no search across all windows")
        XCTAssertTrue(script.contains("name of observed is not \"Docs \\\"Q3\\\"\""), script)
        XCTAssertTrue(script.contains("exists item \"b.txt\" of folderItem then return \"collision\""))
        XCTAssertTrue(script.contains("locked of item \"a.txt\""))
    }

    @MainActor
    func testFinderRenameRefusesUnsafeNamesBeforeAskingFinder() {
        let bad = ["", " ", "a/b", "a:b", "..", ".", "x\n", "pad ", String(repeating: "n", count: 256)]
        for name in bad {
            var asked = false
            XCTAssertThrowsError(try CuaFinderRename.rename("a.txt", to: name, windowID: 1, windowTitle: "T") { _ in asked = true; return "renamed" }, name)
            XCTAssertFalse(asked, name)
        }
        var asked = false
        XCTAssertThrowsError(try CuaFinderRename.rename("../a", to: "b", windowID: 1, windowTitle: "T") { _ in asked = true; return "renamed" })
        XCTAssertThrowsError(try CuaFinderRename.rename("a", to: "a", windowID: 1, windowTitle: "T") { _ in asked = true; return "renamed" })
        XCTAssertFalse(asked)
    }

    @MainActor
    func testFinderRenameOnlyFallsBackWhenNothingWasTouchedAndNeverRetries() throws {
        XCTAssertFalse(try CuaFinderRename.rename("a", to: "b", windowID: 1, windowTitle: "T") { _ in "missing" })
        for answer in ["locked", "collision", "uncertain", nil, "failed"] as [String?] {
            var asked = 0
            XCTAssertThrowsError(try CuaFinderRename.rename("a", to: "b", windowID: 1, windowTitle: "T") { _ in asked += 1; return answer }, "\(String(describing: answer))")
            XCTAssertEqual(asked, 1, "an uncertain mutation must not be retried")
        }
        struct Boom: Error {}
        var asked = 0
        XCTAssertThrowsError(try CuaFinderRename.rename("a", to: "b", windowID: 1, windowTitle: "T") { _ in asked += 1; throw Boom() })
        XCTAssertEqual(asked, 1)
    }

    func testFinderRenameNeedsAnEditableNonSecureNameField() {
        XCTAssertTrue(CuaFinderRename.isEditableNameField(CuaElementInfo(role: "AXTextField", subrole: nil, value: "a")))
        XCTAssertFalse(CuaFinderRename.isEditableNameField(CuaElementInfo(role: "AXTextField", subrole: "AXSearchField", value: "a")))
        XCTAssertFalse(CuaFinderRename.isEditableNameField(CuaElementInfo(role: "AXTextField", subrole: "AXSecureTextField", value: nil)))
        XCTAssertFalse(CuaFinderRename.isEditableNameField(CuaElementInfo(role: "AXSecureTextField", subrole: nil, value: nil)))
        XCTAssertFalse(CuaFinderRename.isEditableNameField(CuaElementInfo(role: "AXStaticText", subrole: nil, value: "a")))
    }

    func testResolvedTargetRejectsMismatchedSession() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        let target = try await client.resolveTarget(
            ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "resolved-session"
        )

        do {
            _ = try await client.capture(resolvedTarget: target, sessionID: "different-session")
            XCTFail("A resolved target must not be used by another session")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .targetSessionMismatch)
        }
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testResolvedTargetRejectsStaleGenerationAfterRestart() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        let target = try await client.resolveTarget(
            ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "stale-target"
        )
        XCTAssertEqual(target.connectionGeneration, 0)

        await client.shutdown()
        let restartedHealth = await client.health()
        XCTAssertTrue(restartedHealth.ready)
        XCTAssertEqual(startCount(), 2)

        do {
            _ = try await client.capture(resolvedTarget: target, sessionID: "stale-target")
            XCTFail("A resolved target from an earlier connection must be rejected")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .processExited)
        }
        XCTAssertEqual(startCount(), 2)
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testNoRestartClientDoesNotRestartAfterShutdown() async throws {
        let client = makeClient(allowsRestart: false)
        addTeardownBlock {
            await client.shutdown()
        }

        let firstHealth = await client.health()
        XCTAssertTrue(firstHealth.ready)
        XCTAssertEqual(startCount(), 1)

        await client.shutdown()
        let secondHealth = await client.health()
        XCTAssertFalse(secondHealth.ready)
        XCTAssertEqual(startCount(), 1)
    }

    func testFailedRetargetRetiresPreviousWindowBeforeAnotherAction() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "retargeted-window"
        _ = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionID
        )

        do {
            _ = try await client.capture(
                target: ScreenTargetHint(processID: 4242, windowID: 9999),
                sessionID: sessionID
            )
            XCTFail("A missing replacement window must be rejected")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .noTargetWindow)
        }

        let target = await client.target(for: sessionID)
        XCTAssertNil(target)
        do {
            _ = try await client.execute(
                try ComputerAction(
                    actionID: "retarget-guard",
                    command: .pressKey("Return", modifiers: [], target: nil)
                ),
                sessionID: sessionID
            )
            XCTFail("A failed retarget must not leave the previous window executable")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .targetNotFound)
        }
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"press_key\"") })
    }

    func testWindowTitleMustExistInsteadOfSelectingFallback() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        do {
            _ = try await client.capture(
                target: ScreenTargetHint(processID: 4242, windowTitle: "Editor - Closed"),
                sessionID: "missing-window-title"
            )
            XCTFail("capture should reject a missing window title")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .noTargetWindow)
        } catch {
            XCTFail("unexpected error: \(error)")
        }

        XCTAssertTrue(requestLines().contains { $0.contains("\"name\":\"list_windows\"") })
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testCaptureRejectsTheHostApplicationBeforeReadingItsWindow() async throws {
        let client = makeClient(hostBundleID: "com.example.Editor")
        addTeardownBlock { await client.shutdown() }

        do {
            _ = try await client.capture(
                target: ScreenTargetHint(bundleID: "com.example.Editor", processID: 4242, windowID: 1001),
                sessionID: "host-window"
            )
            XCTFail("Perry must not capture its own window as task context")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .noTargetWindow)
        }

        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testBundleIdentityMustMatchInsteadOfSelectingAnotherApplication() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        do {
            _ = try await client.capture(
                target: ScreenTargetHint(bundleID: "com.example.Other", processID: 4242, windowID: 1001),
                sessionID: "wrong-application"
            )
            XCTFail("capture should reject a window owned by another application")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .noTargetWindow)
        }

        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testFocusedTextInsertionRequiresCuaReadBack() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }

        let target = try await client.insertText(
            "Perry verified this",
            target: ScreenTargetHint(bundleID: "com.example.Editor", processID: 4242, windowID: 1001),
            sessionID: "dictation"
        )

        XCTAssertEqual(target.windowID, 1001)
        XCTAssertTrue(requestLines().contains { line in
            line.contains("\"name\":\"type_text\"")
                && line.contains("\"text\":\"Perry verified this\"")
                && line.contains("\"delivery_mode\":\"background\"")
        })
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"get_window_state\"") })
    }

    func testResolvedTargetTextInsertionPreservesVerifiedReadback() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        let sessionID = "resolved-dictation"
        let target = try await client.resolveTarget(
            ScreenTargetHint(bundleID: "com.example.Editor", processID: 4242, windowID: 1001),
            sessionID: sessionID
        )

        let insertedTarget = try await client.insertText(
            "Perry verified this",
            resolvedTarget: target,
            sessionID: sessionID
        )

        XCTAssertEqual(insertedTarget, target)
        let lookups = requestLines().filter { $0.contains("\"name\":\"list_windows\"") }
        XCTAssertEqual(lookups.count, 2)
        XCTAssertTrue(lookups.allSatisfy { $0.contains("\"pid\":4242") })
        XCTAssertTrue(requestLines().contains { line in
            line.contains("\"name\":\"type_text\"")
                && line.contains("\"text\":\"Perry verified this\"")
        })
    }

    func testResolvedTargetTextInsertionRejectsMismatchedSessionWithoutTypeText() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        let target = try await client.resolveTarget(
            ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: "resolved-dictation"
        )

        do {
            _ = try await client.insertText(
                "Must not insert",
                resolvedTarget: target,
                sessionID: "different-dictation"
            )
            XCTFail("A resolved target must not insert through another session")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .targetSessionMismatch)
        }
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"type_text\"") })
    }

    func testResolvedTargetTextInsertionRejectsStaleGenerationWithoutTypeText() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        let sessionID = "stale-dictation"
        let target = try await client.resolveTarget(
            ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionID
        )
        await client.shutdown()
        let restartedHealth = await client.health()
        XCTAssertTrue(restartedHealth.ready)

        do {
            _ = try await client.insertText(
                "Must not insert",
                resolvedTarget: target,
                sessionID: sessionID
            )
            XCTFail("A resolved target from an earlier connection must be rejected")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .processExited)
        }
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"type_text\"") })
    }

    func testFocusedTextInsertionFailsClosedWhenCuaCannotVerify() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        try createMarker("unverified-type")

        do {
            _ = try await client.insertText(
                "Unverified text",
                target: ScreenTargetHint(bundleID: "com.example.Editor", processID: 4242, windowID: 1001),
                sessionID: "dictation"
            )
            XCTFail("unverified insertion must fail closed")
        } catch let error as ScreenDriverError {
            guard case .toolRejected = error else {
                return XCTFail("unexpected Screen error: \(error)")
            }
        }
    }

    func testTextInsertionVerificationRejectsAttemptedAndUnverifiableEffects() {
        func output(_ structured: [String: JSONValue]) -> CuaToolOutput {
            CuaToolOutput(.object(["structuredContent": .object(structured)]))
        }
        XCTAssertFalse(CuaToolOutput(.object([:])).effectConfirmed)
        XCTAssertFalse(output(["effect": .string("attempted")]).effectConfirmed)
        XCTAssertFalse(output(["effect": .string("unverifiable"), "verified": .bool(false)]).effectConfirmed)
        XCTAssertTrue(output(["effect": .string("confirmed")]).effectConfirmed)
        XCTAssertTrue(output(["verified": .bool(true)]).effectConfirmed)
    }

    func testStaleReaderCannotTearDownReplacementConnection() async throws {
        let client = makeClient()
        addTeardownBlock {
            await client.shutdown()
        }
        try createMarker("hold-old")

        let initialHealth = await client.health()
        XCTAssertTrue(initialHealth.ready, "\(initialHealth.summary); requests=\(requestLines())")
        await client.shutdown()

        try createMarker("delay-second-check")
        let replacementHealth = Task { await client.health() }
        try await waitForStartCount(2)
        try await waitForRequest(containing: "\"name\":\"check_permissions\"", count: 2)

        try createMarker("exit-old")
        try await waitForMarker("old-exited")
        try await Task.sleep(nanoseconds: 100_000_000)
        try createMarker("release-second-check")

        let result = await replacementHealth.value
        XCTAssertTrue(result.ready, "\(result.summary); requests=\(requestLines())")
        XCTAssertEqual(startCount(), 2)
        let replacementCapture = try await client.capture(
            target: ScreenTargetHint(bundleID: "com.example.Editor", processID: 4242, windowID: 1001),
            sessionID: "replacement"
        )
        XCTAssertEqual(replacementCapture.target.connectionGeneration, 1)
    }

    func testBundledUpstreamFixtureRemainsAvailableForUnsignedHost() throws {
        let bundle = try makeBundleFixture()
        let configuration = try discoverBundledFixture(
            bundle: bundle,
            hostIdentity: .unsignedOrAdHoc,
            driverIdentity: .unsignedOrAdHoc,
            identityVerifier: { _ in true }
        )

        XCTAssertNotNil(configuration)
    }

    func testBundledReSignedFixtureRequiresMatchingDeveloperIDTeamAndIdentifier() throws {
        let bundle = try makeBundleFixture()
        let releaseTeam = "PERRYRELEASE"
        let hostIdentity = ScreenCodeIdentity.appleDeveloperID(
            identifier: "dev.perry.Perry",
            teamIdentifier: releaseTeam
        )
        let driverIdentity = ScreenCodeIdentity.appleDeveloperID(
            identifier: "cua-driver",
            teamIdentifier: releaseTeam
        )

        let accepted = try discoverBundledFixture(
            bundle: bundle,
            hostIdentity: hostIdentity,
            driverIdentity: driverIdentity,
            identityVerifier: { _ in false }
        )
        XCTAssertNotNil(accepted)

        let rejected: [(String, ScreenCodeIdentity, ScreenCodeIdentity)] = [
            (
                "different team",
                hostIdentity,
                .appleDeveloperID(identifier: "cua-driver", teamIdentifier: "OTHERTEAM")
            ),
            (
                "different identifier",
                hostIdentity,
                .appleDeveloperID(identifier: "other-driver", teamIdentifier: releaseTeam)
            ),
            ("ad hoc host", .unsignedOrAdHoc, driverIdentity),
            ("ad hoc driver", hostIdentity, .unsignedOrAdHoc),
        ]
        for (name, fixtureHostIdentity, fixtureDriverIdentity) in rejected {
            let configuration = try discoverBundledFixture(
                bundle: bundle,
                hostIdentity: fixtureHostIdentity,
                driverIdentity: fixtureDriverIdentity,
                identityVerifier: { _ in false }
            )
            XCTAssertNil(configuration, name)
        }
    }

    func testBundledFixtureRejectsSymlinkEscapingHost() throws {
        let bundle = try makeBundleFixture()
        let bundledURL = try XCTUnwrap(
            bundle.url(forResource: "cua-driver", withExtension: nil, subdirectory: "CuaDriver/bin")
        )
        let escapedURL = testDirectory.appendingPathComponent("outside-cua-driver")
        try Data([1]).write(to: escapedURL)
        try FileManager.default.removeItem(at: bundledURL)
        try FileManager.default.createSymbolicLink(at: bundledURL, withDestinationURL: escapedURL)

        let allowed = CuaDriverConfiguration.bundledDriverIsAllowed(
            driverURL: bundledURL,
            hostBundleURL: bundle.bundleURL,
            upstreamIdentityVerified: true,
            hostIdentity: nil,
            driverIdentity: nil
        )
        XCTAssertFalse(allowed)
    }

    func testDiscoveryRejectsManifestSymlinkEscapingHost() throws {
        let bundle = try makeBundleFixture()
        let manifestURL = try XCTUnwrap(bundle.url(
            forResource: "capabilities", withExtension: "yaml", subdirectory: "CuaDriver"
        ))
        let externalURL = testDirectory.appendingPathComponent("outside-capabilities.yaml")
        try Data("external capabilities".utf8).write(to: externalURL)
        try FileManager.default.removeItem(at: manifestURL)
        try FileManager.default.createSymbolicLink(at: manifestURL, withDestinationURL: externalURL)
        let configuration = CuaDriverConfiguration.discover(
            bundle: bundle,
            identityVerifier: { _ in true },
            codeIdentityReader: { _ in nil }
        )
        XCTAssertNil(configuration, "An external manifest must disable the bundled driver")
    }

    func testExplicitNilConfigurationRemainsUnavailable() async {
        let health = await CuaDriverClient(configuration: nil).health()

        XCTAssertFalse(health.ready)
        XCTAssertEqual(
            health.summary,
            "Screen control isn’t available. Reinstall Perry."
        )
        XCTAssertFalse(FileManager.default.fileExists(atPath: testDirectory.appendingPathComponent("starts").path))
    }

    func testMalformedComputerActionDoesNotReachTheDriver() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }

        XCTAssertThrowsError(
            try ComputerAction(
                actionID: "invalid-drag",
                command: .drag(
                    from: .accessibilityID("s1"),
                    to: .windowPixels(x: 3, y: 4),
                    durationMilliseconds: 250,
                    steps: 12
                )
            )
        ) { error in
            XCTAssertEqual(error as? ScreenDriverError, .targetNotFound)
        }

        XCTAssertFalse(FileManager.default.fileExists(atPath: testDirectory.appendingPathComponent("starts").path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: testDirectory.appendingPathComponent("requests.log").path))
    }

    func testComputerActionsPreserveTypedValuesAndExactWindowOnTheWire() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "typed-actions"
        _ = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionID
        )
        let point = ExecutableAction.Selector.windowPixels(x: 12.5, y: 20.25)
        let cases: [(ExecutableAction.ComputerCommand, String)] = [
            (.click(point), "click"),
            (.rightClick(point), "right_click"),
            (.doubleClick(point), "double_click"),
            (.typeText("  exact text\n", target: point), "type_text"),
            (.scroll(direction: .down, amount: 7, unit: .line, target: nil), "scroll"),
            (.pressKey("Return", modifiers: [.shift, .command], target: nil), "press_key"),
            (.hotkey(key: "s", modifiers: [.command, .shift], target: nil), "hotkey"),
            (.drag(
                from: .windowPixels(x: 1.5, y: 2),
                to: .windowPixels(x: 30, y: 40),
                durationMilliseconds: 250,
                steps: 12
            ), "drag"),
        ]
        for (command, name) in cases {
            let action = try ComputerAction(actionID: name, command: command)
            let result = try await client.execute(action, sessionID: sessionID)
            XCTAssertTrue(result.success)
            XCTAssertEqual(result.stepID, name)
        }
        let log = try String(contentsOf: testDirectory.appendingPathComponent("requests.log"), encoding: .utf8)
        let requests = try log.split(separator: "\n").map { line in
            try XCTUnwrap(JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
        }
        for (_, name) in cases {
            let parameters = try XCTUnwrap(requests.compactMap { $0["params"] as? [String: Any] }.first { $0["name"] as? String == name })
            let arguments = try XCTUnwrap(parameters["arguments"] as? [String: Any])
            XCTAssertEqual(arguments["pid"] as? Int, 4242, name)
            XCTAssertEqual(arguments["window_id"] as? Int, 1001, name)
            XCTAssertEqual(arguments["session"] as? String, sessionID, name)
            XCTAssertEqual(arguments["delivery_mode"] as? String, "background", name)
            switch name {
            case "click", "right_click", "double_click", "type_text":
                XCTAssertEqual(arguments["x"] as? Double, 12.5)
                XCTAssertEqual(arguments["y"] as? Double, 20.25)
                if name == "type_text" { XCTAssertEqual(arguments["text"] as? String, "  exact text\n") }
            case "scroll":
                XCTAssertEqual(arguments["direction"] as? String, "down")
                XCTAssertEqual(arguments["amount"] as? Int, 7)
            case "press_key":
                XCTAssertEqual(arguments["key"] as? String, "return")
                XCTAssertEqual(arguments["modifiers"] as? [String], ["shift", "cmd"])
            case "hotkey":
                XCTAssertEqual(arguments["keys"] as? [String], ["cmd", "shift", "s"])
            case "drag":
                XCTAssertEqual(arguments["from_x"] as? Double, 1.5)
                XCTAssertEqual(arguments["to_y"] as? Double, 40)
                XCTAssertEqual(arguments["duration_ms"] as? Int, 250)
                XCTAssertEqual(arguments["steps"] as? Int, 12)
            default:
                XCTFail("Missing wire assertion for \(name)")
            }
        }
    }

    func testKeyboardActionsKeepTheirSuppliedElementTarget() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "targeted-keys"
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
        for (command, tool) in [
            (ExecutableAction.ComputerCommand.pressKey("Return", modifiers: [], target: .accessibilityID("s1")), "press_key"),
            (.hotkey(key: "s", modifiers: [.command], target: .accessibilityID("s1")), "hotkey"),
        ] {
            _ = try await client.execute(
                try ComputerAction(actionID: tool, command: command),
                sessionID: sessionID
            )
            let log = try String(contentsOf: testDirectory.appendingPathComponent("requests.log"), encoding: .utf8)
            let requests = try log.split(separator: "\n").map { line in
                try XCTUnwrap(JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any])
            }
            let parameters = try XCTUnwrap(requests.compactMap { $0["params"] as? [String: Any] }.last { $0["name"] as? String == tool })
            let arguments = try XCTUnwrap(parameters["arguments"] as? [String: Any])
            XCTAssertEqual(arguments["element_token"] as? String, "s1", tool)
            XCTAssertEqual(arguments["window_id"] as? Int, 1001, tool)
        }
    }

    func testClickOnUnmatchedLabelUsesTheObservedPoint() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "unmatched-label"
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
        let target = ComputerTarget.label("Cedar review\nNoor owns the venue checklist.", point: ComputerCoordinates(x: 40, y: 60))
        _ = try await client.execute(ComputerAction(stepID: "text-area", operation: .click(target)), sessionID: sessionID)
        let click = try XCTUnwrap(requestLines().last { $0.contains("\"name\":\"click\"") })
        XCTAssertTrue(click.contains("\"x\":40"), click)
        XCTAssertFalse(click.contains("element_token"), click)
    }

    func testOnlyAForegroundClientRetriesRefusedBackgroundInputInTheForeground() async throws {
        try Data().write(to: testDirectory.appendingPathComponent("refuse-background"))
        let point = ComputerTarget.point(ComputerCoordinates(x: 5, y: 5))
        for allowed in [false, true] {
            let client = CuaDriverClient(configuration: CuaDriverConfiguration(
                executableURL: driverURL,
                capabilityManifestURL: testDirectory.appendingPathComponent("capabilities.yaml"),
                hostBundleID: "dev.perry.PerryTests"
            ), allowsForegroundInput: allowed)
            let sessionID = "focus-\(allowed)"
            _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
            do {
                _ = try await client.execute(ComputerAction(stepID: "click", operation: .click(point)), sessionID: sessionID)
                XCTAssertTrue(allowed, "A background client must not take focus")
            } catch let error as ScreenDriverError {
                XCTAssertFalse(allowed, "\(error)")
            }
            await client.shutdown()
        }
        XCTAssertEqual(requestLines().filter { $0.contains("\"delivery_mode\":\"foreground\"") }.count, 1)
    }

    func testOnlyAForegroundClientSendsFinderInputInTheForeground() async throws {
        try Data().write(to: testDirectory.appendingPathComponent("finder"))
        let point = ComputerTarget.point(ComputerCoordinates(x: 5, y: 5))
        for allowed in [false, true] {
            let client = CuaDriverClient(configuration: CuaDriverConfiguration(
                executableURL: driverURL,
                capabilityManifestURL: testDirectory.appendingPathComponent("capabilities.yaml"),
                hostBundleID: "dev.perry.PerryTests"
            ), allowsForegroundInput: allowed)
            let sessionID = "finder-\(allowed)"
            _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
            _ = try await client.execute(ComputerAction(stepID: "click", operation: .click(point)), sessionID: sessionID)
            await client.shutdown()
        }
        let clicks = requestLines().filter { $0.contains("\"name\":\"click\"") }
        XCTAssertEqual(clicks.filter { $0.contains("\"delivery_mode\":\"background\"") }.count, 1)
        XCTAssertEqual(clicks.filter { $0.contains("\"delivery_mode\":\"foreground\"") }.count, 1)
    }

    func testPreparedSelectionNeverRetargetsAnOldTokenByLabel() async throws {
        try Data().write(to: testDirectory.appendingPathComponent("snapshot-tokens"))
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let session = "prepared-selection"
        let target = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: session).target
        let window = ExecutableAction.WindowIdentity(
            bundleID: target.bundleID, processID: target.processID, windowID: UInt32(target.windowID),
            connectionGeneration: target.connectionGeneration
        )
        let stale = ComputerTarget.element(id: "s0000:4", label: "Save", point: nil)
        do {
            _ = try await client.execute(ComputerAction(
                stepID: "stale", operation: .click(stale), expectedWindow: window, requiresSnapshotToken: true
            ), sessionID: session)
            XCTFail("accepted an old snapshot")
        } catch ScreenDriverError.staleTarget {}
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"click\"") })
        let fresh = ComputerTarget.element(id: "s0001:4", label: nil, point: nil)
        _ = try await client.execute(ComputerAction(
            stepID: "fresh", operation: .click(fresh), expectedWindow: window, requiresSnapshotToken: true
        ), sessionID: session)
        XCTAssertEqual(requestLines().filter { $0.contains("\"name\":\"click\"") }.count, 1)
    }

    func testCurrentSnapshotElementActsByTokenWithoutRequerying() async throws {
        try Data().write(to: testDirectory.appendingPathComponent("snapshot-tokens"))
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "snapshot-token"
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
        let area = ComputerTarget.element(id: "s0001:4", label: nil, point: ComputerCoordinates(x: 50, y: 50))
        _ = try await client.execute(ComputerAction(stepID: "key", operation: .pressKey(key: "end", modifiers: [], target: area)), sessionID: sessionID)
        let lines = requestLines()
        XCTAssertEqual(lines.filter { $0.contains("\"name\":\"get_window_state\"") }.count, 1)
        XCTAssertTrue(lines.contains { $0.contains("\"name\":\"press_key\"") && $0.contains("\"element_token\":\"s0001:4\"") })
    }

    func testUnknownElementCannotBecomeAnUntargetedKeyboardAction() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "unknown-element"
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
        do {
            _ = try await client.execute(
                try ComputerAction(
                    actionID: "missing-control",
                    command: .pressKey("Return", modifiers: [], target: .accessibilityID("missing-control"))
                ),
                sessionID: sessionID
            )
            XCTFail("A missing control must not redirect keys to the focused control")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .targetNotFound)
        }
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"press_key\"") })
    }

    func testActionRefusesWindowIdentityThePlanWasNotBoundTo() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let sessionID = "identity-guard"
        let capture = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionID
        )
        let target = capture.target
        let matching = ExecutableAction.WindowIdentity(
            bundleID: target.bundleID,
            processID: target.processID,
            windowID: UInt32(target.windowID),
            connectionGeneration: target.connectionGeneration
        )
        _ = try await client.execute(
            try ComputerAction(
                actionID: "same-window",
                command: .click(.windowPixels(x: 10, y: 10)),
                expectedWindow: matching
            ),
            sessionID: sessionID
        )
        do {
            _ = try await client.execute(
                try ComputerAction(
                    actionID: "other-window",
                    command: .click(.windowPixels(x: 10, y: 10)),
                    expectedWindow: ExecutableAction.WindowIdentity(
                        bundleID: target.bundleID,
                        processID: target.processID,
                        windowID: UInt32(target.windowID) + 500,
                        connectionGeneration: target.connectionGeneration
                    )
                ),
                sessionID: sessionID
            )
            XCTFail("a plan bound to another window must not act on this one")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .targetMismatch)
        }
        let clicks = requestLines().filter { $0.contains("\"name\":\"click\"") }
        XCTAssertEqual(clicks.count, 1, "the mismatched action must not reach the driver")
    }

    func testLateResponseDoesNotReplayAction() async throws {
        let client = makeClient()
        let sessionID = "cancelled-action"
        _ = try await client.capture(target: ScreenTargetHint(processID: 4242, windowID: 1001), sessionID: sessionID)
        try createMarker("delay-action")
        let completed = expectation(description: "cancelled requester completes")
        let requester = Task {
            defer { completed.fulfill() }
            try await client.execute(
                try clickAction(id: "cancelled"),
                sessionID: sessionID
            )
        }
        let releaseMarker = testDirectory.appendingPathComponent("release-action")
        addTeardownBlock {
            do {
                try Data([1]).write(to: releaseMarker)
            } catch {
                XCTFail("could not release the delayed action: \(error)")
            }
            requester.cancel()
            do {
                _ = try await requester.value
                XCTFail("cancelled requester completed during teardown")
            } catch is CancellationError {
            } catch {
                XCTFail("cancelled requester failed during teardown: \(error)")
            }
            await client.shutdown()
        }
        try await waitForMarker("action-delayed")
        requester.cancel()
        await fulfillment(of: [completed], timeout: 0.5)
        try createMarker("release-action")
        do {
            _ = try await requester.value
            XCTFail("cancelled action completed")
        } catch is CancellationError {
        }

        try await waitForMarker("late-response")
        let second = try await client.execute(
            try clickAction(id: "after-cancel"),
            sessionID: sessionID
        )
        XCTAssertEqual(second.stepID, "after-cancel")
        XCTAssertEqual(requestLines().filter { $0.contains("\"name\":\"click\"") }.count, 2)
    }

    func testNoRestartTimeoutRetiresClientAndRejectsLaterActions() async throws {
        let client = makeClient(allowsRestart: false, requestTimeout: .milliseconds(700))
        let directory = try XCTUnwrap(testDirectory)
        let sessionID = "timeout-retirement"
        _ = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionID
        )
        try createMarker("delay-action")
        let completed = expectation(description: "timed out requester completes")
        let requester = Task {
            defer { completed.fulfill() }
            try await client.execute(
                try clickAction(id: "timed-out"),
                sessionID: sessionID
            )
        }
        let pid = try Self.processID(forStart: 1, in: directory)
        let releaseMarker = directory.appendingPathComponent("release-action")
        addTeardownBlock {
            do {
                try Data([1]).write(to: releaseMarker)
            } catch {
                XCTFail("could not release the delayed action: \(error)")
            }
            requester.cancel()
            await Self.terminateTestOwnedProcess(pid)
            await client.shutdown()
        }

        try await waitForMarker("action-delayed")
        guard await XCTWaiter.fulfillment(of: [completed], timeout: 17) == .completed else {
            requester.cancel()
            throw CuaTestError.timeout("timed out requester did not finish")
        }
        do {
            _ = try await requester.value
            XCTFail("a timed-out action completed")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .requestTimedOut)
        } catch {
            XCTFail("timed-out action failed with an unexpected error: \(error)")
        }

        let health = await client.health()
        XCTAssertFalse(health.ready)
        do {
            _ = try await client.execute(
                try clickAction(id: "after-timeout"),
                sessionID: sessionID
            )
            XCTFail("a no-restart client accepted an action after timeout")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .processExited)
        }
        XCTAssertEqual(startCount(), 1)
    }

    func testRestartableTimeoutRetiresWedgedDriverAndRespawns() async throws {
        let client = makeClient(requestTimeout: .milliseconds(700))
        let directory = try XCTUnwrap(testDirectory)
        let sessionID = "timeout-respawn"
        _ = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionID
        )
        try await waitForStartCount(1)
        let wedgedPID = try Self.processID(forStart: 1, in: directory)
        try createMarker("delay-action")
        let completed = expectation(description: "timed out requester completes")
        let requester = Task {
            defer { completed.fulfill() }
            try await client.execute(
                try clickAction(id: "timed-out"),
                sessionID: sessionID
            )
        }
        addTeardownBlock {
            do {
                try Data([1]).write(to: directory.appendingPathComponent("release-action"))
            } catch {
                XCTFail("could not release the delayed action: \(error)")
            }
            requester.cancel()
            for index in [1, 2] {
                if let pid = Self.processIDIfPresent(forStart: index, in: directory) {
                    await Self.terminateTestOwnedProcess(pid)
                }
            }
            await client.shutdown()
        }

        try await waitForMarker("action-delayed")
        guard await XCTWaiter.fulfillment(of: [completed], timeout: 17) == .completed else {
            requester.cancel()
            throw CuaTestError.timeout("timed out requester did not finish")
        }
        do {
            _ = try await requester.value
            XCTFail("a timed-out action completed")
        } catch let error as ScreenDriverError {
            XCTAssertEqual(error, .requestTimedOut)
        } catch {
            XCTFail("timed-out action failed with an unexpected error: \(error)")
        }

        try FileManager.default.removeItem(
            at: directory.appendingPathComponent("delay-action")
        )
        try Data([1]).write(to: directory.appendingPathComponent("release-action"))
        let recovered: StepResult
        do {
            recovered = try await client.execute(
                try clickAction(id: "after-timeout"),
                sessionID: sessionID
            )
        } catch {
            XCTFail("recovery execute failed with \(type(of: error)): \(error)")
            return
        }
        XCTAssertTrue(recovered.success)
        try await waitForStartCount(2)
        let respawnedPID = try Self.processID(forStart: 2, in: directory)
        XCTAssertNotEqual(respawnedPID, wedgedPID)
        let wedgedExited = try await Self.waitForProcessExit(wedgedPID, within: 2)
        XCTAssertTrue(wedgedExited, "timed-out request left wedged driver \(wedgedPID) alive")
    }

    func testPreCancelledActionDoesNotStartDriver() async throws {
        let client = makeClient()
        addTeardownBlock { await client.shutdown() }
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            try await client.execute(
                try clickAction(id: "pre-cancelled"),
                sessionID: "pre-cancelled"
            )
        }
        do {
            _ = try await task.value
            XCTFail("pre-cancelled action completed")
        } catch is CancellationError {
        }
        XCTAssertEqual(startCount(), 0)
    }

    func testWorkerRetirementStopsDelayedWorkerWithin500Milliseconds() async throws {
        let client = makeClient()
        let directory = try XCTUnwrap(testDirectory)
        addTeardownBlock {
            if let pid = Self.processIDIfPresent(forStart: 1, in: directory) {
                await Self.terminateTestOwnedProcess(pid)
            }
            await client.shutdown()
        }
        let sessionID = "retiring-delayed-worker"
        _ = try await client.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionID
        )
        try createMarker("delay-action")
        let requester = Task {
            try await client.execute(
                try clickAction(id: "delayed-retire"),
                sessionID: sessionID
            )
        }
        addTeardownBlock {
            if let pid = Self.processIDIfPresent(forStart: 1, in: directory) {
                await Self.terminateTestOwnedProcess(pid)
            }
            do {
                try Data([1]).write(to: directory.appendingPathComponent("release-action"))
            } catch {
                XCTFail("could not release the delayed action: \(error)")
            }
            requester.cancel()
            await client.shutdown()
        }

        try await waitForMarker("action-delayed")
        let pid = try Self.processID(forStart: 1, in: directory)
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("release-action").path))
        let started = ContinuousClock.now
        try await retireWithinDeadline(client)
        XCTAssertLessThanOrEqual(started.duration(to: .now), .milliseconds(500))
        XCTAssertTrue(
            Self.processHasExited(pid),
            "retirement returned while delayed worker \(pid) was still alive"
        )
    }

    func testWorkerRetirementDoesNotInterruptAnotherClient() async throws {
        let clientA = makeClient()
        let clientB = makeClient()
        let directory = try XCTUnwrap(testDirectory)
        addTeardownBlock {
            for index in [1, 2] {
                if let pid = Self.processIDIfPresent(forStart: index, in: directory) {
                    await Self.terminateTestOwnedProcess(pid)
                }
            }
            await clientA.shutdown()
            await clientB.shutdown()
        }
        let sessionA = "retiring-client-a"
        let sessionB = "retiring-client-b"

        _ = try await clientA.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionA
        )
        try await waitForStartCount(1)
        _ = try await clientB.capture(
            target: ScreenTargetHint(processID: 4242, windowID: 1001),
            sessionID: sessionB
        )
        try await waitForStartCount(2)
        let pidA = try Self.processID(forStart: 1, in: directory)
        let pidB = try Self.processID(forStart: 2, in: directory)
        try createMarker("delay-action")
        let requesterA = Task {
            try await clientA.execute(
                try clickAction(id: "client-a-delayed"),
                sessionID: sessionA
            )
        }
        addTeardownBlock {
            await Self.terminateTestOwnedProcess(pidA)
            await Self.terminateTestOwnedProcess(pidB)
            do {
                try Data([1]).write(to: directory.appendingPathComponent("release-action"))
            } catch {
                XCTFail("could not release the delayed action: \(error)")
            }
            requesterA.cancel()
            await clientA.shutdown()
            await clientB.shutdown()
        }

        try await waitForMarker("action-delayed")
        let started = ContinuousClock.now
        try await retireWithinDeadline(clientA)
        XCTAssertLessThanOrEqual(started.duration(to: .now), .milliseconds(500))
        XCTAssertTrue(
            Self.processHasExited(pidA),
            "retirement returned while client A worker \(pidA) was still alive"
        )

        let resultB = try await clientB.execute(
            try clickAction(id: "client-b-action"),
            sessionID: sessionB
        )
        XCTAssertTrue(resultB.success)
        XCTAssertFalse(Self.processHasExited(pidB), "retirement interrupted client B worker \(pidB)")
    }

    func testRetiredClientCannotRestartAfterReload() async throws {
        let client = makeClient()
        let directory = try XCTUnwrap(testDirectory)
        addTeardownBlock {
            if let pid = Self.processIDIfPresent(forStart: 1, in: directory) {
                await Self.terminateTestOwnedProcess(pid)
            }
            await client.shutdown()
        }
        let health = await client.health()
        XCTAssertTrue(health.ready)
        try await retireWithinDeadline(client)
        let pid = try Self.processID(forStart: 1, in: directory)
        XCTAssertTrue(Self.processHasExited(pid))
        let requests = requestLines()

        let retiredHealth = await client.health()
        XCTAssertFalse(retiredHealth.ready)
        do {
            _ = try await client.capture(
                target: ScreenTargetHint(processID: 4242, windowID: 1001),
                sessionID: "retired"
            )
            XCTFail("A retired client restarted for capture")
        } catch is ScreenDriverError {
        }
        await client.reloadConfiguration()
        let reloadedHealth = await client.health()
        XCTAssertFalse(reloadedHealth.ready)
        try await retireWithinDeadline(client)
        XCTAssertEqual(startCount(), 1)
        XCTAssertEqual(requestLines(), requests)
    }

    func testRetirementDuringInitializationStopsWorkerAndCompletesWaiter() async throws {
        let client = makeClient()
        let directory = try XCTUnwrap(testDirectory)
        try createMarker("delay-initialize")
        let finished = expectation(description: "initialization waiter completed")
        let healthTask = Task {
            defer { finished.fulfill() }
            return await client.health()
        }
        addTeardownBlock {
            if let pid = Self.processIDIfPresent(forStart: 1, in: directory) {
                await Self.terminateTestOwnedProcess(pid)
            }
            await client.shutdown()
            healthTask.cancel()
        }
        try await waitForRequest(containing: "\"method\":\"initialize\"")
        let pid = try Self.processID(forStart: 1, in: directory)
        let started = ContinuousClock.now
        try await retireWithinDeadline(client)
        XCTAssertLessThanOrEqual(started.duration(to: .now), .milliseconds(500))
        XCTAssertTrue(Self.processHasExited(pid))
        await fulfillment(of: [finished], timeout: 0.5)
        let health = await healthTask.value
        XCTAssertFalse(health.ready)
        XCTAssertEqual(startCount(), 1)
        XCTAssertFalse(requestLines().contains { $0.contains("\"name\":\"check_permissions\"") })
    }

    func testRetirementRetainsOwnershipAfterShutdownDetachesConnection() async throws {
        let client = makeClient()
        let directory = try XCTUnwrap(testDirectory)
        addTeardownBlock {
            if let pid = Self.processIDIfPresent(forStart: 1, in: directory) {
                await Self.terminateTestOwnedProcess(pid)
            }
            await client.shutdown()
        }
        try createMarker("hold-old")
        let health = await client.health()
        XCTAssertTrue(health.ready)
        let pid = try Self.processID(forStart: 1, in: directory)
        await client.shutdown()

        let started = ContinuousClock.now
        try await retireWithinDeadline(client, cancelCaller: true)
        XCTAssertLessThanOrEqual(started.duration(to: .now), .milliseconds(500))
        XCTAssertTrue(Self.processHasExited(pid))
        XCTAssertEqual(startCount(), 1)
    }

    func testRetirementWaitsForChildAfterParentExits() async throws {
        let client = makeClient()
        let directory = try XCTUnwrap(testDirectory)
        addTeardownBlock {
            for index in [99, 1] {
                if let pid = Self.processIDIfPresent(forStart: index, in: directory) {
                    await Self.terminateTestOwnedProcess(pid)
                }
            }
            await client.shutdown()
        }
        try createMarker("child-worker")
        let health = await client.health()
        XCTAssertTrue(health.ready)
        try await waitForMarker("pid-99")
        let parent = try Self.processID(forStart: 1, in: directory)
        let child = try Self.processID(forStart: 99, in: directory)
        XCTAssertEqual(getpgid(parent), parent)
        XCTAssertEqual(getpgid(child), parent)
        let started = ContinuousClock.now
        try await retireWithinDeadline(client)
        XCTAssertLessThanOrEqual(started.duration(to: .now), .milliseconds(500))
        XCTAssertTrue(Self.processHasExited(parent))
        XCTAssertTrue(Self.processHasExited(child))
    }

    private func retireWithinDeadline(_ client: CuaDriverClient, cancelCaller: Bool = false) async throws {
        let completed = expectation(description: "worker retirement completed")
        let task = Task {
            defer { completed.fulfill() }
            if cancelCaller {
                withUnsafeCurrentTask { $0?.cancel() }
            }
            try await client.retire()
        }
        guard await XCTWaiter.fulfillment(of: [completed], timeout: 1) == .completed else {
            task.cancel()
            throw CuaTestError.timeout("worker retirement did not complete")
        }
        try await task.value
    }

    private func makeClient(
        allowsRestart: Bool = true,
        hostBundleID: String = "dev.perry.PerryTests",
        windowImageCapture: NativeWindowCapture? = nil,
        requestTimeout: Duration? = nil
    ) -> CuaDriverClient {
        CuaDriverClient(
            configuration: CuaDriverConfiguration(
                executableURL: driverURL,
                capabilityManifestURL: testDirectory.appendingPathComponent("capabilities.yaml"),
                hostBundleID: hostBundleID
            ),
            allowsRestart: allowsRestart,
            windowImageCapture: windowImageCapture,
            requestTimeout: requestTimeout
        )
    }

    private func makeBundleFixture(includeDriver: Bool = true) throws -> Bundle {
        let bundleURL = testDirectory.appendingPathComponent("Perry.app", isDirectory: true)
        let contentsURL = bundleURL.appendingPathComponent("Contents", isDirectory: true)
        let resourcesURL = contentsURL.appendingPathComponent("Resources", isDirectory: true)
        let cuaURL = resourcesURL.appendingPathComponent("CuaDriver", isDirectory: true)
        let binURL = cuaURL.appendingPathComponent("bin", isDirectory: true)
        let macOSURL = contentsURL.appendingPathComponent("MacOS", isDirectory: true)
        try FileManager.default.createDirectory(at: binURL, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: macOSURL, withIntermediateDirectories: true)
        let infoPlist = #"""
        <?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
        <plist version="1.0">
        <dict>
            <key>CFBundleExecutable</key>
            <string>Perry</string>
            <key>CFBundleIdentifier</key>
            <string>dev.perry.Perry.fixture</string>
            <key>CFBundlePackageType</key>
            <string>APPL</string>
        </dict>
        </plist>
        """#
        try Data(infoPlist.utf8).write(to: contentsURL.appendingPathComponent("Info.plist"))
        try Data("capabilities".utf8).write(to: cuaURL.appendingPathComponent("capabilities.yaml"))
        try Data([1]).write(to: macOSURL.appendingPathComponent("Perry"))
        try FileManager.default.setAttributes(
            [.posixPermissions: 0o755],
            ofItemAtPath: macOSURL.appendingPathComponent("Perry").path
        )
        if includeDriver {
            let driverURL = binURL.appendingPathComponent("cua-driver")
            try Data([1]).write(to: driverURL)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: driverURL.path)
        }
        return try XCTUnwrap(Bundle(url: bundleURL))
    }

    private func discoverBundledFixture(
        bundle: Bundle,
        hostIdentity: ScreenCodeIdentity,
        driverIdentity: ScreenCodeIdentity,
        identityVerifier: @escaping (URL) -> Bool
    ) throws -> CuaDriverConfiguration? {
        let hostURL = bundle.bundleURL.resolvingSymlinksInPath().standardizedFileURL
        let driverURL = try XCTUnwrap(
            bundle.url(forResource: "cua-driver", withExtension: nil, subdirectory: "CuaDriver/bin")
        )
        let resolvedDriverURL = driverURL.resolvingSymlinksInPath().standardizedFileURL
        return CuaDriverConfiguration.discover(
            bundle: bundle,
            identityVerifier: identityVerifier,
            codeIdentityReader: { url in
                let resolvedURL = url.resolvingSymlinksInPath().standardizedFileURL
                if resolvedURL == hostURL {
                    return hostIdentity
                }
                if resolvedURL == resolvedDriverURL {
                    return driverIdentity
                }
                return nil
            }
        )
    }

    private func createMarker(_ name: String) throws {
        try Data([1]).write(to: testDirectory.appendingPathComponent(name))
    }

    private func clickAction(id: String) throws -> ComputerAction {
        try ComputerAction(
            actionID: id,
            command: .click(.windowPixels(x: 12, y: 20))
        )
    }

    private func requestLines() -> [String] {
        guard let content = try? String(
            contentsOf: testDirectory.appendingPathComponent("requests.log"),
            encoding: .utf8
        ) else {
            return []
        }
        return content.split(whereSeparator: { $0 == "\n" }).map(String.init)
    }

    private func startCount() -> Int {
        guard let content = try? String(
            contentsOf: testDirectory.appendingPathComponent("starts"),
            encoding: .utf8
        ) else {
            return 0
        }
        return Int(content.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0
    }

    private static func processID(forStart count: Int, in directory: URL) throws -> pid_t {
        let content = try String(
            contentsOf: directory.appendingPathComponent("pid-\(count)"),
            encoding: .utf8
        )
        let pid = try XCTUnwrap(pid_t(content.trimmingCharacters(in: .whitespacesAndNewlines)))
        guard pid > 1, pid != getpid() else {
            throw CuaTestError.timeout("fixture returned an unsafe process ID")
        }
        return pid
    }

    private static func processIDIfPresent(forStart count: Int, in directory: URL) -> pid_t? {
        guard FileManager.default.fileExists(atPath: directory.appendingPathComponent("pid-\(count)").path) else {
            return nil
        }
        do {
            return try processID(forStart: count, in: directory)
        } catch {
            XCTFail("could not read the test-owned process ID: \(error)")
            return nil
        }
    }

    private static func processHasExited(_ pid: pid_t) -> Bool {
        var status: Int32 = 0
        let result = waitpid(pid, &status, WNOHANG)
        if result == pid { return true }
        if result == -1 { return errno == ECHILD || errno == ESRCH }
        return false
    }

    private static func waitForProcessExit(
        _ pid: pid_t,
        within timeout: TimeInterval
    ) async throws -> Bool {
        let deadline = DispatchTime.now().uptimeNanoseconds + UInt64(timeout * 1_000_000_000)
        while DispatchTime.now().uptimeNanoseconds < deadline {
            if processHasExited(pid) {
                return true
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        return processHasExited(pid)
    }

    private static func terminateTestOwnedProcess(_ pid: pid_t) async {
        guard !processHasExited(pid) else { return }
        _ = kill(pid, SIGKILL)
        do {
            let exited = try await waitForProcessExit(pid, within: 0.5)
            if !exited {
                XCTFail("test-owned worker \(pid) remained alive during teardown")
            }
        } catch {
            XCTFail("could not verify test-owned worker \(pid) teardown: \(error)")
        }
    }

    private func waitForRequest(containing value: String, count: Int = 1) async throws {
        let deadline = Date().addingTimeInterval(3)
        while Date() < deadline {
            if requestLines().filter({ $0.contains(value) }).count >= count {
                return
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        throw CuaTestError.timeout("request \(value) did not occur \(count) time(s)")
    }

    private func waitForStartCount(_ expected: Int) async throws {
        let deadline = Date().addingTimeInterval(3)
        while Date() < deadline {
            if startCount() >= expected {
                return
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        throw CuaTestError.timeout("expected \(expected) driver starts, found \(startCount())")
    }

    private func waitForMarker(_ name: String) async throws {
        let marker = testDirectory.appendingPathComponent(name)
        let deadline = Date().addingTimeInterval(3)
        while Date() < deadline {
            if FileManager.default.fileExists(atPath: marker.path) {
                return
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        throw CuaTestError.timeout("marker \(name) did not appear")
    }
}

final class CuaLabelMatchTests: XCTestCase {
    private func state(_ elements: [(label: String, token: String)]) throws -> CuaWindowState {
        let payload = JSONValue.object(["structuredContent": .object([
            "elements": .array(elements.map { .object(["label": .string($0.label), "element_token": .string($0.token)]) }),
        ])])
        return try XCTUnwrap(CuaToolOutput(payload).structure(CuaWindowState.self))
    }

    func testAnExactLabelBeatsALongerOneThatContainsIt() throws {
        let window = try state([("Save As…", "s1:1"), ("Save", "s1:2")])
        XCTAssertEqual(window.uniqueTokenMatching(label: "Save"), "s1:2")
    }

    func testTwoControlsWithTheSameLabelAreAmbiguous() throws {
        XCTAssertNil(try state([("Close", "s1:1"), ("Close", "s1:2")]).uniqueTokenMatching(label: "Close"))
    }

    func testAPartialLabelMatchesOnlyWhenItIsTheOnlyOne() throws {
        XCTAssertEqual(try state([("Export PDF…", "s1:3")]).uniqueTokenMatching(label: "Export"), "s1:3")
        XCTAssertNil(try state([("Save As…", "s1:1"), ("Don’t Save", "s1:2")]).uniqueTokenMatching(label: "Save"))
    }
}
