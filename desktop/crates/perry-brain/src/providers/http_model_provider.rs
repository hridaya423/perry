use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use futures::future::BoxFuture;
use url::Url;

use super::provider_preset::Wire;
use crate::brain_model_defaults::BrainModelDefaults;
use crate::cancel;
use crate::error::BrainError;
use crate::http::{
    HttpLineStreaming, HttpRequest, ReqwestLineStreaming, SseEvent, SseParser, brain_http, event_stream, urls,
};
use crate::json_value::JsonValue;
use crate::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelProviderError, ModelProviderErrorKind,
    ModelRequest, ModelTier, ProviderId,
};

pub trait WireDecoder: Send {
    fn is_complete(&self) -> bool;
    fn consume(&mut self, event: &SseEvent) -> Result<Vec<ModelEvent>, BrainError>;
    fn finish(&mut self) -> Result<Vec<ModelEvent>, BrainError>;
}

pub trait WireFormat: Send + Sync {
    fn requires_key(&self) -> bool {
        true
    }
    fn fixed_capabilities(&self) -> Option<ModelCapabilities> {
        Some(ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING)
    }
    fn models_path(&self) -> &'static str {
        "v1/models"
    }
    fn stream_query(&self) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }
    fn path(&self, model: &str) -> String;
    fn authorize(&self, request: &mut HttpRequest, key: &str) {
        request.set_header("Authorization", format!("Bearer {key}"));
    }
    fn body(&self, request: &ModelRequest, model: &str) -> BTreeMap<String, JsonValue>;
    fn make_decoder(&self, provider: ProviderId) -> Box<dyn WireDecoder>;
}

pub type ApiKeyProvider = Arc<dyn Fn() -> Option<String> + Send + Sync>;
pub type ContextWindowReader =
    Arc<dyn Fn(ModelTier) -> BoxFuture<'static, Result<Option<i64>, BrainError>> + Send + Sync>;

struct Inner {
    id: ProviderId,
    display_name: String,
    capabilities: ModelCapabilities,
    wire: Box<dyn WireFormat>,
    base_url: Url,
    api_key: ApiKeyProvider,
    models: BrainModelDefaults,
    transport: Arc<dyn HttpLineStreaming>,
    context_window: ContextWindowReader,
}

/// `HTTPModelProvider`: one of the four HTTP wire formats over a line-streaming transport.
#[derive(Clone)]
pub struct HttpModelProvider {
    inner: Arc<Inner>,
}

pub struct HttpModelProviderOptions {
    pub api_key: ApiKeyProvider,
    pub capabilities: ModelCapabilities,
    pub transport: Arc<dyn HttpLineStreaming>,
    pub context_window: ContextWindowReader,
}

impl Default for HttpModelProviderOptions {
    fn default() -> Self {
        Self {
            api_key: Arc::new(|| None),
            capabilities: ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
            transport: Arc::new(ReqwestLineStreaming::shared()),
            context_window: Arc::new(|_| Box::pin(async { Ok(None) })),
        }
    }
}

impl HttpModelProviderOptions {
    pub fn key(mut self, key: impl Into<String>) -> Self {
        let key = key.into();
        self.api_key = Arc::new(move || Some(key.clone()));
        self
    }

    pub fn transport(mut self, transport: Arc<dyn HttpLineStreaming>) -> Self {
        self.transport = transport;
        self
    }

    pub fn capabilities(mut self, capabilities: ModelCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    pub fn context_window<F, Fut>(mut self, read: F) -> Self
    where
        F: Fn(ModelTier) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Option<i64>, BrainError>> + Send + 'static,
    {
        self.context_window = Arc::new(move |tier| Box::pin(read(tier)));
        self
    }
}

impl HttpModelProvider {
    pub fn new(
        wire: Wire,
        id: impl Into<ProviderId>,
        display_name: impl Into<String>,
        base_url: Url,
        models: BrainModelDefaults,
        options: HttpModelProviderOptions,
    ) -> Self {
        let format = wire.format();
        let mut capabilities = format.fixed_capabilities().unwrap_or(options.capabilities);
        if urls::is_loopback(&base_url) {
            capabilities.insert(ModelCapabilities::LOCAL);
        }
        Self {
            inner: Arc::new(Inner {
                id: id.into(),
                display_name: display_name.into(),
                capabilities,
                wire: format,
                base_url,
                api_key: options.api_key,
                models,
                transport: options.transport,
                context_window: options.context_window,
            }),
        }
    }

    pub fn make_request(&self, request: &ModelRequest) -> Result<HttpRequest, BrainError> {
        let inner = &self.inner;
        let model = inner.models.model(request.tier);
        let query = inner.wire.stream_query();
        let mut http = brain_http::post(&inner.base_url, &inner.wire.path(model), &query)?;
        let key = (inner.api_key)().map(|key| perry_core::text::trim(&key).to_owned());
        match key {
            Some(key) if !key.is_empty() => inner.wire.authorize(&mut http, &key),
            _ if inner.wire.requires_key() => {
                return Err(BrainError::Provider(ModelProviderError::new(
                    ModelProviderErrorKind::Unauthenticated,
                    inner.id.clone(),
                    "API key is missing",
                )));
            }
            _ => {}
        }
        http.body = Some(JsonValue::Object(inner.wire.body(request, model)).data());
        Ok(http)
    }

    async fn run(self, request: ModelRequest, sink: crate::http::EventSink) -> Result<(), BrainError> {
        let inner = &self.inner;
        let http = self.make_request(&request)?;
        let (response, raw_lines) = inner.transport.lines(http).await?;
        let mut lines = brain_http::require_success(&response, raw_lines, &inner.id).await?;
        let mut parser = SseParser::new();
        let mut decoder = inner.wire.make_decoder(inner.id.clone());
        while let Some(line) = lines.next().await {
            let line = line?;
            cancel::check()?;
            let Some(event) = parser.feed(&line) else { continue };
            for model_event in decoder.consume(&event)? {
                sink.send(model_event);
            }
            if decoder.is_complete() {
                break;
            }
        }
        if !decoder.is_complete()
            && let Some(event) = parser.finish()
        {
            for model_event in decoder.consume(&event)? {
                sink.send(model_event);
            }
        }
        for model_event in decoder.finish()? {
            sink.send(model_event);
        }
        Ok(())
    }
}

#[async_trait]
impl ModelProvider for HttpModelProvider {
    fn id(&self) -> ProviderId {
        self.inner.id.clone()
    }

    fn display_name(&self) -> String {
        self.inner.display_name.clone()
    }

    fn capabilities(&self) -> ModelCapabilities {
        self.inner.capabilities
    }

    fn stream(&self, request: ModelRequest) -> EventStream {
        let provider = self.clone();
        event_stream(move |sink| provider.run(request, sink))
    }

    async fn warm(&self) {
        self.inner.transport.preconnect(&self.inner.base_url).await;
    }

    async fn context_window(&self, tier: ModelTier) -> Result<Option<i64>, BrainError> {
        (self.inner.context_window)(tier).await
    }
}
