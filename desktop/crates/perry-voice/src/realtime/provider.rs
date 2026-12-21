use perry_core::keychain_store::{KeychainError, KeychainStore};
use perry_core::network_endpoint_policy::scheme_and_host;

use super::models::{DEFAULT_INSTRUCTIONS, RealtimeVoiceConfiguration, RealtimeVoiceProtocolMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RealtimeProviderID {
    OpenAi,
    Grok,
    Custom,
}

impl RealtimeProviderID {
    pub const ALL: [Self; 3] = [Self::OpenAi, Self::Grok, Self::Custom];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::OpenAi => "openAI",
            Self::Grok => "grok",
            Self::Custom => "custom",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|id| id.raw_value() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Billing {
    PerToken,
    PerMinute,
}

/// The `perry.realtimeVoice.*` preferences, read and written by the engine's
/// `preferences` module (`App/PerryPreferences.swift:129-135`).
#[derive(Debug, Clone, PartialEq)]
pub struct RealtimeVoicePreferences {
    pub provider: Option<String>,
    pub endpoint: Option<String>,
    pub model: Option<String>,
    pub voice: String,
    pub speed: f64,
    pub instructions: String,
    pub protocol: String,
}

impl Default for RealtimeVoicePreferences {
    fn default() -> Self {
        Self {
            provider: None,
            endpoint: None,
            model: None,
            voice: "marin".into(),
            speed: 1.0,
            instructions: DEFAULT_INSTRUCTIONS.into(),
            protocol: "automatic".into(),
        }
    }
}

impl RealtimeVoicePreferences {
    fn stored_endpoint(&self) -> Option<String> {
        let raw = self.endpoint.as_deref()?.trim();
        let (scheme, host) = scheme_and_host(raw);
        let scheme = scheme?.to_lowercase();
        (matches!(scheme.as_str(), "wss" | "ws") && host.is_some()).then(|| raw.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RealtimeProvider {
    pub id: RealtimeProviderID,
    pub name: &'static str,
    pub endpoint: Option<&'static str>,
    pub model: &'static str,
    pub model_family: &'static str,
    pub voices: &'static [&'static str],
    pub transcription_model: &'static str,
    pub billing: Billing,
    pub cost_note: &'static str,
}

impl RealtimeProvider {
    pub const LEGACY_KEYCHAIN_ACCOUNT: &str = "realtime.voice";

    pub fn new(id: RealtimeProviderID) -> Self {
        match id {
            RealtimeProviderID::OpenAi => Self {
                id,
                name: "OpenAI Realtime",
                endpoint: Some("wss://api.openai.com/v1/realtime"),
                model: RealtimeVoiceConfiguration::OPENAI_MODEL,
                model_family: "gpt-realtime",
                voices: &["marin", "cedar", "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse"],
                transcription_model: "gpt-4o-transcribe",
                billing: Billing::PerToken,
                cost_note: "Charged for the audio you send and hear. Nothing while idle.",
            },
            RealtimeProviderID::Grok => Self {
                id,
                name: "Grok Voice",
                endpoint: Some("wss://api.x.ai/v1/realtime"),
                model: "grok-voice-latest",
                model_family: "grok-voice",
                voices: &["eve", "ara", "rex", "sal", "leo"],
                transcription_model: "grok-transcribe",
                billing: Billing::PerMinute,
                cost_note: "Charged by the minute while connected. Perry connects when you talk and hangs up after.",
            },
            RealtimeProviderID::Custom => Self {
                id,
                name: "Custom endpoint",
                endpoint: None,
                model: "",
                model_family: "",
                voices: &[],
                transcription_model: "gpt-4o-transcribe",
                billing: Billing::PerToken,
                cost_note: "Billed by your provider under its own terms.",
            },
        }
    }

    pub fn keychain_account(&self) -> String {
        format!("{}.{}", Self::LEGACY_KEYCHAIN_ACCOUNT, self.id.raw_value())
    }

    pub fn current(preferences: &RealtimeVoicePreferences) -> Option<Self> {
        if let Some(raw) = &preferences.provider {
            return RealtimeProviderID::from_raw(raw).map(Self::new);
        }
        let endpoint = preferences.stored_endpoint()?;
        let host = scheme_and_host(&endpoint).1?;
        if host.contains("api.openai.com") {
            return Some(Self::new(RealtimeProviderID::OpenAi));
        }
        if host.contains("api.x.ai") {
            return Some(Self::new(RealtimeProviderID::Grok));
        }
        Some(Self::new(RealtimeProviderID::Custom))
    }

    pub fn configuration(&self, preferences: &RealtimeVoicePreferences) -> Option<RealtimeVoiceConfiguration> {
        let endpoint = self.endpoint.map(str::to_owned).or_else(|| preferences.stored_endpoint())?;
        let stored = preferences.model.as_deref().map(str::trim).unwrap_or_default();
        let model = if self.id == RealtimeProviderID::Custom {
            stored
        } else {
            let fits = stored.starts_with(self.model_family)
                && !RealtimeVoiceConfiguration::RETIRED_OPENAI_MODELS.contains(&stored);
            if fits { stored } else { self.model }
        };
        if model.is_empty() {
            return None;
        }
        let stored_voice = preferences.voice.as_str();
        let voice = if self.voices.is_empty() || self.voices.contains(&stored_voice) {
            stored_voice
        } else {
            self.voices[0]
        };
        let stored_protocol =
            RealtimeVoiceProtocolMode::from_raw(&preferences.protocol).unwrap_or(RealtimeVoiceProtocolMode::Automatic);
        Some(
            RealtimeVoiceConfiguration::new(endpoint, model)
                .voice(voice)
                .response_speed(preferences.speed)
                .instructions(&preferences.instructions)
                .protocol_mode(if self.id == RealtimeProviderID::Grok {
                    RealtimeVoiceProtocolMode::Grok
                } else {
                    stored_protocol
                })
                .transcription_model(self.transcription_model)
                .provider(self.id),
        )
    }

    /// The provider's key. A key saved before providers existed moves to this
    /// provider's account once, and `preferences.provider` is set so the
    /// engine can store it, as `PerryPreferences.realtimeVoiceProvider` is.
    pub fn api_key(
        &self,
        keychain: &KeychainStore,
        preferences: &mut RealtimeVoicePreferences,
    ) -> Result<Option<String>, KeychainError> {
        if let Some(key) = keychain.read_checked(&self.keychain_account())?.filter(|key| !key.is_empty()) {
            return Ok(Some(key));
        }
        if preferences.provider.is_some() {
            return Ok(None);
        }
        let Some(legacy) = keychain.read_checked(Self::LEGACY_KEYCHAIN_ACCOUNT)?.filter(|key| !key.is_empty()) else {
            return Ok(None);
        };
        keychain.save(&legacy, &self.keychain_account())?;
        keychain.delete_checked(Self::LEGACY_KEYCHAIN_ACCOUNT)?;
        preferences.provider = Some(self.id.raw_value().into());
        Ok(Some(legacy))
    }
}
