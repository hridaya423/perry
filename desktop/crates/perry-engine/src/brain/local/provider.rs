//! `LocalEngineProvider`: the bundled model as a `ModelProvider`, starting the server on first use.

use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use futures::future::BoxFuture;
use perry_brain::brain_model_defaults::BrainModelDefaults;
use perry_brain::error::BrainError;
use perry_brain::http::event_stream;
use perry_brain::model_fit::ModelRung;
use perry_brain::model_types::{EventStream, ModelCapabilities, ModelProvider, ModelRequest, ModelTier, ProviderId};
use perry_brain::providers::http_model_provider::{HttpModelProvider, HttpModelProviderOptions};
use perry_brain::providers::provider_preset::Wire;

use super::engine::{CONTEXT_TOKENS, Endpoint};

pub type EndpointSource = Arc<dyn Fn() -> BoxFuture<'static, Result<Endpoint, BrainError>> + Send + Sync>;

/// `LocalModelList.modelName`.
pub fn model_name(rung: &ModelRung) -> String {
    rung.name.replace('-', " ")
}

#[derive(Clone)]
pub struct LocalEngineProvider {
    id: ProviderId,
    display_name: String,
    endpoint: EndpointSource,
}

impl LocalEngineProvider {
    pub const CAPABILITIES: ModelCapabilities = ModelCapabilities(
        ModelCapabilities::TOOLS.0
            | ModelCapabilities::VISION.0
            | ModelCapabilities::STREAMING.0
            | ModelCapabilities::LOCAL.0,
    );

    pub fn new(rung: &ModelRung, endpoint: EndpointSource) -> Self {
        Self {
            id: ProviderId::new(format!("local.perry.{}", rung.id())),
            display_name: format!("{} (on this {})", model_name(rung), perry_core::machine::COMPUTER),
            endpoint,
        }
    }

    fn server(&self, live: Endpoint) -> HttpModelProvider {
        let base_url = live.base_url.join(".").unwrap_or(live.base_url);
        let key = live.api_key;
        HttpModelProvider::new(
            Wire::OpenAiChat,
            self.id.clone(),
            self.display_name.clone(),
            base_url,
            BrainModelDefaults::new("local", "local"),
            HttpModelProviderOptions::default().key(key).capabilities(Self::CAPABILITIES),
        )
    }
}

#[async_trait]
impl ModelProvider for LocalEngineProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }

    fn display_name(&self) -> String {
        self.display_name.clone()
    }

    fn capabilities(&self) -> ModelCapabilities {
        Self::CAPABILITIES
    }

    fn stream(&self, request: ModelRequest) -> EventStream {
        let provider = self.clone();
        event_stream(move |sink| async move {
            let live = (provider.endpoint)().await?;
            let mut events = provider.server(live).stream(request);
            while let Some(event) = events.next().await {
                sink.send(event?);
            }
            Ok(())
        })
    }

    async fn warm(&self) {
        let _ = (self.endpoint)().await;
    }

    async fn context_window(&self, _tier: ModelTier) -> Result<Option<i64>, BrainError> {
        Ok(Some(CONTEXT_TOKENS))
    }
}
