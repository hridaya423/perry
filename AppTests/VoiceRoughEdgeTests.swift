import AppKit
import PerryCore
import PerryGuide
import PerryOverlay
import XCTest
@testable import Perry

@MainActor
final class VoiceRoughEdgeTests: XCTestCase {
    private var statuses: [String] = []
    private var wakeListening: [Bool] = []
    private var dispatched: [String?] = []
    private var controller: VoiceController!
    private var pasteboard: NSPasteboard!
    private var support: URL!

    override func setUpWithError() throws {
        try super.setUpWithError()
        restoreDefaultsAfterTest([PerryPreferences.$speechOutputEnabled.key])
        UserDefaults.standard.set(true, forKey: PerryPreferences.$speechOutputEnabled.key)
        support = try makeTemporaryDirectory()
        pasteboard = NSPasteboard(name: NSPasteboard.Name("perry.rough-edge-tests.\(UUID().uuidString)"))
        let directory = support!
        controller = VoiceController(
            overlayState: PerryCursorState(),
            workers: ScreenWorkerService(),
            notifier: RoughEdgeNotifier(),
            supportDirectory: { directory },
            hooks: VoiceController.Hooks(
                setStatus: { [weak self] in self?.statuses.append($0) },
                dispatch: { [weak self] text, _ in self?.dispatched.append(text) },
                wakeListeningChanged: { [weak self] in self?.wakeListening.append($0) }
            )
        )
        controller.pasteboard = pasteboard
        controller.outputRoute = { (available: true, muted: true) }
    }

    override func tearDown() {
        pasteboard.releaseGlobally()
        controller = nil
        super.tearDown()
    }

    private func seedClipboard() {
        pasteboard.clearContents()
        pasteboard.setString("keep me", forType: .string)
    }

    func testMutedAckLeavesTheClipboardAlone() {
        seedClipboard()

        controller.deliverVoiceReply("Typed it.")

        XCTAssertEqual(pasteboard.string(forType: .string), "keep me")
        XCTAssertTrue(statuses.contains("Audio output is muted."))
    }

    func testFailedInsertionKeepsTheTextOnTheClipboardAndInTheBackup() {
        seedClipboard()
        controller.dictationInsertsWithoutPrefix = true

        controller.handleTranscript("buy oat milk")

        XCTAssertEqual(pasteboard.string(forType: .string), "buy oat milk")
        XCTAssertTrue(dispatched.isEmpty)
        XCTAssertTrue(statuses.contains("I couldn’t type that, so I copied it. Paste it where you want it."))
        let backup = DictationBackupStore(
            directory: support.appendingPathComponent(DictationBackupStore.directoryName, isDirectory: true)
        )
        XCTAssertEqual(backup.entries().map(\.text), ["buy oat milk"])

        controller.requestDictationPermission = { false }
        controller.startDictationCapture = {}
        controller.beginDictation(insertsWithoutPrefix: true)
        controller.dictationTargetApplication = nil
        seedClipboard()
        controller.handleTranscript("bring a bag")
        controller.cancelInput()
        XCTAssertEqual(pasteboard.string(forType: .string), "keep me")
        XCTAssertEqual(Set(backup.entries().map(\.text)), ["buy oat milk", "bring a bag"])
    }

    func testUnconfirmedInsertionDoesNotClaimTheTextWasNotTyped() {
        seedClipboard()

        controller.keepUnsentDictation("buy oat milk", language: nil, mayHaveTyped: true)

        XCTAssertEqual(pasteboard.string(forType: .string), "buy oat milk")
        XCTAssertTrue(statuses.contains("I couldn’t confirm the text went in, so I copied it. Paste it if it’s missing."))
        XCTAssertFalse(statuses.contains { $0.contains("couldn’t type that") })
    }
}

private final class RoughEdgeNotifier: AppNotificationClient, @unchecked Sendable {
    func configure(
        onApprove: @escaping @MainActor @Sendable (TaskID, String, UUID) -> Void,
        onDeny: @escaping @MainActor @Sendable (TaskID, UUID) -> Void,
        onOpen: @escaping @MainActor @Sendable () -> Void
    ) {}

    func requestAuthorization() async -> Bool { true }

    func deliver(_ notification: TaskNotification) async {}
}
