import AppKit
import Darwin
import Foundation
import PerryBrain
import PerryCore
import PerryRuntimes
import ScreenCaptureKit

private struct DriverArguments: Encodable {
    var pid: Int32?
    var windowId: Int64?
    var session: String?
    var deliveryMode: String?
    var elementToken: String?
    var x: Double?
    var y: Double?
    var text: String?
    var value: String?
    var direction: String?
    var amount: Int?
    var by: String?
    var key: String?
    var modifiers: [String]?
    var keys: [String]?
    var fromX: Double?
    var fromY: Double?
    var toX: Double?
    var toY: Double?
    var durationMs: Int?
    var steps: Int?
    var onScreenOnly: Bool?
    var includeScreenshot: Bool?
    var includeAccessibilityTree: Bool?
    var displayOnly: Bool?
    var query: String?
    var maxElements: Int?
    var timeoutMs: Int?
    var treeFormat: String?
}

private struct RunStepsArguments: Encodable {
    struct Step: Encodable {
        let tool: String
        let args: DriverArguments
    }

    let steps: [Step]
    let session: String
    let foregroundFallback: Bool
    let delayMs: Int
}

private struct DriverCall {
    let tool: String
    var arguments: DriverArguments
}

private struct CuaOwnedProcess {
    let process: Process
    let processGroup: pid_t?

    var hasExited: Bool {
        if let processGroup {
            return kill(-processGroup, 0) == -1 && errno == ESRCH
        }
        if !process.isRunning { return true }
        var status: Int32 = 0
        let waited = waitpid(process.processIdentifier, &status, WNOHANG)
        if waited == process.processIdentifier { return true }
        if waited == -1 && errno == ECHILD { return true }
        return kill(process.processIdentifier, 0) == -1 && errno == ESRCH
    }

    func signal(_ signal: Int32) throws {
        let target: pid_t
        if let processGroup {
            target = -processGroup
        } else {
            guard process.isRunning else { return }
            target = process.processIdentifier
        }
        guard kill(target, signal) == 0 || errno == ESRCH else {
            throw ScreenDriverError.terminationUnconfirmed
        }
    }
}

/// Rings when an owned driver process exits, so teardown waits on the exit instead of polling for it.
final class CuaExitBell: @unchecked Sendable {
    private let lock = NSLock()
    private var rings: UInt64 = 0
    private var waiters: [UUID: CheckedContinuation<Void, Never>] = [:]

    var count: UInt64 { lock.withLock { rings } }

    func ring() {
        let woken = lock.withLock { () -> [UUID: CheckedContinuation<Void, Never>] in
            rings &+= 1
            defer { waiters = [:] }
            return waiters
        }
        for waiter in woken.values { waiter.resume() }
    }

    /// Returns once the bell has rung since `seen`, or after `limit` as a fallback for a missed ring.
    func wait(after seen: UInt64, limit: Duration) async {
        await withTaskGroup(of: Void.self) { group in
            group.addTask { await self.nextRing(after: seen) }
            group.addTask { try? await Task.sleep(for: limit) }
            await group.next()
            group.cancelAll()
        }
    }

    private func nextRing(after seen: UInt64) async {
        let token = UUID()
        await withTaskCancellationHandler {
            await withCheckedContinuation { (waiter: CheckedContinuation<Void, Never>) in
                let resumeNow = lock.withLock { () -> Bool in
                    if rings != seen || Task.isCancelled { return true }
                    waiters[token] = waiter
                    return false
                }
                if resumeNow { waiter.resume() }
            }
        } onCancel: {
            lock.withLock { waiters.removeValue(forKey: token) }?.resume()
        }
    }
}

private struct CuaSessionState: Sendable {
    let generation: UInt64
    let target: ScreenWindowTarget
    let snapshotID: String?
    let elementLabels: [String: String]
    var elementInfo: [String: CuaElementInfo] = [:]
}

private struct CuaConnection {
    let generation: UInt64
    let process: Process
    let rpc: JSONRPCConnection
    let input: FileHandle
    let output: FileHandle
    let monitor: Task<Void, Never>
    var initialization: Task<Void, Error>?
}

enum WindowCapturePurpose: Sendable {
    /// Cua must own the screenshot frame for later coordinate actions and verification.
    case interactive
    /// Keep the driver's coordinate frame but bound AX traversal on the automatic first look.
    case firstEvidence
    case guide
    case preview
    case elements
}

struct NativeWindowImage: Sendable, Equatable {
    let data: Data
    let mimeType: String
}

/// Returns nil whenever the window cannot be captured on its own, so the driver captures it instead.
typealias NativeWindowCapture = @Sendable (ScreenWindowTarget) async throws -> NativeWindowImage?

private enum NativeWindowScreenshot {
    static let enabled = ProcessInfo.processInfo.environment["PERRY_NATIVE_CAPTURE"] != "0"
    static let timeout = Duration.milliseconds(250)
    static let sizeTolerance = 1.5
    static let jpegQuality: CGFloat = 0.9

    /// One window, no desktop fallback. The window's metadata is checked again here because the target
    /// came from an earlier listing. Asks for no permission it does not already hold.
    static func capture(_ target: ScreenWindowTarget) async throws -> NativeWindowImage? {
        guard !Task.isCancelled, CGWindowID(exactly: target.windowID) != nil,
              CGPreflightScreenCaptureAccess(), target.isOnScreen, target.isOnCurrentSpace,
              isShareable(target),
              let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true),
              let window = content.windows.first(where: { $0.windowID == CGWindowID(truncatingIfNeeded: target.windowID) }),
              window.isOnScreen,
              let app = window.owningApplication, app.processID == target.processID,
              app.bundleIdentifier.caseInsensitiveCompare(target.bundleID) == .orderedSame,
              abs(window.frame.minX - target.x) <= sizeTolerance,
              abs(window.frame.minY - target.y) <= sizeTolerance,
              abs(window.frame.width - target.width) <= sizeTolerance,
              abs(window.frame.height - target.height) <= sizeTolerance else { return nil }
        if let title = window.title,
           TrustGuard().isWindowBlocked(WindowContext(appBundleID: target.bundleID, title: title)) {
            throw ScreenDriverError.protectedTarget
        }
        try Task.checkCancellation()
        guard window.title == target.title else { return nil }
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let scale = Double(filter.pointPixelScale)
        let configuration = SCStreamConfiguration()
        configuration.width = Int((window.frame.width * scale).rounded())
        configuration.height = Int((window.frame.height * scale).rounded())
        configuration.showsCursor = false
        configuration.ignoreShadowsSingleWindow = true
        guard configuration.width > 0, configuration.height > 0,
              let image = try? await SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration),
              !Task.isCancelled, image.width == configuration.width, image.height == configuration.height,
              isShareable(target),
              let data = ModelImage.jpeg(image, quality: jpegQuality) else { return nil }
        return NativeWindowImage(data: data, mimeType: "image/jpeg")
    }

    /// Windows that opt out of sharing are never read natively.
    private static func isShareable(_ target: ScreenWindowTarget) -> Bool {
        guard let id = CGWindowID(exactly: target.windowID),
              let rows = CGWindowListCopyWindowInfo(.optionIncludingWindow, id) as? [[String: Any]],
              let row = rows.first(where: { $0[kCGWindowNumber as String] as? Int64 == target.windowID }),
              row[kCGWindowOwnerPID as String] as? Int32 == target.processID,
              row[kCGWindowIsOnscreen as String] as? Bool == true,
              let bounds = row[kCGWindowBounds as String] as? NSDictionary,
              let frame = CGRect(dictionaryRepresentation: bounds),
              abs(frame.minX - target.x) <= sizeTolerance, abs(frame.minY - target.y) <= sizeTolerance,
              abs(frame.width - target.width) <= sizeTolerance, abs(frame.height - target.height) <= sizeTolerance,
              let sharing = row[kCGWindowSharingState as String] as? Int else { return false }
        return sharing != Int(CGWindowSharingType.none.rawValue)
    }

    /// Bounded so a stuck capture costs the driver path no more than the timeout.
    static func race(_ capture: @escaping NativeWindowCapture, target: ScreenWindowTarget) async throws -> NativeWindowImage? {
        let (outcomes, continuation) = AsyncStream.makeStream(of: Result<NativeWindowImage?, Error>.self)
        let job = Task {
            do {
                continuation.yield(.success(try await capture(target)))
            } catch let error as ScreenDriverError where error == .protectedTarget {
                continuation.yield(.failure(error))
            } catch {
                continuation.yield(.success(nil))
            }
        }
        let timer = Task {
            try? await Task.sleep(for: timeout)
            continuation.yield(.success(nil))
        }
        defer {
            job.cancel()
            timer.cancel()
            continuation.finish()
        }
        return try await withTaskCancellationHandler {
            for await outcome in outcomes { return try outcome.get() }
            return nil
        } onCancel: {
            continuation.finish()
        }
    }
}

/// What the window server and Accessibility say about an app's focused window, read without the driver.
struct FocusedWindowFacts: Sendable {
    static let frameTolerance = 0.5

    let bundleID: String
    let processID: pid_t
    let windowID: Int64
    let title: String
    let frame: CGRect
    let zIndex: Int

    func target(generation: UInt64, sessionID: String) -> ScreenWindowTarget {
        ScreenWindowTarget(bundleID: bundleID, processID: processID, windowID: windowID, connectionGeneration: generation,
                           sessionID: sessionID, title: title, x: frame.minX, y: frame.minY, width: frame.width,
                           height: frame.height, zIndex: zIndex, isOnScreen: true, isOnCurrentSpace: true)
    }

    /// True when `target` is this exact window, in the same place, still showing on the current space.
    /// Stacking order is ignored: it moves whenever any other window does and never changes what is clicked.
    func proves(_ target: ScreenWindowTarget) -> Bool {
        bundleID.caseInsensitiveCompare(target.bundleID) == .orderedSame
            && processID == target.processID && windowID == target.windowID && title == target.title
            && target.isOnScreen && target.isOnCurrentSpace
            && abs(frame.minX - target.x) <= Self.frameTolerance && abs(frame.minY - target.y) <= Self.frameTolerance
            && abs(frame.width - target.width) <= Self.frameTolerance && abs(frame.height - target.height) <= Self.frameTolerance
    }
}

private enum CuaConfigurationSource {
    case discover
    case resolved(CuaDriverConfiguration?)
}

actor CuaDriverClient {
    private static let requestTimeout = Duration.seconds(15)
    private static let readTimeout = Duration.seconds(6)
    static let secureFieldNeedsTheUser = ScreenDriverError.toolRejected(
        "I can’t enter text in a password field here. Type it yourself, then continue."
    )
    private static let foregroundOnlyBundleIDs: Set<String> = ["com.apple.finder"]
    private static let windowManagerBundleID = "com.apple.WindowManager"

    private let allowsRestart: Bool
    private let allowsForegroundInput: Bool
    private let windowImageCapture: NativeWindowCapture?
    private var configurationSource: CuaConfigurationSource
    private var connection: CuaConnection?
    private var nextConnectionGeneration: UInt64 = 0
    private var startedSessions: [String: UInt64] = [:]
    private var sessionStates: [String: CuaSessionState] = [:]
    private var sessionTargets: [String: ScreenWindowTarget] = [:]
    private var ownedProcesses: [UInt64: CuaOwnedProcess] = [:]
    private var retired = false
    private var retirementTask: Task<Void, Error>?
    private let exitBell = CuaExitBell()

    init(allowsRestart: Bool = true, allowsForegroundInput: Bool = false, windowImageCapture: NativeWindowCapture? = nil) {
        self.allowsRestart = allowsRestart
        self.allowsForegroundInput = allowsForegroundInput
        self.windowImageCapture = windowImageCapture
        configurationSource = .discover
    }

    init(
        configuration: CuaDriverConfiguration?,
        allowsRestart: Bool = true,
        allowsForegroundInput: Bool = false,
        windowImageCapture: NativeWindowCapture? = nil
    ) {
        self.allowsRestart = allowsRestart
        self.allowsForegroundInput = allowsForegroundInput
        self.windowImageCapture = windowImageCapture
        configurationSource = .resolved(configuration)
    }

    func health() async -> ScreenDriverHealth {
        guard resolvedConfiguration() != nil else {
            return ScreenDriverHealth(
                ready: false,
                summary: "Screen control isn’t available. Reinstall Perry."
            )
        }
        do {
            let generation = try await ensureStarted()
            let output = try await callTool("check_permissions", DriverArguments(), generation: generation)
            let report = output.structure(CuaPermissionReport.self)
            guard report?.source?.attribution == "host", report?.source?.embedded == true else {
                return ScreenDriverHealth(
                    ready: false,
                    summary: "Screen control couldn’t confirm that Perry holds its permissions."
                )
            }
            guard report?.accessibility == true, report?.screenRecording == true else {
                return ScreenDriverHealth(
                    ready: false,
                    summary: "I need Accessibility and Screen Recording access. Turn both on for Perry in System Settings."
                )
            }
            return ScreenDriverHealth(ready: true, summary: "Screen control is ready.")
        } catch {
            return ScreenDriverHealth(ready: false, summary: "Screen control isn’t responding. Try again.")
        }
    }

    /// Spawns and initializes the driver process only: no session, window or permission call.
    /// A real call that arrives while this runs awaits the same initialization.
    func prewarm() async {
        guard !retired, resolvedConfiguration() != nil else { return }
        _ = try? await ensureStarted()
    }

    func target(for sessionID: String) -> ScreenWindowTarget? {
        guard let state = sessionStates[sessionID], state.generation == connection?.generation else { return nil }
        return state.target
    }

    func capture(target hint: ScreenTargetHint?, sessionID: String) async throws -> ScreenCapturedWindow {
        let resolvedTarget = try await resolveTarget(hint, sessionID: sessionID)
        return try await capture(resolvedTarget: resolvedTarget, sessionID: sessionID)
    }

    /// The PID-scoped live driver owns its own view tokens. A locally resolved window cannot authorize legacy actions.
    func resolveLiveTarget(_ hint: ScreenTargetHint?, sessionID: String) async throws -> ScreenWindowTarget {
        try Task.checkCancellation()
        guard !retired else { throw ScreenDriverError.processExited }
        if NativeWindowScreenshot.enabled, let hint, let facts = await Self.readFocusedWindow(hint),
           let target = selectTarget(from: [facts.target(generation: .max, sessionID: sessionID)], hint: hint) {
            try Task.checkCancellation()
            guard !retired else { throw ScreenDriverError.processExited }
            try ensureTargetAllowed(target)
            sessionStates[sessionID] = nil
            sessionTargets[sessionID] = nil
            return target
        }
        return try await resolveTarget(hint, sessionID: sessionID)
    }

    func resolveTarget(_ hint: ScreenTargetHint?, sessionID: String, forInsertion: Bool = false) async throws -> ScreenWindowTarget {
        sessionStates[sessionID] = nil
        sessionTargets[sessionID] = nil
        let wantsLocalWindow = Self.wantsLocalWindow(hint, forInsertion: forInsertion, nativeCapture: NativeWindowScreenshot.enabled)
        async let local = Self.focusedWindowFacts(wantsLocalWindow ? hint : nil)
        let generation = try await ensureStarted()
        // list_windows takes no session, so the session handshake and the window search share one round trip.
        async let session: Void = startSession(sessionID, generation: generation)
        let target: ScreenWindowTarget
        if let facts = await local,
           let focused = selectTarget(from: [facts.target(generation: generation, sessionID: sessionID)], hint: hint) {
            target = focused
        } else {
            let windows = try await listWindows(generation: generation, sessionID: sessionID, pid: hint?.processID)
            guard let listed = selectTarget(from: windows, hint: hint) else {
                throw ScreenDriverError.noTargetWindow
            }
            target = listed
        }
        try ensureTargetAllowed(target)
        try await session
        try Task.checkCancellation()
        guard connection?.generation == generation, startedSessions[sessionID] == generation else {
            throw ScreenDriverError.processExited
        }
        sessionTargets[sessionID] = target
        return target
    }

    /// The local read needs a running app to name its process and bundle; a window ID is optional because
    /// the read only answers when that process has exactly one ordinary window and it is the focused one.
    nonisolated static func wantsLocalWindow(_ hint: ScreenTargetHint?, forInsertion: Bool, nativeCapture: Bool) -> Bool {
        guard let hint, hint.processID != nil, hint.bundleID != nil else { return false }
        return forInsertion || nativeCapture
    }

    func capture(resolvedTarget: ScreenWindowTarget, sessionID: String, purpose: WindowCapturePurpose = .interactive) async throws -> ScreenCapturedWindow {
        try Task.checkCancellation()
        let generation = try validateResolvedTarget(resolvedTarget, sessionID: sessionID)
        let includeScreenshot = purpose != .elements
        var tree: CuaWindowState?
        var image: NativeWindowImage?
        if purpose == .guide, let capture = nativeWindowCapture() {
            async let raced = NativeWindowScreenshot.race(capture, target: resolvedTarget)
            let arguments = windowStateArguments(resolvedTarget, sessionID: sessionID, includeScreenshot: false)
            let quick = try await callTool("get_window_state", arguments, generation: generation, timeout: Self.readTimeout)
            tree = quick.structure(CuaWindowState.self)
            if let candidate = try await raced, let tree, Self.provesNoSecureContent(tree) {
                image = candidate
            }
        }
        try Task.checkCancellation()
        let screenshotData: Data
        let mimeType: String
        if let image {
            screenshotData = image.data
            mimeType = image.mimeType
        } else {
            var arguments = windowStateArguments(resolvedTarget, sessionID: sessionID, includeScreenshot: includeScreenshot)
            if purpose == .firstEvidence { arguments.timeoutMs = 100 }
            if tree != nil || purpose == .preview {
                arguments.includeAccessibilityTree = false
                arguments.displayOnly = true
            }
            let output = try await callTool("get_window_state", arguments, generation: generation, timeout: Self.readTimeout)
            if tree == nil, purpose != .preview { tree = output.structure(CuaWindowState.self) }
            screenshotData = output.images.first ?? Data()
            mimeType = output.imageMIMEType ?? "image/png"
        }
        let state = tree
        if includeScreenshot, screenshotData.isEmpty {
            throw ScreenDriverError.noScreenshot
        }
        guard connection?.generation == generation, startedSessions[sessionID] == generation else {
            throw ScreenDriverError.processExited
        }
        sessionStates[sessionID] = CuaSessionState(
            generation: generation,
            target: resolvedTarget,
            snapshotID: state?.snapshotId,
            elementLabels: state?.labels ?? [:],
            elementInfo: state?.info ?? [:]
        )
        sessionTargets[sessionID] = resolvedTarget
        return ScreenCapturedWindow(
            target: resolvedTarget,
            screenshotData: screenshotData,
            screenshotMIMEType: mimeType,
            accessibilitySnapshot: state?.actionTokens,
            accessibilitySnapshotModel: state?.guideSnapshot(target: resolvedTarget),
            snapshotID: state?.snapshotId,
            elementDetails: state?.details ?? [:],
            treeComplete: purpose == .firstEvidence ? state?.truncated == false : state?.truncated != true
        )
    }

    private func nativeWindowCapture() -> NativeWindowCapture? {
        if let windowImageCapture { return windowImageCapture }
        guard NativeWindowScreenshot.enabled, let configuration = resolvedConfiguration(),
              ScreenCodeIdentity.isBundled(configuration.executableURL, inside: Bundle.main.bundleURL) else { return nil }
        return { try await NativeWindowScreenshot.capture($0) }
    }

    private static func provesNoSecureContent(_ state: CuaWindowState) -> Bool {
        guard let elements = state.elements, !elements.isEmpty, state.truncated != true else { return false }
        return elements.allSatisfy { row in
            guard let element = row.value, let role = element.role, !role.isEmpty else { return false }
            return !element.isSecure
        }
    }

    func execute(_ action: ComputerAction, sessionID: String) async throws -> StepResult {
        try Task.checkCancellation()
        _ = try await ensureSession(sessionID)
        if !action.requiresSnapshotToken, let target = sessionTargets[sessionID],
           NativeDocumentInput.supports(action.operation) {
            _ = try validateResolvedTarget(target, sessionID: sessionID)
            if let expected = action.expectedWindow {
                guard expected.processID == target.processID, Int64(expected.windowID) == target.windowID,
                      expected.bundleID.caseInsensitiveCompare(target.bundleID) == .orderedSame,
                      expected.connectionGeneration == target.connectionGeneration else { throw ScreenDriverError.targetMismatch }
            }
            if let message = try await NativeDocumentInput.perform(action.operation, target: target, sessionID: sessionID) {
                return StepResult(stepID: action.stepID, success: true, message: message)
            }
        }
        let state = try await refreshSessionTarget(sessionID)
        if let expected = action.expectedWindow {
            let target = state.target
            guard target.processID == expected.processID,
                  target.windowID == Int64(expected.windowID),
                  target.bundleID.lowercased() == expected.bundleID.lowercased() else {
                throw ScreenDriverError.targetMismatch
            }
        }
        if action.requiresSnapshotToken {
            guard let expected = action.expectedWindow,
                  expected.connectionGeneration == state.target.connectionGeneration,
                  let snapshot = state.snapshotID,
                  let id = action.operation.target?.id,
                  id.hasPrefix("\(snapshot):") else { throw ScreenDriverError.staleTarget }
        }
        let output = try await perform(action.operation, state: state, sessionID: sessionID, allowRetarget: !action.requiresSnapshotToken)
        return StepResult(
            stepID: action.stepID,
            success: true,
            message: output.text.isEmpty ? action.operation.defaultMessage : output.text
        )
    }

    func insertText(_ text: String, target hint: ScreenTargetHint, sessionID: String) async throws -> ScreenWindowTarget {
        guard !text.isEmpty else {
            throw ScreenDriverError.toolRejected("Text insertion requires non-empty text.")
        }
        let resolvedTarget = try await resolveTarget(hint, sessionID: sessionID, forInsertion: true)
        return try await insertText(text, resolvedTarget: resolvedTarget, sessionID: sessionID)
    }

    func insertText(_ text: String, resolvedTarget: ScreenWindowTarget, sessionID: String) async throws -> ScreenWindowTarget {
        guard !text.isEmpty else {
            throw ScreenDriverError.toolRejected("Text insertion requires non-empty text.")
        }
        try Task.checkCancellation()
        let generation = try validateResolvedTarget(resolvedTarget, sessionID: sessionID)
        if try await NativeDocumentInput.perform(.typeText(text: text, target: nil), target: resolvedTarget, sessionID: sessionID) == nil {
            var arguments = windowArguments(resolvedTarget, sessionID: sessionID)
            arguments.text = text
            let output = try await callTool("type_text", arguments, generation: generation)
            guard output.effectConfirmed else {
                throw ScreenDriverError.toolRejected("I couldn’t confirm the text went into the field.")
            }
        }
        let current: ScreenWindowTarget
        if let focused = focusedWindow(resolvedTarget.hint, generation: generation, sessionID: sessionID),
           focused == resolvedTarget {
            _ = try validateResolvedTarget(focused, sessionID: sessionID)
            current = focused
        } else {
            current = try await refreshResolvedTarget(resolvedTarget, sessionID: sessionID)
        }
        guard current == resolvedTarget else {
            throw ScreenDriverError.toolRejected("The target window changed before text insertion could be verified.")
        }
        sessionStates[sessionID] = CuaSessionState(
            generation: current.connectionGeneration,
            target: current,
            snapshotID: nil,
            elementLabels: [:]
        )
        sessionTargets[sessionID] = current
        return current
    }

    func shutdown() async {
        forgetSessions()
        sessionTargets.removeAll()
        await tearDown(terminate: true)
    }

    func retire() async throws {
        retired = true
        if let retirementTask {
            return try await retirementTask.value
        }
        let retirementTask = Task { try await self.finishRetirement() }
        self.retirementTask = retirementTask
        try await retirementTask.value
    }

    func reloadConfiguration() async {
        guard !retired else { return }
        await shutdown()
        configurationSource = .discover
    }

    static func embeddedEnvironment(configuration: CuaDriverConfiguration) -> [String: String] {
        var environment: [String: String] = [
            "CUA_DRIVER_EMBEDDED": "1",
            "CUA_DRIVER_HOST_BUNDLE_ID": configuration.hostBundleID,
            "CUA_DRIVER_PERMISSION_MODE": "bounded",
            "CUA_DRIVER_CAPABILITY_MANIFEST_FILE": configuration.capabilityManifestURL.path,
            "CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED": "1",
            "CUA_DRIVER_RS_UPDATE_CHECK": "0",
            "CUA_DRIVER_RS_TELEMETRY_ENABLED": "0",
            "CUA_DRIVER_WINDOW_CHANGE_TIMEOUT_MS": "200",
        ]
        let inherited = ProcessInfo.processInfo.environment
        for key in ["HOME", "TMPDIR", "LANG", "LC_ALL"] {
            if let value = inherited[key] {
                environment[key] = value
            }
        }
        return environment
    }

    private func resolvedConfiguration() -> CuaDriverConfiguration? {
        switch configurationSource {
        case .discover:
            let configuration = CuaDriverConfiguration.discoverWithInstalledApps()
            configurationSource = .resolved(configuration)
            return configuration
        case .resolved(let configuration):
            return configuration
        }
    }

    private func ensureSession(_ sessionID: String) async throws -> UInt64 {
        let generation = try await ensureStarted()
        try await startSession(sessionID, generation: generation)
        return generation
    }

    private func startSession(_ sessionID: String, generation: UInt64) async throws {
        if startedSessions[sessionID] == generation { return }
        var arguments = DriverArguments()
        arguments.session = sessionID
        _ = try await callTool("start_session", arguments, generation: generation)
        guard connection?.generation == generation else { throw ScreenDriverError.processExited }
        startedSessions[sessionID] = generation
    }

    private func ensureStarted() async throws -> UInt64 {
        try Task.checkCancellation()
        guard !retired else { throw ScreenDriverError.processExited }
        reapExitedProcesses()
        if let connection {
            if connection.process.isRunning {
                if let initialization = connection.initialization {
                    try await initialization.value
                }
                try Task.checkCancellation()
                return connection.generation
            }
            await failConnection(generation: connection.generation)
        }
        guard allowsRestart || nextConnectionGeneration == 0 else {
            throw ScreenDriverError.processExited
        }
        guard let configuration = resolvedConfiguration() else { throw ScreenDriverError.unavailable }

        let generation = nextConnectionGeneration
        nextConnectionGeneration += 1
        let process = Process()
        let inputPipe = Pipe()
        let outputPipe = Pipe()
        process.executableURL = configuration.executableURL
        process.arguments = ["mcp", "--direct", "--embedded", "--host-bundle-id", configuration.hostBundleID]
        process.environment = Self.embeddedEnvironment(configuration: configuration)
        process.standardInput = inputPipe
        process.standardOutput = outputPipe
        process.standardError = FileHandle.standardError
        let exitBell = exitBell
        process.terminationHandler = { _ in exitBell.ring() }
        do {
            try process.run()
        } catch {
            throw ScreenDriverError.unavailable
        }
        let pid = process.processIdentifier
        ownedProcesses[generation] = CuaOwnedProcess(process: process, processGroup: getpgid(pid) == pid ? pid : nil)

        let input = inputPipe.fileHandleForWriting
        let output = outputPipe.fileHandleForReading
        let rpc = JSONRPCConnection(readHandle: output, writeHandle: input, stampsVersion: true)
        let monitor = Task { [weak self] in
            for await event in await rpc.events {
                if case .closed = event { break }
            }
            guard !Task.isCancelled else { return }
            await self?.failConnection(generation: generation)
        }
        connection = CuaConnection(
            generation: generation,
            process: process,
            rpc: rpc,
            input: input,
            output: output,
            monitor: monitor,
            initialization: nil
        )
        let initialization = Task { [weak self] () throws -> Void in
            guard let self else { throw ScreenDriverError.processExited }
            do {
                await rpc.start()
                _ = try await self.send(rpc, generation: generation, method: "initialize", params: .object([
                    "protocolVersion": .string("2025-06-18"),
                    "capabilities": .object([:]),
                    "clientInfo": .object(["name": .string("Perry"), "version": .string("1.0")]),
                ]), timeout: Self.requestTimeout)
                try await rpc.notify("notifications/initialized")
                await self.markConnectionReady(generation: generation)
            } catch {
                await self.failConnection(generation: generation)
                throw error
            }
        }
        connection?.initialization = initialization
        try await initialization.value
        return generation
    }

    private func markConnectionReady(generation: UInt64) {
        guard connection?.generation == generation else { return }
        connection?.initialization = nil
    }

    private func callTool(
        _ tool: String,
        _ arguments: DriverArguments,
        generation: UInt64,
        timeout: Duration? = nil
    ) async throws -> CuaToolOutput {
        do {
            return try await invoke(tool, arguments, generation: generation, timeout: timeout)
        } catch ScreenDriverError.toolRejected(let detail)
            where allowsForegroundInput && arguments.deliveryMode == "background" && detail.contains("Background input refused") {
            var foreground = arguments
            foreground.deliveryMode = "foreground"
            return try await invoke(tool, foreground, generation: generation, timeout: timeout)
        }
    }

    private func invoke(
        _ tool: String,
        _ arguments: some Encodable,
        generation: UInt64,
        timeout: Duration?
    ) async throws -> CuaToolOutput {
        guard !retired, let connection, connection.generation == generation else {
            throw ScreenDriverError.processExited
        }
        PerfMark.markDynamic("cua.\(tool).begin")
        defer { PerfMark.markDynamic("cua.\(tool).end") }
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        let encoded = try JSONDecoder().decode(JSONValue.self, from: encoder.encode(arguments))
        let result = try await send(
            connection.rpc,
            generation: generation,
            method: "tools/call",
            params: .object(["name": .string(tool), "arguments": encoded]),
            timeout: timeout ?? Self.requestTimeout
        )
        let output = CuaToolOutput(result)
        if output.isError {
            throw ScreenDriverError.toolRejected(output.text)
        }
        return output
    }

    private func send(
        _ rpc: JSONRPCConnection,
        generation: UInt64,
        method: String,
        params: JSONValue,
        timeout: Duration
    ) async throws -> JSONValue {
        try Task.checkCancellation()
        do {
            return try await withThrowingTaskGroup(of: JSONValue.self) { group in
                group.addTask { try await rpc.request(method, params: params) }
                group.addTask {
                    try await Task.sleep(for: timeout)
                    throw ScreenDriverError.requestTimedOut
                }
                defer { group.cancelAll() }
                return try await group.next()!
            }
        } catch is CancellationError {
            throw CancellationError()
        } catch ScreenDriverError.requestTimedOut {
            await failConnection(generation: generation)
            throw ScreenDriverError.requestTimedOut
        } catch let error as JSONRPCError where error.code != -32098 {
            throw ScreenDriverError.protocolFailure(error.message)
        } catch {
            throw ScreenDriverError.processExited
        }
    }

    private func failConnection(generation: UInt64) async {
        guard connection?.generation == generation else { return }
        forgetSessions()
        await tearDown(terminate: true)
    }

    private func forgetSessions() {
        startedSessions.removeAll()
        sessionStates.removeAll()
    }

    private func tearDown(terminate: Bool) async {
        guard let connection else { return }
        self.connection = nil
        connection.monitor.cancel()
        connection.initialization?.cancel()
        await connection.rpc.close()
        connection.input.closeFile()
        connection.output.closeFile()
        if terminate, connection.process.isRunning {
            connection.process.terminate()
        }
    }

    private func finishRetirement() async throws {
        let started = ContinuousClock.now
        forgetSessions()
        sessionTargets.removeAll()
        await tearDown(terminate: false)
        for owned in ownedProcesses.values where !owned.hasExited {
            try owned.signal(SIGTERM)
        }
        if try await waitForTermination(until: started.advanced(by: .milliseconds(200))) {
            return
        }
        for owned in ownedProcesses.values where !owned.hasExited {
            try owned.signal(SIGKILL)
        }
        guard try await waitForTermination(until: started.advanced(by: .milliseconds(490))) else {
            throw ScreenDriverError.terminationUnconfirmed
        }
    }

    private func waitForTermination(until deadline: ContinuousClock.Instant) async throws -> Bool {
        while true {
            let seen = exitBell.count
            reapExitedProcesses()
            if ownedProcesses.isEmpty { return true }
            let remaining = ContinuousClock.now.duration(to: deadline)
            guard remaining > .zero else { return false }
            await exitBell.wait(after: seen, limit: min(remaining, .milliseconds(25)))
            try Task.checkCancellation()
        }
    }

    private func reapExitedProcesses() {
        ownedProcesses = ownedProcesses.filter { !$0.value.hasExited }
    }

    private func focusedWindow(_ hint: ScreenTargetHint, generation: UInt64, sessionID: String) -> ScreenWindowTarget? {
        Self.focusedWindowFacts(hint)?.target(generation: generation, sessionID: sessionID)
    }

    /// Reads the local window list and the app's focused window without a driver, so it can run while the driver starts.
    private nonisolated static func focusedWindowFacts(_ hint: ScreenTargetHint?) -> FocusedWindowFacts? {
        guard let hint, let pid = hint.processID, let bundle = hint.bundleID,
              NativeDocumentInput.enabled,
              let running = NSRunningApplication(processIdentifier: pid), running.bundleIdentifier == bundle,
              !running.isHidden, bundle != windowManagerBundleID,
              let rows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]]
        else { return nil }
        let owned = rows.enumerated().filter { $0.element[kCGWindowOwnerPID as String] as? pid_t == pid }
        guard !owned.contains(where: { $0.element[kCGWindowLayer as String] as? Int == 8 }) else { return nil }
        let candidates = owned.filter { item in
            guard item.element[kCGWindowLayer as String] as? Int == 0 else { return false }
            if let id = hint.windowID { return item.element[kCGWindowNumber as String] as? Int64 == id }
            return true
        }
        guard candidates.count == 1, let (index, row) = candidates.first,
              let id = row[kCGWindowNumber as String] as? Int64,
              let bounds = row[kCGWindowBounds as String] as? NSDictionary,
              let frame = CGRect(dictionaryRepresentation: bounds), !frame.isEmpty else { return nil }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.05)
        guard let window = AXQuery.element(app, kAXFocusedWindowAttribute), AXQuery.windowID(window) == id,
              let title = AXQuery.string(window, kAXTitleAttribute),
              hint.windowTitle == nil || hint.windowTitle == title,
              !running.isTerminated else { return nil }
        return FocusedWindowFacts(bundleID: bundle, processID: pid, windowID: id, title: title, frame: frame, zIndex: index)
    }

    private func listWindows(generation: UInt64, sessionID: String, pid: pid_t?) async throws -> [ScreenWindowTarget] {
        var arguments = DriverArguments()
        arguments.pid = pid
        arguments.onScreenOnly = false
        let output = try await callTool("list_windows", arguments, generation: generation, timeout: Self.readTimeout)
        guard let list = output.structure(CuaWindowList.self) else {
            throw ScreenDriverError.protocolFailure("list_windows returned no window list")
        }
        let windows = list.windows.compactMap(\.value)
        // PID queries include accessory layers. Only the global query can distinguish visible modal panels.
        if pid != nil, windows.contains(where: { $0.layer == 8 && $0.bounds.width >= 40 && $0.bounds.height >= 40 }) {
            return try await listWindows(generation: generation, sessionID: sessionID, pid: nil)
        }
        return windows.compactMap { window in
            guard window.kind != "window_sharing_indicator", (window.layer ?? 0) == 0 || window.layer == 8 else { return nil }
            let bundleID = window.bundleId ?? NSRunningApplication(processIdentifier: window.pid)?.bundleIdentifier
            guard let bundleID, !bundleID.isEmpty, bundleID != Self.windowManagerBundleID else { return nil }
            return ScreenWindowTarget(
                bundleID: bundleID,
                processID: window.pid,
                windowID: window.windowId,
                connectionGeneration: generation,
                sessionID: sessionID,
                title: window.title,
                x: window.bounds.x,
                y: window.bounds.y,
                width: window.bounds.width,
                height: window.bounds.height,
                zIndex: window.zIndex,
                isOnScreen: window.isOnScreen ?? true,
                isOnCurrentSpace: window.onCurrentSpace ?? true
            )
        }
    }

    private func selectTarget(from windows: [ScreenWindowTarget], hint: ScreenTargetHint?) -> ScreenWindowTarget? {
        guard let configuration = resolvedConfiguration() else { return nil }
        let scopedWindows = windows.filter { window in
            guard window.bundleID.caseInsensitiveCompare(configuration.hostBundleID) != .orderedSame else { return false }
            if let bundleID = hint?.bundleID,
               window.bundleID.caseInsensitiveCompare(bundleID) != .orderedSame {
                return false
            }
            guard let processID = hint?.processID else { return true }
            return processID == window.processID
        }
        if let windowID = hint?.windowID {
            return scopedWindows.first { $0.windowID == windowID }
        }
        let windowTitle = hint?.windowTitle?.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasTitle = !(windowTitle?.isEmpty ?? true)
        let usableWindows = hasTitle
            ? scopedWindows
            : scopedWindows.filter { $0.width > 80 && $0.height > 60 }
        let visibleWindows = usableWindows.filter { $0.isOnScreen && $0.isOnCurrentSpace }
        let candidates = visibleWindows.isEmpty ? usableWindows : visibleWindows
        if hasTitle {
            return candidates.first { $0.title.caseInsensitiveCompare(windowTitle ?? "") == .orderedSame }
        }
        return candidates.max { left, right in
            if let leftZ = left.zIndex, let rightZ = right.zIndex, leftZ != rightZ {
                return leftZ < rightZ
            }
            return left.width * left.height < right.width * right.height
        }
    }

    private func ensureTargetAllowed(_ target: ScreenWindowTarget) throws {
        let context = WindowContext(appBundleID: target.bundleID, title: target.title)
        guard !TrustGuard().isWindowBlocked(context) else {
            throw ScreenDriverError.protectedTarget
        }
    }

    private func validateResolvedTarget(_ target: ScreenWindowTarget, sessionID: String) throws -> UInt64 {
        guard target.sessionID == sessionID else {
            throw ScreenDriverError.targetSessionMismatch
        }
        let generation = target.connectionGeneration
        guard connection?.generation == generation, startedSessions[sessionID] == generation else {
            throw ScreenDriverError.processExited
        }
        try ensureTargetAllowed(target)
        return generation
    }

    private func liveWindow(matching target: ScreenWindowTarget, generation: UInt64, sessionID: String) async throws -> ScreenWindowTarget {
        let current = try await listWindows(generation: generation, sessionID: sessionID, pid: target.processID)
            .first { $0.processID == target.processID && $0.windowID == target.windowID }
        guard let current else {
            throw ScreenDriverError.targetNotFound
        }
        try ensureTargetAllowed(current)
        return current
    }

    private nonisolated static func readFocusedWindow(_ hint: ScreenTargetHint) async -> FocusedWindowFacts? {
        focusedWindowFacts(hint)
    }

    private func refreshResolvedTarget(_ target: ScreenWindowTarget, sessionID: String) async throws -> ScreenWindowTarget {
        let generation = try validateResolvedTarget(target, sessionID: sessionID)
        if NativeWindowScreenshot.enabled, target.isOnScreen, target.isOnCurrentSpace {
            let facts = await Self.readFocusedWindow(target.hint)
            try Task.checkCancellation()
            _ = try validateResolvedTarget(target, sessionID: sessionID)
            if facts?.proves(target) == true { return target }
        }
        return try await liveWindow(matching: target, generation: generation, sessionID: sessionID)
    }

    private func refreshSessionTarget(_ sessionID: String) async throws -> CuaSessionState {
        if let previous = sessionStates[sessionID], previous.generation == connection?.generation {
            let currentTarget = try await refreshResolvedTarget(previous.target, sessionID: sessionID)
            let refreshed = CuaSessionState(
                generation: previous.generation,
                target: currentTarget,
                snapshotID: previous.snapshotID,
                elementLabels: previous.elementLabels,
                elementInfo: previous.elementInfo
            )
            sessionStates[sessionID] = refreshed
            sessionTargets[sessionID] = currentTarget
            return refreshed
        }
        guard let boundTarget = sessionTargets[sessionID],
              let generation = connection?.generation,
              startedSessions[sessionID] == generation else {
            throw ScreenDriverError.targetNotFound
        }
        let currentTarget = try await liveWindow(matching: boundTarget, generation: generation, sessionID: sessionID)
        let state = CuaSessionState(generation: generation, target: currentTarget, snapshotID: nil, elementLabels: [:])
        sessionStates[sessionID] = state
        sessionTargets[sessionID] = currentTarget
        return state
    }

    private func windowArguments(_ target: ScreenWindowTarget, sessionID: String) -> DriverArguments {
        var arguments = DriverArguments()
        arguments.pid = target.processID
        arguments.windowId = target.windowID
        arguments.session = sessionID
        let foreground = allowsForegroundInput && Self.foregroundOnlyBundleIDs.contains(target.bundleID.lowercased())
        arguments.deliveryMode = foreground ? "foreground" : "background"
        return arguments
    }

    private func windowStateArguments(
        _ target: ScreenWindowTarget,
        sessionID: String,
        includeScreenshot: Bool,
        query: String? = nil
    ) -> DriverArguments {
        var arguments = DriverArguments()
        arguments.pid = target.processID
        arguments.windowId = target.windowID
        arguments.session = sessionID
        arguments.includeScreenshot = includeScreenshot
        arguments.query = query
        arguments.maxElements = 1000
        arguments.timeoutMs = 3000
        arguments.treeFormat = "elements"
        return arguments
    }

    private func perform(_ operation: ComputerAction.Operation, state: CuaSessionState, sessionID: String, allowRetarget: Bool) async throws -> CuaToolOutput {
        if case .steps(let operations) = operation {
            var steps: [RunStepsArguments.Step] = []
            for operation in operations {
                var call = try await request(for: operation, state: state, sessionID: sessionID)
                call.arguments.session = nil
                steps.append(RunStepsArguments.Step(tool: call.tool, args: call.arguments))
            }
            // A batch of distinct snapshot-bound field writes has no focus handoff between steps.
            let tokens = steps.compactMap { $0.tool == "set_value" ? $0.args.elementToken : nil }
            let directFields = tokens.count == steps.count && Set(tokens).count == steps.count
                && state.target.bundleID != "com.apple.finder"
                && state.snapshotID.map { id in
                    tokens.allSatisfy { token in
                        guard token.hasPrefix(id + ":"), let field = state.elementInfo[token] else { return false }
                        return field.role == "AXTextField" && field.subrole == nil && !field.isSecure
                    }
                } == true
            return try await invoke(
                "run_steps",
                RunStepsArguments(steps: steps, session: sessionID, foregroundFallback: allowsForegroundInput, delayMs: directFields ? 0 : 300),
                generation: state.generation,
                timeout: nil
            )
        }
        if let renamed = try await renamedInFinder(operation, state: state, sessionID: sessionID) {
            return renamed
        }
        let call = try await request(for: operation, state: state, sessionID: sessionID)
        do {
            return try await callTool(call.tool, call.arguments, generation: state.generation)
        } catch let error as ScreenDriverError where error.isStaleTarget {
            guard allowRetarget, operation.target?.hasFreshSelector == true else { throw error }
            let refreshed = try await request(for: operation, state: state, sessionID: sessionID, trustsSnapshotToken: false)
            return try await callTool(refreshed.tool, refreshed.arguments, generation: state.generation)
        }
    }

    private func renamedInFinder(
        _ operation: ComputerAction.Operation,
        state: CuaSessionState,
        sessionID: String
    ) async throws -> CuaToolOutput? {
        guard case .setValue(let value, let target) = operation,
              state.target.bundleID.lowercased() == "com.apple.finder",
              let token = try await elementToken(for: target, state: state, sessionID: sessionID, trustsSnapshotToken: true),
              let info = sessionStates[sessionID]?.elementInfo[token] ?? state.elementInfo[token],
              CuaFinderRename.isEditableNameField(info),
              let name = info.value, !name.isEmpty else { return nil }
        let window = state.target
        guard try await CuaFinderRename.rename(name, to: value, windowID: window.windowID, windowTitle: window.title) else { return nil }
        return CuaToolOutput(.object(["content": .array([]), "isError": .bool(false)]))
    }

    private func request(
        for operation: ComputerAction.Operation,
        state: CuaSessionState,
        sessionID: String,
        trustsSnapshotToken: Bool = true
    ) async throws -> DriverCall {
        func arguments(_ target: ComputerTarget?, pointer: Bool, requiresTarget: Bool = true) async throws -> DriverArguments {
            if pointer, let target {
                return try await pointerArguments(target, state: state, sessionID: sessionID, trustsSnapshotToken: trustsSnapshotToken)
            }
            return try await targetArguments(
                target, state: state, sessionID: sessionID,
                requiresTarget: requiresTarget && target != nil, trustsSnapshotToken: trustsSnapshotToken
            )
        }
        switch operation {
        case .click(let target):
            return DriverCall(tool: "click", arguments: try await arguments(target, pointer: true))
        case .rightClick(let target):
            return DriverCall(tool: "right_click", arguments: try await arguments(target, pointer: true))
        case .doubleClick(let target):
            return DriverCall(tool: "double_click", arguments: try await arguments(target, pointer: true))
        case .typeText(let text, let target):
            var call = DriverCall(tool: "type_text", arguments: try await arguments(target, pointer: true, requiresTarget: false))
            call.arguments.text = text
            return call
        case .setValue(let value, let target):
            guard let token = try await elementToken(for: target, state: state, sessionID: sessionID, trustsSnapshotToken: trustsSnapshotToken) else {
                throw ScreenDriverError.targetNotFound
            }
            if (sessionStates[sessionID]?.elementInfo[token] ?? state.elementInfo[token])?.isSecure == true {
                throw Self.secureFieldNeedsTheUser
            }
            var call = DriverCall(tool: "set_value", arguments: DriverArguments())
            call.arguments.session = sessionID
            call.arguments.elementToken = token
            call.arguments.value = value
            return call
        case .scroll(let direction, let amount, let by, let target):
            var call = DriverCall(tool: "scroll", arguments: try await arguments(target, pointer: false, requiresTarget: false))
            call.arguments.direction = direction.rawValue
            call.arguments.amount = amount
            call.arguments.by = by?.rawValue
            return call
        case .pressKey(let key, let modifiers, let target):
            var call = DriverCall(tool: "press_key", arguments: try await arguments(target, pointer: false, requiresTarget: false))
            call.arguments.key = key
            call.arguments.modifiers = modifiers
            return call
        case .hotkey(let keys, let target):
            var call = DriverCall(tool: "hotkey", arguments: try await arguments(target, pointer: false, requiresTarget: false))
            call.arguments.keys = keys
            return call
        case .drag(let from, let to, let durationMilliseconds, let steps):
            var call = DriverCall(tool: "drag", arguments: windowArguments(state.target, sessionID: sessionID))
            call.arguments.fromX = from.x
            call.arguments.fromY = from.y
            call.arguments.toX = to.x
            call.arguments.toY = to.y
            call.arguments.durationMs = durationMilliseconds
            call.arguments.steps = steps
            return call
        case .steps:
            throw ScreenDriverError.unsupportedAction
        }
    }

    private func targetArguments(
        _ target: ComputerTarget?,
        state: CuaSessionState,
        sessionID: String,
        requiresTarget: Bool,
        trustsSnapshotToken: Bool
    ) async throws -> DriverArguments {
        var arguments = windowArguments(state.target, sessionID: sessionID)
        if let token = try await elementToken(for: target, state: state, sessionID: sessionID, trustsSnapshotToken: trustsSnapshotToken) {
            arguments.elementToken = token
        } else if let point = target?.point {
            arguments.x = point.x
            arguments.y = point.y
        } else if requiresTarget {
            throw ScreenDriverError.targetNotFound
        }
        return arguments
    }

    private func pointerArguments(
        _ target: ComputerTarget,
        state: CuaSessionState,
        sessionID: String,
        trustsSnapshotToken: Bool
    ) async throws -> DriverArguments {
        do {
            return try await targetArguments(
                target, state: state, sessionID: sessionID, requiresTarget: true, trustsSnapshotToken: trustsSnapshotToken
            )
        } catch ScreenDriverError.targetNotFound where target.point != nil {
            return try await targetArguments(
                .point(target.point!), state: state, sessionID: sessionID, requiresTarget: true, trustsSnapshotToken: trustsSnapshotToken
            )
        }
    }

    private func elementToken(
        for target: ComputerTarget?,
        state: CuaSessionState,
        sessionID: String,
        trustsSnapshotToken: Bool
    ) async throws -> String? {
        guard let target, target.hasFreshSelector else { return nil }
        if trustsSnapshotToken, let id = target.id, let snapshotID = state.snapshotID, id.hasPrefix("\(snapshotID):") {
            return id
        }
        if let label = target.label, !label.isEmpty {
            return try await queryElementToken(label: label, state: state, sessionID: sessionID)
        }
        guard let id = target.id else { return nil }
        if let label = state.elementLabels[id] {
            return try await queryElementToken(label: label, state: state, sessionID: sessionID)
        }
        let token = id.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        guard token.hasPrefix("s") else {
            throw ScreenDriverError.targetNotFound
        }
        return token
    }

    private func queryElementToken(label targetLabel: String, state: CuaSessionState, sessionID: String) async throws -> String {
        let output = try await callTool(
            "get_window_state",
            windowStateArguments(state.target, sessionID: sessionID, includeScreenshot: false, query: targetLabel),
            generation: state.generation,
            timeout: Self.readTimeout
        )
        guard let window = output.structure(CuaWindowState.self),
              let token = window.uniqueTokenMatching(label: targetLabel) else {
            throw ScreenDriverError.targetNotFound
        }
        let current = sessionStates[sessionID]
        sessionStates[sessionID] = CuaSessionState(
            generation: state.generation,
            target: state.target,
            snapshotID: window.snapshotId ?? current?.snapshotID,
            elementLabels: (current?.elementLabels ?? [:]).merging(window.labels) { _, newer in newer },
            elementInfo: (current?.elementInfo ?? [:]).merging(window.info) { _, newer in newer }
        )
        return token
    }
}
