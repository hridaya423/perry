import AppKit
import PerryBrain
import PerryCore
import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class PaperOnboardingTests: XCTestCase {
    func testPrefilledConversationShowsDraftWithoutSubmitting() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let controller = AppController.testing(directory: directory)
        let model = controller.subsystems.homeController.homeModel
        var submissions = 0
        model.onStartConversation = { _ in submissions += 1 }
        defer { controller.collapseNotch(); controller.subsystems.notchPresence.stop() }
        controller.presentPrompt(prefill: "Help me revise this request before running it.")
        let frame = NSRect(x: 0, y: 0, width: 480, height: 380)
        let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        defer { window.close(); controller.subsystems.talkSession.cancelClick() }
        let host = NSHostingView(rootView: CompactConversationView(controller: controller)
            .transaction { $0.disablesAnimations = true })
        window.contentView = host
        window.orderFrontRegardless()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(model.newConversationDraft, "Help me revise this request before running it.")
        XCTAssertEqual(model.composerMode, .ask)
        XCTAssertEqual(controller.subsystems.talkSession.clickState, .idle)
        XCTAssertEqual(submissions, 0)
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        let destination = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("build/paper-onboarding-evidence")
        try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: true)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            .write(to: destination.appendingPathComponent("prefilled-conversation.png"))
        for prompt in ["Review the first task draft", "Review the revised task draft"] {
            controller.presentPrompt(prefill: prompt, mode: .task)
            XCTAssertEqual(model.newConversationDraft, prompt)
            XCTAssertEqual(model.composerMode, .task)
            XCTAssertEqual(controller.subsystems.talkSession.clickState, .idle)
            XCTAssertEqual(submissions, 0)
        }
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        let taskBitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: taskBitmap)
        try XCTUnwrap(taskBitmap.representation(using: .png, properties: [:]))
            .write(to: destination.appendingPathComponent("prefilled-task.png"))
    }
}
