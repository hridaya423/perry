mod voice_support;

use std::sync::Arc;

use perry_brain::setup_advisor::VoiceService;
use perry_core::keychain_store::KeychainStore;
use perry_voice::tts::neural::{
    self, CloudVoice, NeuralVoice, parse_voices, preferred_voice, provider_for_key, speech_request,
};
use voice_support::{FlakySecretStore, run_local, serve_once};

#[test]
fn test_key_shapes_map_to_providers() {
    assert_eq!(provider_for_key(&format!("sk_{}", "a1".repeat(24))), Some(VoiceService::ElevenLabs));
    assert_eq!(provider_for_key(&format!("sk_car_{}", "Ab3".repeat(8))), Some(VoiceService::Cartesia));
    assert_eq!(provider_for_key(&format!("sk-proj-{}", "xY9_".repeat(10))), Some(VoiceService::OpenAi));
    assert_eq!(provider_for_key("hello there"), None);
    assert_eq!(provider_for_key("sk_short"), None);
}

#[test]
fn test_removing_a_key_the_keychain_will_not_delete_throws_and_leaves_the_key_in_place() {
    let backend = Arc::new(FlakySecretStore::default());
    let keychain = KeychainStore::new("dev.perry.keys", backend.clone());
    keychain.save("sk-proj-key", &neural::key_account(VoiceService::OpenAi)).unwrap();
    backend.refuse(false, true);

    assert!(neural::remove_stored_key(VoiceService::OpenAi, &keychain).is_err());
    assert_eq!(backend.accounts_all(), [neural::key_account(VoiceService::OpenAi)]);

    backend.refuse(false, false);
    neural::remove_stored_key(VoiceService::OpenAi, &keychain).unwrap();
    assert!(backend.accounts_all().is_empty());
}

#[test]
fn test_requests_ask_for_raw_pcm_at24k_hz() {
    let eleven = speech_request(VoiceService::ElevenLabs, "Hi.", "v1", "k", Some("Before."), 1.0);
    assert_eq!(eleven.url, "https://api.elevenlabs.io/v1/text-to-speech/v1/stream?output_format=pcm_24000");
    assert_eq!(eleven.header("xi-api-key"), Some("k"));
    let eleven_body = eleven.body.unwrap();
    assert_eq!(eleven_body["model_id"], "eleven_flash_v2_5");
    assert_eq!(eleven_body["previous_text"], "Before.");

    let open_ai = speech_request(VoiceService::OpenAi, "Hi.", "marin", "k", None, 1.0);
    let open_ai_body = open_ai.body.clone().unwrap();
    assert_eq!(open_ai_body["response_format"], "pcm");
    assert_eq!(open_ai.header("Authorization"), Some("Bearer k"));

    let cartesia = speech_request(VoiceService::Cartesia, "Hi.", "c1", "k", None, 1.0);
    let cartesia_body = cartesia.body.clone().unwrap();
    let format = cartesia_body["output_format"].as_object().unwrap();
    assert_eq!(format["encoding"], "pcm_s16le");
    assert_eq!(format["sample_rate"].as_i64(), Some(24_000));
    assert!(cartesia.header("Cartesia-Version").is_some());
}

#[test]
fn test_stream_yields_audio_and_reports_rejected_keys() {
    run_local(async {
        let body = vec![7u8; 10_000];
        let (origin, server) = serve_once(200, body.clone()).await;
        let mut audio = CloudVoice::new(VoiceService::OpenAi, "marin", "k", 1.0).with_origin(origin).audio("Hi.", None);
        let mut received = Vec::new();
        while let Some(chunk) = audio.recv().await {
            received.extend(chunk.unwrap());
        }
        assert_eq!(received, body);
        let request = server.await.unwrap();
        assert!(request.starts_with("POST /v1/audio/speech "), "{request}");

        let (origin, _server) = serve_once(401, b"{}".to_vec()).await;
        let mut audio = CloudVoice::new(VoiceService::ElevenLabs, "v", "bad", 1.0).with_origin(origin).audio("Hi.", None);
        let mut failure = None;
        while let Some(chunk) = audio.recv().await {
            if let Err(error) = chunk {
                failure = Some(error);
            }
        }
        assert_eq!(failure.expect("a rejected key must fail").to_string(), "ElevenLabs did not accept the voice key.");
    });
}

#[test]
fn test_eleven_labs_voices_parse_and_prefer_warm_premades() {
    let json = br#"{"voices":[{"voice_id":"a","name":"Adam","labels":{"accent":"american"}},{"voice_id":"s","name":"Sarah - warm"}]}"#;
    let voices = parse_voices(VoiceService::ElevenLabs, json);
    assert_eq!(voices.iter().map(|voice| voice.id.as_str()).collect::<Vec<_>>(), ["a", "s"]);
    assert_eq!(voices.first().and_then(|voice| voice.detail.as_deref()), Some("american"));
    assert_eq!(preferred_voice(VoiceService::ElevenLabs, &voices).map(|voice| voice.id), Some("s".into()));
}
