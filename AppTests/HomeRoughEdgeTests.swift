import AppKit
import Combine
import SwiftUI
import XCTest
import PerryBrain
@testable import Perry

@MainActor
final class HomeRoughEdgeTests: XCTestCase {
    func testScrollKeepsEveryOffsetButOnlyPublishesChangesToFollowing() {
        let model = HomeModel()
        let id = UUID()
        var changes = 0
        let observation = model.objectWillChange.sink { changes += 1 }
        defer { observation.cancel() }
        for offset in 1...12 {
            model.recordScroll(.init(offset: CGFloat(offset), followsLatest: false), in: id)
        }
        XCTAssertEqual(changes, 1)
        XCTAssertEqual(model.conversationPositions[id]?.offset, 12)
        model.recordScroll(.init(offset: 250, followsLatest: true), in: id)
        XCTAssertEqual(changes, 2)
        XCTAssertEqual(model.conversationPositions[id]?.followsLatest, true)
    }

    func testSearchIncludesRepliesAndRefreshesAfterAnEdit() {
        let model = HomeModel()
        var notes = PerryThread(title: "Notes", turns: [.init(question: "Where?", answer: "Café")])
        model.threads = [notes, PerryThread(title: "Unrelated")]
        model.search = "  cafe "
        XCTAssertEqual(model.filteredThreads.map(\.id), [notes.id])
        notes.turns = []
        model.threads[0] = notes
        XCTAssertTrue(model.filteredThreads.isEmpty)
        model.search = "NOTES"
        XCTAssertEqual(model.filteredThreads.map(\.id), [notes.id])
        model.search = ""
        XCTAssertEqual(model.filteredThreads.count, 2)
    }

    func testWindowSearchMatchesTitleOrApp() {
        let row = CompactTargetChooser.Choice(target: .init(windowTitle: "Draft"), title: "Draft", app: "TextEdit")
        XCTAssertTrue(row.matches("draft"))
        XCTAssertTrue(row.matches("textedit"))
        XCTAssertFalse(row.matches("Pages"))
    }

    func testFirstConversationOffersOneEditableExamplePerMode() {
        let model = HomeModel()
        let examples = HomeModel.ComposerMode.allCases.compactMap { mode in
            model.composerMode = mode
            return model.starter
        }
        XCTAssertEqual(Set(examples).count, 4)
        model.updateNewDraft("Keep this")
        XCTAssertNil(model.starter)
        model.updateNewDraft("")
        model.threads = [PerryThread(title: "Notes")]
        XCTAssertNil(model.starter)
    }

    func testAnswerActionsMatchContent() {
        XCTAssertEqual(ConversationAnswer.followUp(for: "- One\n- Two").label, "Make checklist")
        XCTAssertEqual(ConversationAnswer.followUp(for: "Intro\n1. Start here").label, "Make checklist")
        XCTAssertEqual(ConversationAnswer.followUp(for: "```swift\nlet n = 1\n```").label, "Explain code")
        XCTAssertEqual(ConversationAnswer.followUp(for: String(repeating: "a", count: 450)).label, "Shorten")
        XCTAssertEqual(ConversationAnswer.followUp(for: "A short idea.").label, "Show example")
    }

    func testComposerNewlineAndConversationSearchLeaveSendingToReturn() async throws {
        _ = NSApplication.shared
        let model = HomeModel()
        let second = PerryThread(title: "Launch notes")
        model.threads = [PerryThread(title: "Launch plan"), second]
        var sent: [String] = []
        model.onStartConversation = { sent.append($0) }
        let panel = PerryPanel(frame: NSRect(x: -2400, y: 0, width: 744, height: 496), level: .normal, canBecomeKey: true)
        panel.isReleasedWhenClosed = false
        panel.contentView = NSHostingView(rootView: NotchWorkspaceView(model: model))
        panel.makeKeyAndOrderFront(nil)
        defer { panel.close() }
        let ready = await pollUntil { panel.isKeyWindow && panel.firstResponder is NSTextView }
        guard ready else { return XCTFail("The composer never took keyboard focus") }

        func key(_ code: UInt16, _ characters: String, _ modifiers: NSEvent.ModifierFlags = []) async throws {
            let event = try XCTUnwrap(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: panel.windowNumber, context: nil, characters: characters, charactersIgnoringModifiers: characters,
                isARepeat: false, keyCode: code
            ))
            if modifiers.contains(.command) {
                XCTAssertTrue(panel.performKeyEquivalent(with: event))
            } else {
                NSApp.sendEvent(event)
            }
            await Task.yield()
        }
        try await key(0, "a")
        try await key(36, "\r", .shift)
        let inserted = await pollUntil { model.newConversationDraft == "a\n" }
        XCTAssertTrue(inserted)
        XCTAssertTrue(sent.isEmpty)
        try await key(11, "b")
        try await key(36, "\r")
        XCTAssertEqual(sent, ["a\nb"])

        try await key(3, "f", .command)
        let searching = await pollUntil { (panel.firstResponder as? NSTextView)?.string == "" }
        XCTAssertTrue(searching)
        try await key(37, "l")
        XCTAssertEqual(model.search, "l")
        try await key(125, "\u{f701}", .function)
        try await key(125, "\u{f701}", .function)
        try await key(36, "\r")
        let opened = await pollUntil { model.sidebarSelection == .thread(second.id) }
        XCTAssertTrue(opened)
        XCTAssertEqual(sent, ["a\nb"])
    }

    func testStorageErrorShowsOnAThreadPage() async throws {
        let thread = PerryThread(title: "Rename the report")
        let model = HomeModel()
        model.threads = [thread]
        model.sidebarSelection = .thread(thread.id)
        let clean = try await render(NotchWorkspaceView(model: model), name: "storage-error-thread-clean")
        model.storageError = "Couldn’t save your draft. Keep Perry open and try again."
        let failing = try await render(NotchWorkspaceView(model: model), name: "storage-error-thread-failing")
        var differing = 0
        for y in 0..<48 {
            for x in stride(from: 200, to: clean.pixelsWide, by: 2) where clean.colorAt(x: x, y: y) != failing.colorAt(x: x, y: y) {
                differing += 1
            }
        }
        XCTAssertGreaterThan(differing, 50, "The thread page drew no storage error strip")
    }

    func testRefusedDoStartKeepsTheDraftAndMode() throws {
        let session = SessionController()
        let controller = AppController.testing(directory: try directory(), session: session)
        try session.wake()
        try session.startAsk(AskSessionState(id: UUID(), startedAt: Date(), question: "What is on screen?"))
        let model = controller.subsystems.homeController.homeModel
        model.composerMode = .task
        model.updateNewDraft("tidy my desktop")
        model.onStartConversation?("tidy my desktop")
        XCTAssertEqual(model.composerMode, .task)
        XCTAssertEqual(model.newConversationDraft, "tidy my desktop")
        XCTAssertNotNil(model.composerNotice)
        XCTAssertTrue(model.pendingQuestions.isEmpty)
        model.updateNewDraft("tidy my desktop now")
        XCTAssertNil(model.composerNotice)
    }

    func testRefusedGuideStartKeepsTheDraftAndMode() throws {
        let session = SessionController()
        let controller = AppController.testing(directory: try directory(), session: session)
        try session.wake()
        try session.startAsk(AskSessionState(id: UUID(), startedAt: Date(), question: "What is on screen?"))
        let model = controller.subsystems.homeController.homeModel
        model.composerMode = .guide
        model.updateNewDraft("show me how to export")
        model.onStartConversation?("show me how to export")
        XCTAssertEqual(model.composerMode, .guide)
        XCTAssertEqual(model.newConversationDraft, "show me how to export")
        XCTAssertNotNil(model.composerNotice)
    }

    func testSecondConversationStartsWhileTheFirstAnswerStreams() async throws {
        let home = HomeController()
        home.threadStore = ThreadStore(directory: try directory())
        var started: [String] = []
        var gates: [CheckedContinuation<Void, Never>] = []
        home.answerProvider = { input, _, _ in
            started.append(input.request.text)
            await withCheckedContinuation { gates.append($0) }
            return .completed
        }
        home.homeModel.updateNewDraft("first question")
        home.homeModel.onStartConversation?("first question")
        XCTAssertTrue(home.homeModel.isCreatingConversation)
        let released = await pollUntil { !home.homeModel.isCreatingConversation }
        XCTAssertTrue(released)
        home.homeModel.updateNewDraft("second question")
        home.homeModel.onStartConversation?("second question")
        let both = await pollUntil { started.count == 2 }
        XCTAssertTrue(both, "Second conversation never started: \(started)")
        gates.forEach { $0.resume() }
        await home.joinAll()
    }

    func testDialogReturnConfirmsOnlyWhenTheDialogOptsIn() {
        let confirm = NotchDialogView(
            title: "Do this as a task?", message: nil, cancelTitle: "Keep asking",
            actions: [NotchDialog.Action("Start task") {}], onCancel: {}, confirmsOnReturn: true)
        XCTAssertEqual(confirm.defaultAction?.title, "Start task")
        let undo = NotchDialogView(
            title: "Undo my changes?", message: nil, cancelTitle: "Cancel",
            actions: [NotchDialog.Action("Undo 2 changes") {}], onCancel: {})
        XCTAssertNil(undo.defaultAction)
        let destructive = NotchDialogView(
            title: "Erase?", message: nil, cancelTitle: "Cancel",
            actions: [NotchDialog.Action("Erase", role: .destructive) {}], onCancel: {})
        XCTAssertNil(destructive.defaultAction)
        let acknowledgement = NotchDialogView(
            title: "Saved", message: nil, cancelTitle: "OK", actions: [], onCancel: {})
        XCTAssertNil(acknowledgement.defaultAction)
    }

    func testToggleOffKeepsHoverAndClickZones() {
        let previous = PerryPreferences.notchStatusEnabled
        PerryPreferences.notchStatusEnabled = false
        defer { PerryPreferences.notchStatusEnabled = previous }
        let presence = NotchPresence(home: HomeController())
        XCTAssertNotNil(presence.currentZones())
        presence.suspend()
        XCTAssertNil(presence.currentZones())
    }

    private func render<Content: View>(_ content: Content, name: String) async throws -> NSBitmapImageRep {
        let size = NSSize(width: 592, height: 492)
        let destination = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("build/notch-rebuild-evidence")
        try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: true)
        let frame = NSRect(origin: .zero, size: size)
        let window = PerryPanel(frame: frame, canBecomeKey: true)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .darkAqua)
        let host = NSHostingView(rootView: content.environment(\.colorScheme, .dark))
        host.sizingOptions = []
        window.contentView = host
        host.frame = frame
        window.orderFrontRegardless()
        defer { window.close() }
        try await Task.sleep(for: .seconds(0.4))
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:])).write(to: destination.appendingPathComponent(name + ".png"))
        return bitmap
    }
}
