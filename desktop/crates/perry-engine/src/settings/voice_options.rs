//! `VoiceSettingsPage.engineRows`: the voices listed for the current speech engine.

use perry_brain::setup_advisor::VoiceService;
use perry_contract::state::settings::VoiceOption;
use perry_platform::defaults::Defaults;
use perry_platform::text_to_speech::Voice;
use perry_voice::tts::kokoro;
use perry_voice::tts::neural::{self, CloudVoiceOption};
use perry_voice::tts::system::{VoiceQuality, quality, recommended_speech_voices, speaking_voice};
use serde_json::Value;

pub const SYSTEM_VOICE_LIMIT: usize = 6;

fn stored(defaults: &dyn Defaults, key: &str) -> Option<String> {
    match defaults.object(key) {
        Some(Value::String(value)) => Some(value),
        _ => None,
    }
}

fn rows(voices: &[CloudVoiceOption], selected: &str) -> Vec<VoiceOption> {
    voices
        .iter()
        .map(|voice| VoiceOption {
            id: voice.id.clone(),
            name: voice.name.clone(),
            detail: voice.detail.clone(),
            selected: voice.id == selected,
        })
        .collect()
}

pub fn kokoro_voices(defaults: &dyn Defaults) -> Vec<VoiceOption> {
    let selected = stored(defaults, kokoro::VOICE_PREFERENCE_KEY).unwrap_or_else(|| kokoro::DEFAULT_VOICE.into());
    rows(&kokoro::voices(), &selected)
}

pub fn cloud_voices(service: VoiceService, voices: &[CloudVoiceOption], defaults: &dyn Defaults) -> Vec<VoiceOption> {
    let selected =
        stored(defaults, &neural::voice_preference_key(service)).unwrap_or_else(|| neural::default_voice(service).id);
    rows(voices, &selected)
}

pub fn system_voices(voices: &[Voice], chosen: Option<&str>, language: &str, region: Option<&str>) -> Vec<VoiceOption> {
    let selected = chosen
        .filter(|identifier| !identifier.is_empty())
        .map(str::to_owned)
        .or_else(|| speaking_voice(voices, None, "en", region).map(|voice| voice.id));
    recommended_speech_voices(voices, language, region, SYSTEM_VOICE_LIMIT)
        .into_iter()
        .map(|voice| VoiceOption {
            selected: selected.as_deref() == Some(voice.id.as_str()),
            detail: Some(if quality(&voice) == VoiceQuality::Premium { "Premium" } else { "Enhanced" }.into()),
            id: voice.id,
            name: voice.name,
        })
        .collect()
}
