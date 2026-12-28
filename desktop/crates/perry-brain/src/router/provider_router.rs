use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use perry_core::Date;
use unicode_segmentation::UnicodeSegmentation;

use crate::error::BrainError;
use crate::http::event_stream;
use crate::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelProviderError, ModelProviderErrorKind,
    ModelRequest, ModelTier, ProviderId, ToolExecutionHandler,
};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RouteRequirement {
    pub capabilities: ModelCapabilities,
    pub tier: ModelTier,
    pub provider_id: Option<ProviderId>,
}

impl RouteRequirement {
    pub fn new(capabilities: ModelCapabilities, tier: ModelTier, provider_id: Option<ProviderId>) -> Self {
        Self { capabilities, tier, provider_id }
    }
}

pub struct RouteDecision {
    pub provider: Arc<dyn ModelProvider>,
    pub explanation: String,
}

#[derive(Clone, Copy)]
struct Failure {
    count: u32,
    unhealthy_until: Option<Date>,
}

struct Inner {
    providers: Vec<Arc<dyn ModelProvider>>,
    preference: Vec<ProviderId>,
    clock: Arc<dyn Fn() -> Date + Send + Sync>,
    failures: Mutex<HashMap<ProviderId, Failure>>,
}

/// `ProviderRouter`: skips unhealthy providers only for automatic routing.
#[derive(Clone)]
pub struct ProviderRouter {
    inner: Arc<Inner>,
}

fn ids(raw: &[&str]) -> Vec<ProviderId> {
    raw.iter().map(|id| ProviderId::new(*id)).collect()
}

impl ProviderRouter {
    pub fn fast_order() -> Vec<ProviderId> {
        ids(&[
            ProviderId::OPENAI,
            ProviderId::ANTHROPIC,
            ProviderId::GEMINI,
            ProviderId::OPENROUTER,
            ProviderId::LOCAL,
            ProviderId::APPLE,
            ProviderId::CODEX,
        ])
    }

    pub fn deep_order() -> Vec<ProviderId> {
        ids(&[
            ProviderId::CODEX,
            ProviderId::OPENAI,
            ProviderId::ANTHROPIC,
            ProviderId::GEMINI,
            ProviderId::OPENROUTER,
            ProviderId::LOCAL,
            ProviderId::APPLE,
        ])
    }

    pub fn new(
        providers: Vec<Arc<dyn ModelProvider>>,
        preference: Vec<ProviderId>,
        clock: Arc<dyn Fn() -> Date + Send + Sync>,
    ) -> Self {
        Self { inner: Arc::new(Inner { providers, preference, clock, failures: Mutex::new(HashMap::new()) }) }
    }

    pub fn with_providers(providers: Vec<Arc<dyn ModelProvider>>) -> Self {
        Self::new(providers, Vec::new(), Arc::new(Date::now))
    }

    fn failures(&self) -> std::sync::MutexGuard<'_, HashMap<ProviderId, Failure>> {
        self.inner.failures.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn route(&self, requirement: &RouteRequirement) -> Result<RouteDecision, BrainError> {
        let now = (self.inner.clock)();
        let order = match &requirement.provider_id {
            Some(id) => vec![id.clone()],
            None => Self::order(&self.inner.preference, requirement.tier),
        };
        let failures = self.failures().clone();
        let mut skipped = Vec::new();
        let mut chosen: Option<Arc<dyn ModelProvider>> = None;
        for entry in &order {
            for provider in self.inner.providers.iter().filter(|provider| Self::matches(entry, &provider.id())) {
                if !provider.capabilities().is_superset(requirement.capabilities) {
                    if chosen.is_none() {
                        skipped.push(provider.id().0);
                    }
                    continue;
                }
                if requirement.provider_id.is_none()
                    && let Some(state) = failures.get(&provider.id())
                    && state.count >= 2
                    && let Some(until) = state.unhealthy_until
                    && until > now
                {
                    if chosen.is_none() {
                        skipped.push(format!("{}(down)", provider.id().0));
                    }
                    continue;
                }
                chosen = Some(provider.clone());
                break;
            }
            if chosen.is_some() {
                break;
            }
        }
        let Some(provider) = chosen else {
            let message = if requirement.capabilities.contains(ModelCapabilities::LOCAL) {
                "No on-device model supports this request. Set up a compatible model in Settings, then try again. No remote model was used."
            } else {
                "The selected model is unavailable or cannot handle this request. Check its connection and capabilities in Settings."
            };
            return Err(ModelProviderError::new(ModelProviderErrorKind::NotConfigured, "router", message).into());
        };
        let explanation = if skipped.is_empty() {
            provider.display_name()
        } else {
            let full = format!("{} — skipped {}", provider.display_name(), skipped.join(", "));
            full.graphemes(true).take(80).collect()
        };
        Ok(RouteDecision {
            provider: Arc::new(HealthReportingProvider { base: provider, router: self.clone() }),
            explanation,
        })
    }

    pub fn report_failure(&self, id: &ProviderId) {
        let now = (self.inner.clock)();
        let mut failures = self.failures();
        let count = failures.get(id).map_or(0, |state| state.count) + 1;
        failures.insert(id.clone(), Failure { count, unhealthy_until: (count >= 2).then(|| now.adding(60.0)) });
    }

    pub fn report_success(&self, id: &ProviderId) {
        self.failures().remove(id);
    }

    pub fn is_healthy(&self, id: &ProviderId) -> bool {
        let state = self.failures().get(id).copied();
        match state {
            Some(Failure { count, unhealthy_until: Some(until) }) if count >= 2 => until <= (self.inner.clock)(),
            _ => true,
        }
    }

    pub fn order(preference: &[ProviderId], tier: ModelTier) -> Vec<ProviderId> {
        let defaults = if tier == ModelTier::Fast { Self::fast_order() } else { Self::deep_order() };
        let mut seen = HashSet::new();
        preference.iter().chain(defaults.iter()).filter(|id| seen.insert((*id).clone())).cloned().collect()
    }

    pub fn matches(entry: &ProviderId, provider_id: &ProviderId) -> bool {
        provider_id == entry || provider_id.0.starts_with(&format!("{}.", entry.0))
    }
}

struct HealthReportingProvider {
    base: Arc<dyn ModelProvider>,
    router: ProviderRouter,
}

impl HealthReportingProvider {
    fn wrap(&self, mut base: EventStream) -> EventStream {
        let router = self.router.clone();
        let id = self.base.id();
        event_stream(move |sink| async move {
            let mut finished = false;
            while let Some(event) = base.next().await {
                match event {
                    Ok(event) => {
                        if matches!(event, ModelEvent::Done(_)) {
                            finished = true;
                        }
                        sink.send(event);
                    }
                    Err(BrainError::Cancelled) => return Err(BrainError::Cancelled),
                    Err(error) => {
                        router.report_failure(&id);
                        return Err(error);
                    }
                }
            }
            if finished {
                router.report_success(&id);
            } else if !crate::cancel::is_cancelled() {
                router.report_failure(&id);
            }
            Ok(())
        })
    }
}

#[async_trait]
impl ModelProvider for HealthReportingProvider {
    fn id(&self) -> ProviderId {
        self.base.id()
    }
    fn display_name(&self) -> String {
        self.base.display_name()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.base.capabilities()
    }
    fn executes_tools(&self) -> bool {
        self.base.executes_tools()
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        self.wrap(self.base.stream(request))
    }
    fn stream_with_tools(&self, request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        self.wrap(self.base.stream_with_tools(request, execute_tool))
    }
    async fn warm(&self) {
        self.base.warm().await
    }
    fn prepare(&self, request: &ModelRequest) {
        self.base.prepare(request)
    }
    async fn context_window(&self, tier: ModelTier) -> Result<Option<i64>, BrainError> {
        self.base.context_window(tier).await
    }
}
