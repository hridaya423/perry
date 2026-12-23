import XCTest
import AppKit
import SwiftUI
import PerryCore
@testable import Perry

@MainActor
final class OnboardingDirectorTests: XCTestCase {
    private let granted = PerryPermissionSnapshot(accessibility: true, screenRecording: .granted, microphone: .granted)
    private let denied = PerryPermissionSnapshot(accessibility: false, screenRecording: .denied, microphone: .denied)

    private func suite() throws -> UserDefaults {
        let name = "perry.onboarding.tests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        addTeardownBlock { defaults.removePersistentDomain(forName: name) }
        return defaults
    }

    func testOldSavedBeatNamesRestartAtHello() throws {
        for old in ["greet", "firstTalk", "screenAccess", "brainChoice", "practice", "finale", "shortcuts", "apps", "nonsense"] {
            let defaults = try suite()
            defaults.set(old, forKey: "perry.onboarding.beat")
            let director = OnboardingDirector(defaults: defaults)
            director.start()
            XCTAssertEqual(director.beat, .hello, old)
            XCTAssertEqual(defaults.string(forKey: "perry.onboarding.beat"), "hello")
            director.stop()
        }
    }

    func testAccessNeverAsksForScreenRecording() async {
        var asked: [PrivacyPane] = []
        var effects = OnboardingDirector.Effects()
        effects.permissionProbe = { self.denied }
        effects.grant = { asked.append($0) }
        let director = OnboardingDirector(effects: effects)
        director.start()
        await director.grant(.accessibility)
        XCTAssertEqual(asked, [], "only the access beat asks")
        director.skip()
        director.skip()
        await director.grant(.accessibility)
        await director.grant(.microphone)
        XCTAssertEqual(asked, [.accessibility, .microphone])
        director.stop()
    }

    func testSkippingTheInterviewBeatStopsAnImportInProgress() async throws {
        let director = OnboardingDirector()
        director.start(resume: false)
        while director.beat != .interview { director.skip() }
        let importEnded = expectation(description: "Import task was released")
        var importWasCancelled = false
        let model = director.interviewModel {
            InterviewModel(name: "Ada", effects: .init(
                complete: { _ in "" },
                listensAfterSpeaking: false,
                importMemory: { _ in
                    try? await Task.sleep(for: .seconds(30))
                    importWasCancelled = Task.isCancelled
                    importEnded.fulfill()
                    return nil
                }
            ))
        }
        model.confirmPronunciation()
        model.answer(nil)
        model.chooseImport(.chatGPT)
        model.allowImport(true)
        model.facts.work = "Designer"
        XCTAssertEqual(model.step, .importing(.chatGPT))
        director.skip()
        XCTAssertEqual(model.step, .summary)
        await fulfillment(of: [importEnded], timeout: 2)
        XCTAssertTrue(importWasCancelled)
        XCTAssertEqual(model.step, .summary)
        director.stop()
    }
}
