import AppKit
import PerryBrain
import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class InterviewModelTests: XCTestCase {
    private func model(complete: ((String) async throws -> String)? = nil, saved: @escaping (InterviewModel.Facts) -> Void = { _ in }) -> InterviewModel {
        InterviewModel(name: "Ada", effects: .init(complete: complete, save: saved, listensAfterSpeaking: false))
    }

    func testSkippingTheImportStopsTheAgentAndKeepsNothingItLaterReturns() async throws {
        var cancelled = false
        let interview = InterviewModel(name: "Ada", effects: .init(
            complete: { _ in #"{"facts": [{"text": "Designs for a fintech app", "kind": "profile", "subject": "work"}]}"# },
            listensAfterSpeaking: false,
            importMemory: { _ in
                do { try await Task.sleep(for: .seconds(30)) } catch { cancelled = true }
                return "- designs for a fintech app"
            }
        ))
        interview.confirmPronunciation()
        interview.answer(nil)
        interview.chooseImport(.chatGPT)
        interview.allowImport(true)
        try await Task.sleep(for: .milliseconds(50))
        interview.cancelImport()
        XCTAssertEqual(interview.step, .done)
        for _ in 0..<100 where !cancelled { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(cancelled)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(interview.notes.isEmpty)
        XCTAssertEqual(interview.step, .done)
    }

    func testSayingNoToOpeningMemoryOpensNothing() {
        var asked: [InterviewModel.MemoryService] = []
        let interview = InterviewModel(name: "Ada", effects: .init(complete: { _ in "" }, listensAfterSpeaking: false,
                                                                   importMemory: { asked.append($0); return nil }))
        interview.confirmPronunciation()
        interview.answer(nil)
        interview.chooseImport(.claude)
        interview.allowImport(InterviewModel.heardYes("no, not now") ?? true)
        XCTAssertEqual(interview.step, .done)
        XCTAssertEqual(asked, [])
    }

    func testCancellingSavesNothing() {
        var saves = 0
        let interview = model(complete: { _ in "" }, saved: { _ in saves += 1 })
        interview.confirmPronunciation()
        interview.answer("Founder")
        interview.cancel()
        XCTAssertEqual(interview.step, .done)
        interview.confirmSummary()
        XCTAssertEqual(saves, 0)
    }

    func testConfirmingWritesThePinnedProfileAndTurnsMemoryOn() async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let controller = AppController.testing(directory: directory)
        defer { controller.subsystems.notchPresence.stop() }
        let before = await controller.currentMemoryConfiguration()
        XCTAssertFalse(before.enabled)
        await controller.saveInterview(.init(name: "Ada", work: "Designer", apps: "Figma, Notion", goal: "", spoken: "Ay-da", style: "Short and direct"))
        let files = try XCTUnwrap(controller.memoryFiles)
        XCTAssertEqual(files.profileField("Name"), "Ada")
        XCTAssertEqual(files.profileField("Work"), "Designer")
        XCTAssertEqual(files.profileField("Apps"), "Figma, Notion")
        XCTAssertNil(files.profileField("Learning goal"))
        XCTAssertEqual(files.profileField("Answer style"), "Short and direct")
        XCTAssertEqual(PronunciationStore(directory: directory).entries().map(\.spoken), ["Ay-da"])
        let after = await controller.currentMemoryConfiguration()
        XCTAssertTrue(after.enabled)
    }
}
