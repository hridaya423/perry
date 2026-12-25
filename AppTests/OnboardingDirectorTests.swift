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

    func testSettingsOpensWithoutWaitingForPerryToFinishSpeaking() async {
        var effects = OnboardingDirector.Effects()
        effects.permissionProbe = { self.denied }
        effects.say = { _ in while !Task.isCancelled { try? await Task.sleep(for: .seconds(1)) } }
        let settled = expectation(description: "Settings opened")
        effects.grant = { _ in settled.fulfill() }
        let director = OnboardingDirector(effects: effects)
        director.start()
        director.skip()
        director.skip()
        let asking = Task { await director.grant(.screenRecording) }
        await fulfillment(of: [settled], timeout: 1)
        asking.cancel()
        director.stop()
    }

    func testSetupLeftAtTheOldLastStepsComesBackAtTheNewOne() throws {
        for old in ["interview", "firstGoal"] {
            let defaults = try suite()
            defaults.set(old, forKey: "perry.onboarding.beat")
            let director = OnboardingDirector(defaults: defaults)
            director.start()
            XCTAssertEqual(director.beat, .firstRequest, old)
            director.stop()
        }
    }
}
