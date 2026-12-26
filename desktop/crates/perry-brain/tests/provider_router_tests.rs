mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use common::drain;
use futures::StreamExt;
use perry_brain::error::BrainError;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ModelTier, ProviderId, ToolExecutionHandler,
};
use perry_brain::router::provider_router::{ProviderRouter, RouteRequirement};
use perry_core::Date;

const VISION: ModelCapabilities = ModelCapabilities::VISION;
const TOOLS: ModelCapabilities = ModelCapabilities::TOOLS;
const STREAMING: ModelCapabilities = ModelCapabilities::STREAMING;
const LOCAL: ModelCapabilities = ModelCapabilities::LOCAL;

fn id(raw: &str) -> ProviderId {
    ProviderId::new(raw)
}

struct StubProvider {
    id: ProviderId,
    capabilities: ModelCapabilities,
}

fn stub(raw: &str, capabilities: ModelCapabilities) -> Arc<dyn ModelProvider> {
    Arc::new(StubProvider { id: id(raw), capabilities })
}

#[async_trait]
impl ModelProvider for StubProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }
    fn display_name(&self) -> String {
        self.id.0.clone()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.capabilities
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::empty())
    }
    async fn warm(&self) {}
}

struct ScriptableProvider {
    id: ProviderId,
    capabilities: ModelCapabilities,
    script: Mutex<(Vec<ModelEvent>, Option<BrainError>)>,
}

impl ScriptableProvider {
    fn new(raw: &str, capabilities: ModelCapabilities, error: Option<BrainError>) -> Arc<Self> {
        Arc::new(Self {
            id: id(raw),
            capabilities,
            script: Mutex::new((vec![ModelEvent::Done(ModelStopReason::EndTurn)], error)),
        })
    }

    fn set(&self, events: Vec<ModelEvent>, error: Option<BrainError>) {
        *self.script.lock().unwrap() = (events, error);
    }
}

#[async_trait]
impl ModelProvider for ScriptableProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }
    fn display_name(&self) -> String {
        "Scriptable".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.capabilities
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        let (events, error) = self.script.lock().unwrap().clone();
        Box::pin(futures::stream::iter(events.into_iter().map(Ok).chain(error.map(Err))))
    }
    async fn warm(&self) {}
}

struct HangingProvider {
    id: ProviderId,
    capabilities: ModelCapabilities,
}

#[async_trait]
impl ModelProvider for HangingProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }
    fn display_name(&self) -> String {
        "Hanging".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.capabilities
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::pending())
    }
    async fn warm(&self) {}
}

struct ScriptableToolProvider {
    id: ProviderId,
    capabilities: ModelCapabilities,
}

#[async_trait]
impl ModelProvider for ScriptableToolProvider {
    fn id(&self) -> ProviderId {
        self.id.clone()
    }
    fn display_name(&self) -> String {
        "Scriptable tools".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.capabilities
    }
    fn executes_tools(&self) -> bool {
        true
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::iter([Ok(ModelEvent::Done(ModelStopReason::EndTurn))]))
    }
    fn stream_with_tools(&self, request: ModelRequest, _execute_tool: ToolExecutionHandler) -> EventStream {
        self.stream(request)
    }
    async fn warm(&self) {}
}

struct Clock(Arc<Mutex<Date>>);

impl Clock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Date::from_unix(1_800_000_000.0))))
    }

    fn advance(&self, seconds: f64) {
        let mut now = self.0.lock().unwrap();
        *now = now.adding(seconds);
    }

    fn router(&self, providers: Vec<Arc<dyn ModelProvider>>, preference: &[&str]) -> ProviderRouter {
        let now = self.0.clone();
        ProviderRouter::new(
            providers,
            preference.iter().map(|raw| id(raw)).collect(),
            Arc::new(move || *now.lock().unwrap()),
        )
    }
}

fn requirement(capabilities: ModelCapabilities, tier: ModelTier) -> RouteRequirement {
    RouteRequirement::new(capabilities, tier, None)
}

fn only(raw: &str, capabilities: ModelCapabilities) -> RouteRequirement {
    RouteRequirement::new(capabilities, ModelTier::Fast, Some(id(raw)))
}

fn request() -> ModelRequest {
    ModelRequest::new(vec![ModelMessage::User(vec![ModelContentPart::text("hi")])]).tier(ModelTier::Fast)
}

fn unavailable() -> BrainError {
    BrainError::Provider(ModelProviderError::new(ModelProviderErrorKind::Unavailable, id("openai"), "fixture"))
}

#[test]
fn test_fast_tier_prefers_open_ai_over_codex() {
    let router = Clock::new()
        .router(vec![stub("codex", VISION | TOOLS | STREAMING), stub("openai", VISION | TOOLS | STREAMING)], &[]);
    assert_eq!(router.route(&requirement(VISION, ModelTier::Fast)).unwrap().provider.id(), "openai");
}

#[test]
fn test_deep_tier_prefers_codex() {
    let router = Clock::new()
        .router(vec![stub("openai", VISION | TOOLS | STREAMING), stub("codex", VISION | TOOLS | STREAMING)], &[]);
    assert_eq!(router.route(&requirement(VISION, ModelTier::Deep)).unwrap().provider.id(), "codex");
}

#[test]
fn test_capability_filtering() {
    let router =
        Clock::new().router(vec![stub("apple", LOCAL | STREAMING), stub("openai", VISION | STREAMING)], &["apple"]);
    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "openai");
    assert!(decision.explanation.contains("apple"), "{}", decision.explanation);
}

#[test]
fn test_preference_beats_default_order() {
    let router =
        Clock::new().router(vec![stub("codex", VISION | STREAMING), stub("gemini", VISION | STREAMING)], &["gemini"]);
    assert_eq!(router.route(&requirement(VISION, ModelTier::Fast)).unwrap().provider.id(), "gemini");
}

#[test]
fn test_unhealthy_skipped_and_recovers() {
    let clock = Clock::new();
    let router = clock.router(vec![stub("openai", VISION | STREAMING), stub("gemini", VISION | STREAMING)], &[]);
    router.report_failure(&id("openai"));
    assert_eq!(router.route(&requirement(VISION, ModelTier::Fast)).unwrap().provider.id(), "openai");
    router.report_failure(&id("openai"));
    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "gemini");
    assert!(decision.explanation.contains("openai(down)"), "{}", decision.explanation);
    clock.advance(61.0);
    assert_eq!(router.route(&requirement(VISION, ModelTier::Fast)).unwrap().provider.id(), "openai");
}

#[test]
fn test_report_success_clears_health() {
    let router = Clock::new().router(vec![stub("openai", STREAMING)], &[]);
    router.report_failure(&id("openai"));
    router.report_failure(&id("openai"));
    router.report_success(&id("openai"));
    assert!(router.is_healthy(&id("openai")));
}

#[tokio::test]
async fn test_stream_outcomes_drive_provider_health() {
    let clock = Clock::new();
    let flaky = ScriptableProvider::new("openai", VISION | STREAMING, Some(unavailable()));
    let router = clock.router(vec![flaky.clone(), ScriptableProvider::new("gemini", VISION | STREAMING, None)], &[]);

    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "openai");
    assert!(drain(decision.provider.stream(request())).await.is_err(), "fixture must throw");

    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "openai");
    assert!(drain(decision.provider.stream(request())).await.is_err(), "fixture must throw");
    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "gemini");
    assert!(decision.explanation.contains("openai(down)"), "{}", decision.explanation);

    clock.advance(61.0);
    flaky.set(vec![ModelEvent::Done(ModelStopReason::EndTurn)], None);
    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "openai");
    drain(decision.provider.stream(request())).await.unwrap();
    flaky.set(Vec::new(), Some(unavailable()));
    assert!(drain(decision.provider.stream(request())).await.is_err(), "fixture must throw");
    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "openai", "a post-recovery single failure must not re-mark the provider down");
}

#[tokio::test]
async fn test_cancelled_stream_does_not_mark_provider_down() {
    let router =
        Clock::new().router(vec![Arc::new(HangingProvider { id: id("codex"), capabilities: VISION | STREAMING })], &[]);
    for _ in 0..2 {
        let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
        let mut stream = decision.provider.stream(request());
        let consumer = perry_brain::cancel::spawn(async move {
            tokio::select! {
                _ = async { while stream.next().await.is_some() {} } => {}
                _ = perry_brain::cancel::cancelled() => {}
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        consumer.cancel();
        consumer.join().await;
    }
    let decision = router.route(&requirement(VISION, ModelTier::Fast)).unwrap();
    assert_eq!(decision.provider.id(), "codex", "cancelling a turn must not count against provider health");
}

#[test]
fn test_health_wrap_keeps_tool_executing_conformance() {
    let router = Clock::new().router(
        vec![Arc::new(ScriptableToolProvider { id: id("openai"), capabilities: VISION | TOOLS | STREAMING })],
        &[],
    );
    assert!(router.route(&requirement(VISION | TOOLS, ModelTier::Fast)).unwrap().provider.executes_tools());
}

#[test]
fn test_no_qualifying_provider_throws() {
    let router = Clock::new().router(vec![stub("apple", STREAMING)], &[]);
    match router.route(&requirement(VISION, ModelTier::Fast)) {
        Err(BrainError::Provider(error)) => assert_eq!(error.kind, ModelProviderErrorKind::NotConfigured),
        other => panic!("expected notConfigured, got {:?}", other.map(|decision| decision.provider.id())),
    }
}

#[test]
fn test_local_sub_id_matches_local_order_entry() {
    let router = Clock::new().router(vec![stub("local.ollama", VISION | STREAMING)], &[]);
    assert_eq!(router.route(&requirement(VISION, ModelTier::Fast)).unwrap().provider.id(), "local.ollama");
}

#[test]
fn test_explicit_provider_cannot_fall_back_when_missing_or_incapable() {
    let router = Clock::new()
        .router(vec![stub("openai", VISION | TOOLS | STREAMING), stub("local.text", LOCAL | STREAMING)], &[]);
    let selected = router.route(&only("local.text", ModelCapabilities::NONE)).unwrap();
    assert_eq!(selected.provider.id(), "local.text");
    router.report_failure(&id("local.text"));
    router.report_failure(&id("local.text"));
    let again = router.route(&only("local.text", ModelCapabilities::NONE)).unwrap();
    assert_eq!(again.provider.id(), "local.text");
    for requirement in [
        only("missing", ModelCapabilities::NONE),
        only("local.text", VISION),
        RouteRequirement::new(LOCAL | VISION, ModelTier::Fast, None),
    ] {
        match router.route(&requirement) {
            Err(BrainError::Provider(error)) => {
                assert_eq!(error.kind, ModelProviderErrorKind::NotConfigured);
                let description = BrainError::Provider(error).to_string();
                assert!(description.contains("Settings"), "{description}");
                assert!(!description.contains("router:"), "{description}");
                if requirement.capabilities.contains(LOCAL) {
                    assert!(description.contains("No remote model was used"), "{description}");
                }
            }
            other => panic!(
                "A restricted request must not escape to OpenAI: {:?}",
                other.map(|decision| decision.provider.id())
            ),
        }
    }
}
