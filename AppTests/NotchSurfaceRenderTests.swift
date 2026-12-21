import AppKit
import SwiftUI
import XCTest
import PerryGuide
import PerryBrain
import PerryCore
import PerryOverlay
@testable import Perry

@MainActor
final class NotchSurfaceRenderTests: XCTestCase {
    func testTaskQuestionInsideNotch() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let controller = AppController.testing(directory: directory)
        let presentation = NotchPresentation.shared
        let previousOnPresent = presentation.onPresent
        presentation.onPresent = nil
        let asking = Task { try await presentation.askChoice(prompt: "Which version should I use?", choices: ["The latest draft with updated research notes", "The version shared with the team yesterday"]) }
        defer {
            asking.cancel()
            presentation.onPresent = previousOnPresent
            controller.subsystems.notchPresence.stop()
            try? FileManager.default.removeItem(at: directory)
        }
        for _ in 0..<100 where presentation.current == nil { await Task.yield() }
        let questionID = try XCTUnwrap(presentation.current?.id)
        try await render(openNotch(controller), name: "task-question-notch", size: NSSize(width: 592, height: 400))
        asking.cancel()
        do {
            try await asking.value
            XCTFail("Cancelling a question must cancel the pending task")
        } catch {
            XCTAssertTrue(error is CancellationError)
        }
        XCTAssertFalse(presentation.contains(questionID))
    }

    func testApprovalWindowFitsShortContentAndBoundsLongContent() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let controller = AppController.testing(directory: directory)
        let presentation = NotchPresentation.shared
        for entry in presentation.entries { presentation.remove(entry.id) }
        let id = UUID()
        defer {
            presentation.remove(id)
            controller.collapseNotch()
            controller.subsystems.notchPresence.stop()
            try? FileManager.default.removeItem(at: directory)
        }
        var shortHeight: CGFloat = 0
        var windowFrame: NSRect?
        for isLong in [false, true] {
            let detail = isLong ? Array(repeating: "Review this document before saving changes to the selected folder.", count: 45).joined(separator: "\n") : "Both files keep their contents; nothing else changes."
            let card = IntentCard(title: "Move two files into Archive", detail: detail, tier: .orange, targetSummary: "draft-a.txt, draft-b.txt → Archive")
            presentation.present(id: id, priority: .approval, content: IntentCardView(card: card) { _ in })
            controller.showPanel(activate: false)
            try await Task.sleep(for: .milliseconds(500))
            let window = try XCTUnwrap(NSApp.windows.first { $0.identifier?.rawValue == "perry.session" && $0.isVisible })
            let screen = try XCTUnwrap(window.screen)
            let visible = try XCTUnwrap(controller.sessionPanel.frame)
            XCTAssertEqual(window.frame, windowFrame ?? window.frame, "the window never resizes")
            windowFrame = window.frame
            XCTAssertTrue(window.frame.contains(visible))
            XCTAssertEqual(visible.maxY, screen.frame.maxY, accuracy: 1)
            if isLong {
                XCTAssertGreaterThan(visible.height, shortHeight)
                XCTAssertLessThanOrEqual(visible.height, NotchLayout.cap(screen: screen.frame.size).height)
            } else {
                shortHeight = visible.height
                XCTAssertLessThan(shortHeight, 320)
            }
            let host = try XCTUnwrap(window.contentView)
            let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            let output = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("build/notch-rebuild-evidence")
            try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
            try XCTUnwrap(bitmap.representation(using: .png, properties: [:])).write(to: output.appendingPathComponent(isLong ? "approval-long.png" : "approval-short.png"))
        }
    }

    func testAnswerFormattingPreservesBlockBoundariesAndInlineContent() {
        let source = "Intro **bold**.\n\n## Next steps\n- Review the outline.\n- Share questions.\n\n```swift\nlet value = 1\n```\n\n[Read more](https://example.com)"
        let answer = ConversationAnswer.format(source)
        let text = String(answer.characters)
        XCTAssertTrue(text.contains("Intro bold.\n\nNext steps\n• Review the outline.\n• Share questions."))
        XCTAssertTrue(text.contains("let value = 1"))
        XCTAssertTrue(answer.runs.contains { $0.link == URL(string: "https://example.com") })
        XCTAssertFalse(text.contains("##"))
        XCTAssertFalse(text.contains("```"))
    }

    func testAnswerSplitsFencedCodeIntoCopyableBlocks() {
        let parts = ConversationAnswer.parts("Run this:\n\n```sh\nfind . -size +100M\n```\n\nThen check.")
        XCTAssertEqual(parts.count, 3)
        XCTAssertEqual(parts[1], .code("find . -size +100M"))
        XCTAssertEqual(ConversationAnswer.parts("Streaming:\n```\nls -la").last, .code("ls -la"))
    }

    func testAnswerLinksOnlyOpenTheWeb() {
        let answer = ConversationAnswer.format("[Invoice](file:///etc/hosts) and [Docs](https://example.com) and [App](x-apple.systempreferences:com.apple.preference)")
        XCTAssertEqual(answer.runs.compactMap(\.link), [URL(string: "https://example.com")!])
        XCTAssertEqual(String(answer.characters), "Invoice and Docs and App")
    }

    func testFocusedNotchHugsItsContent() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let controller = AppController.testing(directory: directory)
        let presentation = NotchPresentation.shared
        for entry in presentation.entries { presentation.remove(entry.id) }
        let id = UUID()
        defer {
            presentation.remove(id)
            controller.subsystems.notchPresence.stop()
            try? FileManager.default.removeItem(at: directory)
        }
        presentation.present(id: id, priority: .approval, content: Rectangle().fill(Color(red: 1, green: 0, blue: 0)).frame(height: 100), reveal: false)
        presentation.showsInteraction = true
        let bitmap = try await render(openNotch(controller), name: "hug-100", size: NSSize(width: 696, height: 488), wait: 0.6)
        let scale = CGFloat(bitmap.pixelsHigh) / 488
        let screen = NotchGeometry.screenUnderPointer()
        let column = bitmap.pixelsWide / 2
        let rows = (0..<bitmap.pixelsHigh).map { bitmap.colorAt(x: column, y: $0)?.usingColorSpace(.sRGB) }
        let red = rows.indices.filter { rows[$0].map { $0.redComponent > 0.8 && $0.greenComponent < 0.3 && $0.blueComponent < 0.3 } ?? false }
        let shapeBottom = try XCTUnwrap(rows.indices.last { rows[$0].map { $0.alphaComponent > 0.9 } ?? false })
        XCTAssertEqual(CGFloat(red.count) / scale, 100, accuracy: 1, "content is clipped")
        XCTAssertEqual(CGFloat(shapeBottom - (red.last ?? 0)) / scale, NotchLayout.bottomInset, accuracy: 2, "slack under the content")
        XCTAssertEqual(CGFloat(shapeBottom + 1) / scale, NotchLayout.size(.focused(content: 100), cameraInset: max(24, screen?.safeAreaInsets.top ?? 0), screen: screen?.frame.size ?? .zero).height, accuracy: 2)
    }

    func testCloseRemovesContentThenShapeThenWindow() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let controller = AppController.testing(directory: directory)
        let presentation = NotchPresentation.shared
        for entry in presentation.entries { presentation.remove(entry.id) }
        defer {
            controller.subsystems.notchPresence.stop()
            try? FileManager.default.removeItem(at: directory)
        }
        let expansion = controller.sessionPanel.expansion
        let existing = Set(NSApp.windows.map(ObjectIdentifier.init))
        controller.showPanel(activate: false)
        try await Task.sleep(for: .milliseconds(600))
        let window = try XCTUnwrap(NSApp.windows.first { $0.identifier?.rawValue == "perry.session" && !existing.contains(ObjectIdentifier($0)) })
        XCTAssertTrue(expansion.open && expansion.contentShown)

        controller.hidePanel()
        XCTAssertFalse(controller.sessionPanel.isVisible)
        XCTAssertTrue(window.isVisible, "the window stays while the shape closes")
        try await Task.sleep(for: .milliseconds(1000))
        XCTAssertFalse(window.isVisible)
        XCTAssertFalse(expansion.open)
        XCTAssertEqual(controller.subsystems.notchPresence.surface, .resting)

        controller.showPanel(activate: false)
        try await Task.sleep(for: .milliseconds(600))
        controller.hidePanel()
        try await Task.sleep(for: .milliseconds(40))
        controller.showPanel(activate: false)
        try await Task.sleep(for: .milliseconds(1000))
        XCTAssertTrue(window.isVisible, "reopening during the close keeps the window")
        XCTAssertTrue(expansion.open && expansion.contentShown)
        controller.collapseNotch()
    }

    private func openNotch(_ controller: AppController) -> CompactConversationView {
        controller.sessionPanel.expansion.open = true
        controller.sessionPanel.expansion.contentShown = true
        return CompactConversationView(controller: controller)
    }

    @discardableResult
    private func render<Content: View>(_ content: Content, name: String, size: NSSize, wait: Double = 0.2, folder: String = "notch-rebuild-evidence") async throws -> NSBitmapImageRep {
        let destination = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("build").appendingPathComponent(folder)
        try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: true)
        let frame = NSRect(origin: .zero, size: size)
        let window = PerryPanel(frame: frame, canBecomeKey: true)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .darkAqua)
        let host = NSHostingView(rootView: content)
        host.sizingOptions = []
        window.contentView = host
        host.frame = frame
        window.orderFrontRegardless()
        defer { window.close() }
        try await Task.sleep(for: .seconds(wait))
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        try XCTUnwrap(bitmap.representation(using: .png, properties: [:])).write(to: destination.appendingPathComponent(name + ".png"))
        return bitmap
    }
}
