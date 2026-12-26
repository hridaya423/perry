//! Cloud and neural voices (`App/Voice/NeuralSpeech.swift:6-14`, `:124-342`).

use std::fmt;

use futures::StreamExt;
use perry_brain::setup_advisor::VoiceService;
use perry_core::keychain_store::{KeychainError, KeychainStore};
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;

use crate::realtime::provider::{RealtimeProvider, RealtimeProviderID};
use perry_platform::service::Events;

/// `NeuralSpeechError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeuralSpeechError {
    pub message: String,
}

impl NeuralSpeechError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl fmt::Display for NeuralSpeechError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NeuralSpeechError {}

/// 16-bit little-endian mono PCM at 24 kHz, in chunks, ending with the
/// stream or an error.
pub type NeuralAudio = Events<Result<Vec<u8>, NeuralSpeechError>>;

/// `NeuralVoice`.
pub trait NeuralVoice {
    fn spells_numbers(&self) -> bool;
    fn audio(&self, text: &str, previous: Option<&str>) -> NeuralAudio;
    /// Gets ready for a sentence that is expected soon.
    fn warm(&self) {}
}

/// `SpeechEngineChoice`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpeechEngineChoice {
    System,
    Kokoro,
    Cloud(VoiceService),
}

impl SpeechEngineChoice {
    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw {
            "system" => Some(Self::System),
            "kokoro" => Some(Self::Kokoro),
            _ => VoiceService::ALL.into_iter().find(|service| service.raw_value() == raw).map(Self::Cloud),
        }
    }

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Kokoro => "kokoro",
            Self::Cloud(service) => service.raw_value(),
        }
    }
}

/// `CloudVoiceOption`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CloudVoiceOption {
    pub id: String,
    pub name: String,
    pub detail: Option<String>,
}

impl CloudVoiceOption {
    pub fn new(id: &str, name: &str, detail: Option<&str>) -> Self {
        Self { id: id.into(), name: name.into(), detail: detail.map(str::to_owned) }
    }
}

/// A request to a voice provider, built before it is sent.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Value>,
}

impl VoiceRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

pub fn name(service: VoiceService) -> &'static str {
    match service {
        VoiceService::ElevenLabs => "ElevenLabs",
        VoiceService::OpenAi => "OpenAI",
        VoiceService::Cartesia => "Cartesia",
    }
}

pub fn key_account(service: VoiceService) -> String {
    format!("voice.{}", service.raw_value())
}

pub fn voice_preference_key(service: VoiceService) -> String {
    format!("perry.speech.cloudVoice.{}", service.raw_value())
}

pub fn keys_page(service: VoiceService) -> &'static str {
    match service {
        VoiceService::ElevenLabs => "https://elevenlabs.io/app/settings/api-keys",
        VoiceService::OpenAi => "https://platform.openai.com/api-keys",
        VoiceService::Cartesia => "https://play.cartesia.ai/keys",
    }
}

pub fn default_voice(service: VoiceService) -> CloudVoiceOption {
    match service {
        VoiceService::ElevenLabs => CloudVoiceOption::new("21m00Tcm4TlvDq8ikWAM", "Rachel", None),
        VoiceService::OpenAi => CloudVoiceOption::new("marin", "Marin", None),
        VoiceService::Cartesia => {
            CloudVoiceOption::new("db6b0ed5-d5d3-463d-ae85-518a07d3c2b4", "Cartesia default", None)
        }
    }
}

fn is_key_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '-'
}

/// `provider(forKey:)`: which service a pasted key belongs to, by its shape.
pub fn provider_for_key(key: &str) -> Option<VoiceService> {
    let key = key.trim();
    if let Some(rest) = key.strip_prefix("sk_car_")
        && rest.chars().count() >= 16
        && rest.chars().all(is_key_character)
    {
        return Some(VoiceService::Cartesia);
    }
    if let Some(rest) = key.strip_prefix("sk_")
        && (40..=64).contains(&rest.len())
        && rest.chars().all(|character| matches!(character, '0'..='9' | 'a'..='f'))
    {
        return Some(VoiceService::ElevenLabs);
    }
    if let Some(rest) = key.strip_prefix("sk-")
        && rest.chars().count() >= 32
        && rest.chars().all(is_key_character)
    {
        return Some(VoiceService::OpenAi);
    }
    None
}

/// `speechRequest(text:voiceID:key:previous:speed:)`: raw 16-bit PCM at 24 kHz.
pub fn speech_request(
    service: VoiceService,
    text: &str,
    voice_id: &str,
    key: &str,
    previous: Option<&str>,
    speed: f64,
) -> VoiceRequest {
    let (url, mut headers, body) = match service {
        VoiceService::ElevenLabs => {
            let mut body = json!({
                "text": text,
                "model_id": "eleven_flash_v2_5",
                "voice_settings": {"stability": 0.45, "similarity_boost": 0.8, "speed": speed.clamp(0.7, 1.2)},
            });
            if let Some(previous) = previous {
                body["previous_text"] = json!(previous);
            }
            (
                format!("https://api.elevenlabs.io/v1/text-to-speech/{voice_id}/stream?output_format=pcm_24000"),
                vec![("xi-api-key".to_owned(), key.to_owned())],
                body,
            )
        }
        VoiceService::OpenAi => (
            "https://api.openai.com/v1/audio/speech".to_owned(),
            vec![("Authorization".to_owned(), format!("Bearer {key}"))],
            json!({
                "model": "gpt-4o-mini-tts",
                "voice": voice_id,
                "input": text,
                "response_format": "pcm",
                "speed": speed.clamp(0.5, 2.0),
                "instructions": "Speak like a warm, relaxed friend. Natural pace, light and conversational.",
            }),
        ),
        VoiceService::Cartesia => (
            "https://api.cartesia.ai/tts/bytes".to_owned(),
            vec![
                ("Authorization".to_owned(), format!("Bearer {key}")),
                ("Cartesia-Version".to_owned(), "2026-08-14".to_owned()),
            ],
            json!({
                "model_id": "sonic-3.6",
                "transcript": text,
                "voice": {"id": voice_id},
                "language": "en",
                "output_format": {"container": "raw", "encoding": "pcm_s16le", "sample_rate": 24_000},
            }),
        ),
    };
    headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
    VoiceRequest { method: "POST", url, headers, body: Some(body) }
}

/// `voicesRequest(key:)`.
pub fn voices_request(service: VoiceService, key: &str) -> VoiceRequest {
    let (url, headers) = match service {
        VoiceService::ElevenLabs => {
            ("https://api.elevenlabs.io/v2/voices?page_size=100", vec![("xi-api-key".to_owned(), key.to_owned())])
        }
        VoiceService::OpenAi => (
            "https://api.openai.com/v1/models/gpt-4o-mini-tts",
            vec![("Authorization".to_owned(), format!("Bearer {key}"))],
        ),
        VoiceService::Cartesia => (
            "https://api.cartesia.ai/voices?limit=100",
            vec![
                ("Authorization".to_owned(), format!("Bearer {key}")),
                ("Cartesia-Version".to_owned(), "2026-08-14".to_owned()),
            ],
        ),
    };
    VoiceRequest { method: "GET", url: url.to_owned(), headers, body: None }
}

fn capitalized(word: &str) -> String {
    let mut characters = word.chars();
    characters.next().map(|first| first.to_uppercase().chain(characters).collect()).unwrap_or_default()
}

/// `parseVoices(_:)`.
pub fn parse_voices(service: VoiceService, data: &[u8]) -> Vec<CloudVoiceOption> {
    if service == VoiceService::OpenAi {
        return ["marin", "cedar", "coral", "sage", "ash", "ballad", "verse", "alloy"]
            .iter()
            .map(|id| CloudVoiceOption { id: (*id).into(), name: capitalized(id), detail: None })
            .collect();
    }
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(data) else { return Vec::new() };
    let Some(Value::Array(rows)) = object.get("voices").or_else(|| object.get("data")) else { return Vec::new() };
    rows.iter()
        .filter_map(|row| {
            let id = row.get("voice_id").or_else(|| row.get("id"))?.as_str()?;
            let name = row.get("name")?.as_str()?;
            let labels = row.get("labels").and_then(Value::as_object);
            let accent = labels.and_then(|labels| labels.get("accent"));
            let description = labels.and_then(|labels| labels.get("description")).or_else(|| row.get("description"));
            let detail = [accent, description].into_iter().flatten().find_map(Value::as_str);
            Some(CloudVoiceOption { id: id.into(), name: name.into(), detail: detail.map(str::to_owned) })
        })
        .collect()
}

/// `preferredVoice(in:)`.
pub fn preferred_voice(service: VoiceService, voices: &[CloudVoiceOption]) -> Option<CloudVoiceOption> {
    const FAVOURITES: [&str; 9] = ["Jessica", "Sarah", "Laura", "Alice", "Matilda", "Aria", "Rachel", "Katie", "Brooke"];
    match service {
        VoiceService::OpenAi => Some(default_voice(service)),
        VoiceService::ElevenLabs => FAVOURITES
            .iter()
            .find_map(|favourite| voices.iter().find(|voice| voice.name.starts_with(favourite)))
            .or(voices.first())
            .cloned(),
        VoiceService::Cartesia => {
            let default = default_voice(service).id;
            voices.iter().find(|voice| voice.id == default).or(voices.first()).cloned()
        }
    }
}

/// `storedKey(keychain:)`: the voice key, or for OpenAI the realtime key.
pub fn stored_key(service: VoiceService, keychain: &KeychainStore) -> Option<String> {
    if let Ok(Some(key)) = keychain.read_checked(&key_account(service)) {
        return Some(key);
    }
    if service != VoiceService::OpenAi {
        return None;
    }
    keychain.read_checked(&RealtimeProvider::new(RealtimeProviderID::OpenAi).keychain_account()).ok().flatten()
}

/// `removeStoredKey(keychain:)`: fails, leaving the key, when the store refuses.
pub fn remove_stored_key(service: VoiceService, keychain: &KeychainStore) -> Result<(), KeychainError> {
    keychain.delete_checked(&key_account(service))
}

fn send(client: &reqwest::Client, request: &VoiceRequest, origin: Option<&str>) -> reqwest::RequestBuilder {
    let url = match origin {
        Some(origin) => {
            let path = request.url.splitn(4, '/').nth(3).unwrap_or_default();
            format!("{}/{path}", origin.trim_end_matches('/'))
        }
        None => request.url.clone(),
    };
    let method = reqwest::Method::from_bytes(request.method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut builder = client.request(method, url);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    if let Some(body) = &request.body {
        builder = builder.body(body.to_string());
    }
    builder
}

/// `verify(key:session:)`: the provider's voices, or why it refused the key.
pub async fn verify(
    service: VoiceService,
    key: &str,
    client: &reqwest::Client,
) -> Result<Vec<CloudVoiceOption>, NeuralSpeechError> {
    let response = send(client, &voices_request(service, key), None)
        .send()
        .await
        .map_err(|error| NeuralSpeechError::new(error.to_string()))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(NeuralSpeechError::new(if status == 401 || status == 403 {
            format!("{} did not accept that key.", name(service))
        } else {
            format!("{} answered with error {status}.", name(service))
        }));
    }
    let data = response.bytes().await.map_err(|error| NeuralSpeechError::new(error.to_string()))?;
    Ok(parse_voices(service, &data))
}

/// `CloudVoice`.
#[derive(Clone)]
pub struct CloudVoice {
    pub provider: VoiceService,
    pub voice_id: String,
    pub key: String,
    pub speed: f64,
    pub client: reqwest::Client,
    origin: Option<String>,
}

impl fmt::Debug for CloudVoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudVoice")
            .field("provider", &self.provider)
            .field("voice_id", &self.voice_id)
            .field("speed", &self.speed)
            .finish_non_exhaustive()
    }
}

impl CloudVoice {
    pub fn new(provider: VoiceService, voice_id: impl Into<String>, key: impl Into<String>, speed: f64) -> Self {
        Self {
            provider,
            voice_id: voice_id.into(),
            key: key.into(),
            speed,
            client: reqwest::Client::new(),
            origin: None,
        }
    }

    /// Sends every request to `origin` (scheme, host and port) instead of the provider, for tests.
    #[doc(hidden)]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }
}

const CHUNK: usize = 4_800;

impl NeuralVoice for CloudVoice {
    fn spells_numbers(&self) -> bool {
        self.provider == VoiceService::ElevenLabs
    }

    fn audio(&self, text: &str, previous: Option<&str>) -> NeuralAudio {
        let request = speech_request(self.provider, text, &self.voice_id, &self.key, previous, self.speed);
        let builder = send(&self.client, &request, self.origin.as_deref());
        let provider = self.provider;
        let (sender, receiver) = unbounded_channel();
        tokio::spawn(async move {
            let stream = async {
                let response = builder.send().await.map_err(|error| NeuralSpeechError::new(error.to_string()))?;
                let status = response.status().as_u16();
                if !(200..300).contains(&status) {
                    return Err(NeuralSpeechError::new(if status == 401 || status == 403 {
                        format!("{} did not accept the voice key.", name(provider))
                    } else {
                        format!("{} couldn’t speak that (error {status}). Try again.", name(provider))
                    }));
                }
                let mut bytes = response.bytes_stream();
                let mut chunk = Vec::with_capacity(CHUNK);
                while let Some(part) = bytes.next().await {
                    let part = part.map_err(|error| NeuralSpeechError::new(error.to_string()))?;
                    chunk.extend_from_slice(&part);
                    while chunk.len() >= CHUNK {
                        let rest = chunk.split_off(CHUNK);
                        if sender.send(Ok(std::mem::replace(&mut chunk, rest))).is_err() {
                            return Ok(());
                        }
                    }
                }
                if !chunk.is_empty() {
                    let _ = sender.send(Ok(chunk));
                }
                Ok(())
            };
            let closed = sender.clone();
            tokio::select! {
                result = stream => if let Err(error) = result {
                    let _ = sender.send(Err(error));
                },
                () = closed.closed() => {}
            }
        });
        receiver
    }
}
