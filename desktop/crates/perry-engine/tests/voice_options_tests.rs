use perry_brain::setup_advisor::VoiceService;
use perry_engine::settings::voice_options::{cloud_voices, kokoro_voices, system_voices};
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::text_to_speech::Voice;
use perry_voice::tts::neural::CloudVoiceOption;
use serde_json::Value;

fn voice(id: &str, name: &str, language: &str, is_premium: bool) -> Voice {
    Voice { id: id.into(), name: name.into(), language: language.into(), is_premium }
}

fn selected(rows: &[perry_contract::state::settings::VoiceOption]) -> Vec<&str> {
    rows.iter().filter(|row| row.selected).map(|row| row.id.as_str()).collect()
}

#[test]
fn test_kokoro_voices_select_the_default_until_one_is_chosen() {
    let defaults = MemoryDefaults::default();
    assert_eq!(selected(&kokoro_voices(&defaults)), ["af_heart"]);

    defaults.set_object("perry.speech.kokoroVoice", Value::String("bf_emma".into()));
    let rows = kokoro_voices(&defaults);
    assert_eq!(selected(&rows), ["bf_emma"]);
    assert_eq!(rows.len(), 5);

    defaults.set_object("perry.speech.kokoroVoice", Value::String("gone".into()));
    assert_eq!(selected(&kokoro_voices(&defaults)), Vec::<&str>::new());
}

#[test]
fn test_cloud_voices_select_the_services_default_until_one_is_chosen() {
    let defaults = MemoryDefaults::default();
    let listed = [
        CloudVoiceOption::new("21m00Tcm4TlvDq8ikWAM", "Rachel", Some("American")),
        CloudVoiceOption::new("other", "Other", None),
    ];
    let rows = cloud_voices(VoiceService::ElevenLabs, &listed, &defaults);
    assert_eq!(selected(&rows), ["21m00Tcm4TlvDq8ikWAM"]);
    assert_eq!(rows[0].detail.as_deref(), Some("American"));
    assert_eq!(rows[1].detail, None);

    defaults.set_object("perry.speech.cloudVoice.elevenLabs", Value::String("other".into()));
    assert_eq!(selected(&cloud_voices(VoiceService::ElevenLabs, &listed, &defaults)), ["other"]);
    assert_eq!(selected(&cloud_voices(VoiceService::OpenAi, &listed, &defaults)), Vec::<&str>::new());
}

#[test]
fn test_system_voices_list_natural_voices_of_the_language_best_first_and_mark_the_chosen_one() {
    let voices = [
        voice("zira.default", "Zira", "en-US", false),
        voice("ava.premium", "Ava", "en-US", true),
        voice("amelie.premium", "Amelie", "fr-CA", true),
        voice("serena.premium", "Serena", "en-GB", true),
        voice("siri.premium", "Siri", "en-US", true),
    ];

    let rows = system_voices(&voices, None, "en", Some("GB"));
    assert_eq!(rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["serena.premium", "ava.premium"]);
    assert!(rows.iter().all(|row| row.detail.as_deref() == Some("Premium")));
    assert_eq!(selected(&rows), ["serena.premium"], "no choice marks the voice Perry would speak with");

    let rows = system_voices(&voices, Some("ava.premium"), "en", Some("GB"));
    assert_eq!(selected(&rows), ["ava.premium"]);

    let rows = system_voices(&voices, Some(""), "en", Some("GB"));
    assert_eq!(selected(&rows), ["serena.premium"], "an empty choice counts as none");

    assert_eq!(system_voices(&[voice("zira.default", "Zira", "en-US", false)], None, "en", None), []);
}
