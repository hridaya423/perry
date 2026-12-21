import XCTest
import PerryBrain
import PerryCore
@testable import Perry

@MainActor
final class VoiceSettingsPersistenceTests: XCTestCase {
    func testVoiceConnectionErrorsExplainHowToRecover() {
        let service = VoiceService.elevenLabs
        XCTAssertEqual(service.voiceErrorMessage(URLError(.notConnectedToInternet)), "Check your internet connection and try again.")
        XCTAssertTrue(service.voiceErrorMessage(URLError(.timedOut)).contains(service.name))
        let rejected = NeuralSpeechError(message: "The provider did not accept that key.")
        XCTAssertEqual(service.voiceErrorMessage(rejected), rejected.message)
    }

    func testVoiceSelectionsUseExistingKeysAndStaySeparate() {
        let local = PerryPreferences.$kokoroVoice
        let first = PerryPreferences.cloudVoice(for: .elevenLabs)
        let second = PerryPreferences.cloudVoice(for: .openAI)
        restoreDefaultsAfterTest([local.key, first.key, second.key])
        UserDefaults.standard.set("bf_emma", forKey: "perry.speech.kokoroVoice")
        UserDefaults.standard.set("narrator", forKey: "perry.speech.cloudVoice.elevenLabs")
        XCTAssertEqual(PerryPreferences.kokoroVoice, "bf_emma")
        XCTAssertEqual(first.wrappedValue, "narrator")
        XCTAssertNil(second.wrappedValue)
        second.wrappedValue = "cedar"
        first.reset()
        XCTAssertEqual(UserDefaults.standard.string(forKey: "perry.speech.cloudVoice.openAI"), "cedar")
        XCTAssertNil(first.wrappedValue)
        XCTAssertEqual(local.wrappedValue, "bf_emma")
    }

    func testSpeechSettingsRoundTripAndClearVoiceSelection() throws {
        let suiteName = "VoiceSettingsPersistenceTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        VoiceController.saveSpeechPreferences(
            SpeechPreferences(
                outputEnabled: false,
                rateMultiplier: 1.25,
                voiceIdentifier: "voice.fixture"
            ),
            defaults: defaults
        )
        XCTAssertEqual(
            VoiceController.currentSpeechPreferences(defaults: defaults),
            SpeechPreferences(
                outputEnabled: false,
                rateMultiplier: 1.25,
                voiceIdentifier: "voice.fixture"
            )
        )

        VoiceController.saveSpeechPreferences(
            SpeechPreferences(outputEnabled: true, rateMultiplier: 0.75),
            defaults: defaults
        )
        XCTAssertEqual(
            VoiceController.currentSpeechPreferences(defaults: defaults),
            SpeechPreferences(outputEnabled: true, rateMultiplier: 0.75)
        )
        XCTAssertNil(defaults.object(forKey: PerryPreferences.$speechVoiceIdentifier.key))
    }

    func testSpeechSettingsUseProductDefaultsWhenUnset() throws {
        let suiteName = "VoiceSettingsPersistenceTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        XCTAssertEqual(
            VoiceController.currentSpeechPreferences(defaults: defaults),
            .default
        )
    }
}
