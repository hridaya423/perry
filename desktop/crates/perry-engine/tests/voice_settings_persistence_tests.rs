use perry_core::voice_configuration::SpeechPreferences;
use perry_engine::preferences;
use perry_engine::voice::speech_output::{current_speech_preferences, save_speech_preferences};
use perry_platform::defaults::{Defaults, MemoryDefaults};

#[test]
fn test_speech_settings_round_trip_and_clear_voice_selection() {
    let defaults = MemoryDefaults::default();

    save_speech_preferences(&SpeechPreferences::new(false, 1.25, Some("voice.fixture".into())), &defaults);
    assert_eq!(
        current_speech_preferences(&defaults),
        SpeechPreferences::new(false, 1.25, Some("voice.fixture".into()))
    );

    save_speech_preferences(&SpeechPreferences::new(true, 0.75, None), &defaults);
    assert_eq!(current_speech_preferences(&defaults), SpeechPreferences::new(true, 0.75, None));
    assert_eq!(defaults.object(preferences::SPEECH_VOICE_IDENTIFIER.key), None);
}

#[test]
fn test_speech_settings_use_product_defaults_when_unset() {
    let defaults = MemoryDefaults::default();

    assert_eq!(current_speech_preferences(&defaults), SpeechPreferences::default());
}
