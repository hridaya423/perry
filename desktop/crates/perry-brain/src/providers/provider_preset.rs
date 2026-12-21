use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use url::Url;

use super::anthropic_wire::AnthropicWire;
use super::gemini_wire::GeminiWire;
use super::http_model_provider::{HttpModelProvider, HttpModelProviderOptions, WireFormat};
use super::openai_chat_wire::OpenAiChatWire;
use super::openai_responses_wire::OpenAiResponsesWire;
use crate::brain_model_defaults::{BrainModelDefaults, catalog};
use crate::error::BrainError;
use crate::http::{HttpDataLoading, HttpLineStreaming, HttpRequest, ReqwestLineStreaming, brain_http, urls};
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ModelCapabilities, ModelProvider, ProviderId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wire {
    OpenAiResponses,
    Anthropic,
    Gemini,
    OpenAiChat,
}

impl Wire {
    pub fn format(self) -> Box<dyn WireFormat> {
        match self {
            Self::OpenAiResponses => Box::new(OpenAiResponsesWire),
            Self::Anthropic => Box::new(AnthropicWire),
            Self::Gemini => Box::new(GeminiWire),
            Self::OpenAiChat => Box::new(OpenAiChatWire),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub wire: Wire,
    pub base_url: Option<Url>,
    pub key_required: bool,
    pub suggested: Option<BrainModelDefaults>,
}

impl ProviderPreset {
    pub fn is_local(&self) -> bool {
        self.base_url.as_ref().is_some_and(urls::is_loopback)
    }

    pub fn custom() -> ProviderPreset {
        ProviderPreset {
            id: "custom",
            name: "Custom OpenAI-compatible",
            wire: Wire::OpenAiChat,
            base_url: None,
            key_required: false,
            suggested: None,
        }
    }

    pub fn all() -> &'static [ProviderPreset] {
        static ALL: OnceLock<Vec<ProviderPreset>> = OnceLock::new();
        ALL.get_or_init(|| {
            fn cloud(
                id: &'static str,
                name: &'static str,
                wire: Wire,
                url: &str,
                suggested: Option<BrainModelDefaults>,
            ) -> ProviderPreset {
                ProviderPreset { id, name, wire, base_url: Url::parse(url).ok(), key_required: true, suggested }
            }
            fn local(id: &'static str, name: &'static str, url: &str) -> ProviderPreset {
                ProviderPreset {
                    id,
                    name,
                    wire: Wire::OpenAiChat,
                    base_url: Url::parse(url).ok(),
                    key_required: false,
                    suggested: None,
                }
            }
            vec![
                cloud("openai", "OpenAI", Wire::OpenAiResponses, "https://api.openai.com", Some(catalog::open_ai())),
                cloud(
                    "anthropic",
                    "Anthropic",
                    Wire::Anthropic,
                    "https://api.anthropic.com",
                    Some(catalog::anthropic()),
                ),
                cloud(
                    "gemini",
                    "Google Gemini",
                    Wire::Gemini,
                    "https://generativelanguage.googleapis.com",
                    Some(catalog::gemini()),
                ),
                cloud(
                    "openrouter",
                    "OpenRouter",
                    Wire::OpenAiChat,
                    "https://openrouter.ai/api",
                    Some(catalog::open_router()),
                ),
                cloud("xai", "xAI", Wire::OpenAiChat, "https://api.x.ai", None),
                cloud("groq", "Groq", Wire::OpenAiChat, "https://api.groq.com/openai", None),
                cloud("cerebras", "Cerebras", Wire::OpenAiChat, "https://api.cerebras.ai", None),
                cloud("mistral", "Mistral", Wire::OpenAiChat, "https://api.mistral.ai", None),
                cloud("deepseek", "DeepSeek", Wire::OpenAiChat, "https://api.deepseek.com", None),
                cloud("together", "Together AI", Wire::OpenAiChat, "https://api.together.xyz", None),
                cloud("fireworks", "Fireworks", Wire::OpenAiChat, "https://api.fireworks.ai/inference", None),
                local("ollama", "Ollama", "http://127.0.0.1:11434"),
                local("lmstudio", "LM Studio", "http://127.0.0.1:1234"),
                local("llamacpp", "llama.cpp server", "http://127.0.0.1:8080"),
                local("vllm", "vLLM", "http://127.0.0.1:8000"),
                local("jan", "Jan", "http://127.0.0.1:1337"),
                Self::custom(),
            ]
        })
    }

    pub fn preset(id: &str) -> Option<&'static ProviderPreset> {
        Self::all().iter().find(|preset| preset.id == id)
    }

    pub fn preset_for_host(host: &str) -> Option<&'static ProviderPreset> {
        Self::all().iter().find(|preset| {
            preset
                .base_url
                .as_ref()
                .and_then(Url::host_str)
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(host))
                && !preset.is_local()
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn make_provider(
        &self,
        id: impl Into<ProviderId>,
        display_name: impl Into<String>,
        base_url: Url,
        key: Option<String>,
        models: BrainModelDefaults,
        capabilities: ModelCapabilities,
        transport: Arc<dyn HttpLineStreaming>,
    ) -> Arc<dyn ModelProvider> {
        let options = HttpModelProviderOptions {
            api_key: Arc::new(move || key.clone()),
            capabilities,
            transport,
            ..Default::default()
        };
        Arc::new(HttpModelProvider::new(self.wire, id, display_name, base_url, models, options))
    }

    pub fn models_request(&self, base_url: &Url, key: Option<&str>) -> Result<HttpRequest, BrainError> {
        let format = self.wire.format();
        let mut request = HttpRequest::new(brain_http::endpoint(base_url, format.models_path(), &[])?);
        request.timeout = Duration::from_secs(15);
        request.set_header("Accept", "application/json");
        if let Some(key) = key.map(perry_core::text::trim).filter(|key| !key.is_empty()) {
            format.authorize(&mut request, key);
        }
        Ok(request)
    }

    pub async fn list_models(&self, base_url: &Url, key: Option<&str>) -> Result<Vec<String>, BrainError> {
        self.list_models_with(&ReqwestLineStreaming::shared(), base_url, key).await
    }

    pub async fn list_models_with(
        &self,
        session: &dyn HttpDataLoading,
        base_url: &Url,
        key: Option<&str>,
    ) -> Result<Vec<String>, BrainError> {
        let (response, data) = session.data(self.models_request(base_url, key)?).await?;
        if !response.is_success() {
            return Err(BrainError::Provider(brain_http::error(&response, &data, &ProviderId::new(self.id))));
        }
        Ok(Self::model_ids(&data))
    }

    pub fn model_ids(data: &[u8]) -> Vec<String> {
        let Ok(payload) = JsonValue::parse(data) else { return Vec::new() };
        let entries = payload.at("data").arr().or_else(|| payload.at("models").arr()).cloned().unwrap_or_default();
        let ids: BTreeSet<String> = entries
            .iter()
            .filter_map(|entry| {
                if let Some(id) = entry.at("id").str() {
                    return Some(id.to_owned());
                }
                let name = entry.at("name").str()?;
                Some(name.strip_prefix("models/").unwrap_or(name).to_owned())
            })
            .collect();
        ids.into_iter().collect()
    }
}
