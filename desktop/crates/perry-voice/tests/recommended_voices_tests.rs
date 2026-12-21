use perry_platform::text_to_speech::Voice;
use perry_voice::tts::system::{VoiceQuality, is_natural, is_natural_voice, natural_voices, quality, recommended_speech_voices, speaking_voice};

fn voice(id: &str, name: &str, language: &str, premium: bool) -> Voice {
    Voice { id: id.into(), name: name.into(), language: language.into(), is_premium: premium }
}

fn installed() -> Vec<Voice> {
    vec![
        voice("com.apple.voice.compact.en-US.Samantha", "Samantha", "en-US", false),
        voice("com.apple.voice.premium.en-GB.Serena", "Serena", "en-GB", true),
        voice("com.apple.voice.premium.en-US.Ava", "Ava", "en-US", true),
        voice("com.apple.voice.premium.en-US.Ava2", "Ava", "en-US", true),
        voice("com.apple.siri.natural.Simone", "Simone", "en-US", true),
        voice("com.apple.voice.premium.fr-FR.Thomas", "Thomas", "fr-FR", true),
        voice("TTS_MS_EN-US_ZIRA_11.0", "Microsoft Zira", "en-US", false),
    ]
}

#[test]
fn test_only_premium_and_enhanced_non_siri_voices_count() {
    assert!(is_natural("com.apple.voice.premium.en-US.Ava", VoiceQuality::Premium));
    assert!(is_natural("com.apple.voice.enhanced.en-GB.Serena", VoiceQuality::Enhanced));
    assert!(!is_natural("com.apple.siri.natural.Simone", VoiceQuality::Enhanced));
    assert!(!is_natural("com.apple.voice.compact.en-US.Samantha", VoiceQuality::Default));
    assert!(!is_natural("com.apple.eloquence.en-US.Grandpa", VoiceQuality::Enhanced));
    assert!(!is_natural("com.apple.speech.synthesis.voice.Bubbles", VoiceQuality::Enhanced));
}

#[test]
fn test_recommendations_are_natural_voices_best_quality_first() {
    let voices = recommended_speech_voices(&installed(), "en", Some("US"), 50);
    assert!(!voices.is_empty());
    for voice in &voices {
        assert!(is_natural_voice(voice), "{}", voice.id);
        assert!(voice.language.starts_with("en"), "{}", voice.id);
    }
    let qualities: Vec<VoiceQuality> = voices.iter().map(quality).collect();
    let mut sorted = qualities.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(qualities, sorted);
    let names: std::collections::HashSet<&str> = voices.iter().map(|voice| voice.name.as_str()).collect();
    assert_eq!(names.len(), voices.len());
    assert_eq!(voices.first().map(|voice| voice.name.as_str()), Some("Ava"), "the user's region comes first");
}

#[test]
fn test_no_natural_voice_means_silent_not_compact() {
    let compact_only = vec![
        voice("com.apple.voice.compact.en-US.Samantha", "Samantha", "en-US", false),
        voice("TTS_MS_EN-US_ZIRA_11.0", "Microsoft Zira", "en-US", false),
    ];
    assert!(natural_voices(&compact_only).is_empty());
    assert_eq!(speaking_voice(&compact_only, None, "en", None), None, "stay silent rather than use a compact voice");
    let chosen = speaking_voice(&installed(), None, "en", None).expect("a natural voice");
    assert!(is_natural_voice(&chosen), "{}", chosen.id);
}
