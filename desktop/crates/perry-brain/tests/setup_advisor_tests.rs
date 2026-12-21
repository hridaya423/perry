use perry_brain::setup_advisor::{
    Hearing, SetupAdvisor, SetupBrain, SetupFacts, SetupPriority, SetupVoice, VoiceService,
};

fn facts(memory_gb: i64, mac_os_major: i64, configure: impl FnOnce(&mut SetupFacts)) -> SetupFacts {
    let mut facts = SetupFacts::new(memory_gb, mac_os_major);
    configure(&mut facts);
    facts
}

#[test]
fn test_machine_table() {
    let rows: Vec<(&str, SetupFacts, SetupBrain, SetupVoice, Hearing, bool)> = vec![
        (
            "recommended: 16 GB, signed in, no keys",
            facts(16, 27, |f| f.cloud_brain_ready = true),
            SetupBrain::Cloud,
            SetupVoice::InstallKokoro,
            Hearing::SpeechAnalyzer,
            true,
        ),
        (
            "best quality without a key asks for ElevenLabs",
            facts(16, 27, |f| {
                f.cloud_brain_ready = true;
                f.priority = SetupPriority::Quality;
            }),
            SetupBrain::Cloud,
            SetupVoice::GetKey(VoiceService::ElevenLabs),
            Hearing::SpeechAnalyzer,
            false,
        ),
        (
            "best quality with a key, no redaction",
            facts(16, 27, |f| {
                f.voice_keys = [VoiceService::Cartesia].into_iter().collect();
                f.cloud_brain_ready = true;
                f.priority = SetupPriority::Quality;
            }),
            SetupBrain::Cloud,
            SetupVoice::Cloud(VoiceService::Cartesia),
            Hearing::SpeechAnalyzer,
            false,
        ),
        (
            "recommended uses an existing voice key, ElevenLabs first",
            facts(16, 27, |f| {
                f.voice_keys = [VoiceService::OpenAi, VoiceService::ElevenLabs].into_iter().collect();
                f.cloud_brain_ready = true;
            }),
            SetupBrain::Cloud,
            SetupVoice::Cloud(VoiceService::ElevenLabs),
            Hearing::SpeechAnalyzer,
            true,
        ),
        (
            "private user keeps the voice local even with a key",
            facts(16, 27, |f| {
                f.voice_keys = [VoiceService::ElevenLabs].into_iter().collect();
                f.cloud_brain_ready = true;
                f.priority = SetupPriority::Privacy;
            }),
            SetupBrain::Cloud,
            SetupVoice::InstallKokoro,
            Hearing::SpeechAnalyzer,
            true,
        ),
        (
            "8 GB gets the guided Apple voice",
            facts(8, 15, |f| f.speech_analyzer_supports_locale = true),
            SetupBrain::Cloud,
            SetupVoice::GuidedPremium,
            Hearing::OnDevice,
            true,
        ),
        (
            "installed premium voice is used",
            facts(8, 26, |f| f.premium_system_voice = Some("Ava (Premium)".into())),
            SetupBrain::Cloud,
            SetupVoice::System("Ava (Premium)".into()),
            Hearing::SpeechAnalyzer,
            true,
        ),
        (
            "installed Kokoro beats a premium Apple voice",
            facts(32, 26, |f| {
                f.premium_system_voice = Some("Ava (Premium)".into());
                f.kokoro_installed = true;
            }),
            SetupBrain::Cloud,
            SetupVoice::Kokoro,
            Hearing::SpeechAnalyzer,
            true,
        ),
        (
            "capable local brain for a private user",
            facts(64, 27, |f| {
                f.cloud_brain_ready = true;
                f.local_brain_capable = true;
                f.priority = SetupPriority::Privacy;
            }),
            SetupBrain::Local,
            SetupVoice::InstallKokoro,
            Hearing::SpeechAnalyzer,
            false,
        ),
        (
            "capable local brain, not signed in",
            facts(64, 27, |f| f.local_brain_capable = true),
            SetupBrain::Local,
            SetupVoice::InstallKokoro,
            Hearing::SpeechAnalyzer,
            false,
        ),
        (
            "unsupported locale falls back to on-device recognizer",
            facts(16, 27, |f| f.speech_analyzer_supports_locale = false),
            SetupBrain::Cloud,
            SetupVoice::InstallKokoro,
            Hearing::OnDevice,
            true,
        ),
    ];
    for (name, facts, brain, voice, hearing, hides) in rows {
        let pick = SetupAdvisor::recommend(&facts);
        assert_eq!(pick.brain, brain, "{name}");
        assert_eq!(pick.voice, voice, "{name}");
        assert_eq!(pick.hearing, hearing, "{name}");
        assert_eq!(pick.hides_personal_details, hides, "{name}");
    }
}

#[test]
fn test_private_user_gets_a_local_brain_when_one_fits_this_mac() {
    let pick = SetupAdvisor::recommend(&facts(48, 27, |f| {
        f.cloud_brain_ready = true;
        f.local_model_fits = true;
        f.priority = SetupPriority::Privacy;
    }));
    assert_eq!(pick.brain, SetupBrain::Local);
    assert!(pick.brain_note.is_none());
    let recommended = SetupAdvisor::recommend(&facts(48, 27, |f| {
        f.cloud_brain_ready = true;
        f.local_model_fits = true;
    }));
    assert_eq!(recommended.brain, SetupBrain::Cloud);
}

#[test]
fn test_private_user_with_small_mac_gets_a_plain_note() {
    let pick = SetupAdvisor::recommend(&facts(16, 27, |f| f.priority = SetupPriority::Privacy));
    assert_eq!(pick.brain, SetupBrain::Cloud);
    assert!(pick.brain_note.is_some());
}
