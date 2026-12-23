import AppKit
import Foundation
import XCTest
import PerryBrain
import PerryCore
import PerryGuide
import PerryRuntimes
@testable import Perry

@MainActor
final class BackgroundApprovalOutcomeTests: XCTestCase {
    private let denial = ToolHostError.approvalDenied(name: "files.write").localizedDescription

    func testDeniedApprovalStopsTheTaskAndNamesTheTool() {
        var tally = AgentRunTally()
        feed(&tally, id: "note", name: "fixture.note", result: "done")
        feed(&tally, id: "write", name: "files.write", result: denial, isError: true)

        XCTAssertEqual(
            tally.outcome(for: .completed),
            .blocked(reason: "Needs your OK to create a file. Run it again in front of you to approve it.")
        )
        XCTAssertEqual(tally.actions, ["fixture.note"])
    }

    func testLastFailedActionIsNotReportedAsFinished() {
        var tally = AgentRunTally()
        feed(&tally, id: "note", name: "fixture.note", result: "done")
        feed(&tally, id: "broken", name: "fixture.broken", result: "the fixture action failed", isError: true)

        XCTAssertEqual(
            tally.outcome(for: .completed),
            .failed(stepSummary: "fixture.broken", reason: "the fixture action failed")
        )
        XCTAssertEqual(tally.actions, ["fixture.note"])
    }

    private func feed(_ tally: inout AgentRunTally, id: String, name: String, result: String, isError: Bool = false) {
        let readOnly: (String) -> Bool = { $0 == "fixture.read" }
        tally.record(.toolCallStarted(ToolCall(id: id, name: name, arguments: .object([:]))), isReadOnly: readOnly)
        tally.record(.toolCallFinished(.text(id, result, isError: isError)), isReadOnly: readOnly)
    }
}

private final class QuietNotifier: AppNotificationClient, @unchecked Sendable {
    func configure(
        onApprove: @escaping @MainActor @Sendable (TaskID, String, UUID) -> Void,
        onDeny: @escaping @MainActor @Sendable (TaskID, UUID) -> Void,
        onOpen: @escaping @MainActor @Sendable () -> Void
    ) {}

    func requestAuthorization() async -> Bool { true }

    func deliver(_ notification: TaskNotification) async {}
}

@MainActor
final class HistorySaveRetryTests: XCTestCase {
    func testMutedRunWhoseHistorySaveFailsDoesNotCopyTheFailureToTheClipboard() async throws {
        restoreDefaultsAfterTest([PerryPreferences.$speechOutputEnabled.key])
        UserDefaults.standard.set(true, forKey: PerryPreferences.$speechOutputEnabled.key)
        let directory = try makeTemporaryDirectory()
        let transcripts = directory.appendingPathComponent("Transcripts", isDirectory: true)
        try FileManager.default.createDirectory(at: transcripts, withIntermediateDirectories: true)
        try Data("{ corrupt".utf8).write(to: transcripts.appendingPathComponent("index.json"))
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: transcripts.path)
        addTeardownBlock { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: transcripts.path) }
        let pasteboard = NSPasteboard(name: NSPasteboard.Name("perry.history-failure.\(UUID().uuidString)"))
        addTeardownBlock { pasteboard.releaseGlobally() }
        pasteboard.clearContents()
        pasteboard.setString("keep me", forType: .string)
        let controller = makeController(directory: directory, provider: AnswerProvider(failure: nil))
        controller.subsystems.voice.pasteboard = pasteboard
        controller.subsystems.voice.outputRoute = { (available: true, muted: true) }

        _ = try await controller.subsystems.foreground.debugRun(goal: "Read the fixture")

        XCTAssertEqual(pasteboard.string(forType: .string), "keep me")
    }

    private func makeController(directory: URL, provider: AnswerProvider) -> AppController {
        let inspector = RuntimeInventoryInspector(readDirectProvider: { nil }, commandLineProviders: [])
        let controller = AppController.testing(directory: directory, session: SessionController()) {
            $0.runtimeSetupLoader = { try await inspector.inspect() }
            $0.permissionSnapshotLoader = {
                PerryPermissionSnapshot(accessibility: true, screenRecording: .granted, microphone: .granted)
            }
            $0.screenHealthLoader = { ScreenDriverHealth(ready: true, summary: "Fixture screen control is ready.") }
            $0.screenContextLoader = { _, _ in
                (ScreenContext(frontAppBundleID: "fixture.app", frontWindowTitle: "Fixture window", screenshotReferenceID: "screen:fixture", screenshotCoordinateSpace: .windowPixels), nil)
            }
            $0.notifier = QuietNotifier()
        }
        controller.subsystems.foreground.agentCoordinator = AgentCoordinator(
            provider: { _ in provider },
            host: PerryToolHost(executors: []),
            threads: ThreadStore(directory: directory.appendingPathComponent("agent-threads")),
            consent: ToolConsentStore(directory: nil)
        )
        return controller
    }
}

private struct AnswerProvider: ModelProvider {
    let failure: String?
    let id: ProviderID = "fixture.answer"
    let displayName = "Fixture"
    let capabilities: ModelCapabilities = [.streaming]

    func warm() async {}

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { continuation in
            if let failure {
                continuation.finish(throwing: ExecutionError(message: failure))
                return
            }
            continuation.yield(.textDelta("The fixture answer."))
            continuation.yield(.done(.endTurn))
            continuation.finish()
        }
    }
}
