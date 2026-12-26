use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use url::Url;

use crate::error::BrainError;
use crate::http::{HttpRequest, HttpResponse, ReqwestLineStreaming, urls};
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::ProviderId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalServer {
    Ollama,
    LmStudio,
}

impl LocalServer {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::LmStudio => "lmStudio",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModel {
    pub server: LocalServer,
    pub base_url: Url,
    pub name: String,
    pub revision: Option<String>,
}

impl LocalModel {
    pub fn new(server: LocalServer, base_url: Url, name: impl Into<String>, revision: Option<String>) -> Self {
        Self { server, base_url, name: name.into(), revision }
    }

    pub fn id(&self) -> ProviderId {
        ProviderId::new(format!("local.{}.{}", self.server.raw_value(), self.name))
    }
}

pub type Fetcher =
    Arc<dyn Fn(HttpRequest) -> BoxFuture<'static, Result<(Vec<u8>, HttpResponse), BrainError>> + Send + Sync>;

/// `LocalServerDiscovery`: finds models served by Ollama and LM Studio on this machine.
#[derive(Clone)]
pub struct LocalServerDiscovery {
    fetch: Fetcher,
    timeout: Duration,
}

pub const BAD_SERVER_RESPONSE: &str = "The operation couldn’t be completed. (NSURLErrorDomain error -1011.)";
pub const CANNOT_PARSE_RESPONSE: &str = "The operation couldn’t be completed. (NSURLErrorDomain error -1017.)";

impl Default for LocalServerDiscovery {
    fn default() -> Self {
        Self::new(Duration::from_millis(300), None)
    }
}

impl LocalServerDiscovery {
    pub fn new(timeout: Duration, fetch: Option<Fetcher>) -> Self {
        let fetch = fetch.unwrap_or_else(|| {
            Arc::new(|request| {
                Box::pin(async move {
                    let (response, data) = ReqwestLineStreaming::shared().data(request).await?;
                    Ok((data, response))
                })
            })
        });
        Self { fetch, timeout }
    }

    pub async fn discover(&self) -> Vec<LocalModel> {
        self.discover_with(|_| {}).await
    }

    pub async fn discover_with(&self, first: impl FnOnce(&[LocalModel])) -> Vec<LocalModel> {
        let ollama_url = Url::parse("http://127.0.0.1:11434").expect("valid URL");
        let lm_studio_url = Url::parse("http://127.0.0.1:1234").expect("valid URL");
        let ollama = self.probe_ollama(&ollama_url);
        let studio = self.probe_lm_studio(&lm_studio_url);
        tokio::pin!(ollama, studio);
        let (mut ollama, lm_studio) = tokio::select! {
            models = &mut ollama => {
                first(&models);
                (models, studio.await)
            }
            models = &mut studio => {
                first(&models);
                (ollama.await, models)
            }
        };
        ollama.extend(lm_studio);
        ollama
    }

    fn request(&self, url: Url) -> HttpRequest {
        let mut request = HttpRequest::new(url);
        request.timeout = self.timeout;
        request
    }

    pub async fn loaded_context_window(&self, model: &LocalModel) -> Result<Option<i64>, BrainError> {
        let path = if model.server == LocalServer::Ollama { "api/ps" } else { "api/v1/models" };
        let (data, response) = (self.fetch)(self.request(urls::appending_path(&model.base_url, path))).await?;
        if !response.is_success() {
            return Err(BrainError::other(BAD_SERVER_RESPONSE));
        }
        let payload = JsonValue::parse(&data)?;
        let Some(models) = payload.at("models").arr() else { return Err(BrainError::other(CANNOT_PARSE_RESPONSE)) };
        let mut capacities = Vec::new();
        for entry in models {
            match model.server {
                LocalServer::Ollama => {
                    if entry.at("name").str() != Some(&model.name) && entry.at("model").str() != Some(&model.name) {
                        continue;
                    }
                    capacities.extend(Self::context_length(entry.get("context_length")));
                }
                LocalServer::LmStudio => {
                    if entry.at("type").str() != Some("llm") {
                        continue;
                    }
                    for instance in entry.at("loaded_instances").arr().into_iter().flatten() {
                        if entry.at("key").str() != Some(&model.name) && instance.at("id").str() != Some(&model.name) {
                            continue;
                        }
                        capacities.extend(Self::context_length(instance.at("config").at("context_length")));
                    }
                }
            }
        }
        Ok(capacities.into_iter().min())
    }

    fn context_length(value: Option<&JsonValue>) -> Option<i64> {
        let count = value.num()?;
        (count.is_finite() && count > 0.0 && count.floor() == count && count < i64::MAX as f64).then_some(count as i64)
    }

    async fn object(&self, url: Url) -> Option<JsonValue> {
        let (data, response) = (self.fetch)(self.request(url)).await.ok()?;
        if !response.is_success() {
            return None;
        }
        JsonValue::parse(&data).ok().filter(|payload| payload.as_object().is_some())
    }

    fn dictionaries(value: Option<&JsonValue>) -> Option<&Vec<JsonValue>> {
        value.arr().filter(|items| items.iter().all(|item| item.as_object().is_some()))
    }

    pub async fn probe_ollama(&self, base_url: &Url) -> Vec<LocalModel> {
        let Some(payload) = self.object(urls::appending_path(base_url, "api/tags")).await else { return Vec::new() };
        let Some(models) = Self::dictionaries(payload.get("models")) else { return Vec::new() };
        models
            .iter()
            .filter_map(|model| {
                Some(LocalModel::new(
                    LocalServer::Ollama,
                    base_url.clone(),
                    model.at("name").str()?,
                    model.at("digest").str().map(str::to_owned),
                ))
            })
            .collect()
    }

    pub async fn probe_lm_studio(&self, base_url: &Url) -> Vec<LocalModel> {
        let Some(payload) = self.object(urls::appending_path(base_url, "v1/models")).await else { return Vec::new() };
        let Some(models) = Self::dictionaries(payload.get("data")) else { return Vec::new() };
        models
            .iter()
            .filter_map(|model| {
                Some(LocalModel::new(LocalServer::LmStudio, base_url.clone(), model.at("id").str()?, None))
            })
            .collect()
    }
}
