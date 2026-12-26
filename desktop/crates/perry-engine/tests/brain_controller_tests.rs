mod brain_support;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brain_support::{CapabilityTestTransport, CapturingTransport, GuideTransport, RECORDED};
use futures::StreamExt;
use perry_brain::codex::account::CodexAccountStatus;
use perry_brain::codex::provider::CodexAppServerProvider;
use perry_brain::error::BrainError;
use perry_brain::model_types::{
    ModelCapabilities, ModelMessage, ModelProviderErrorKind, ModelRequest, ModelTier, ProviderId,
};
use perry_brain::privacy::redacting_provider::RedactionVaults;
use perry_brain::prompt::prompt_assembler::PromptAssembler;
use perry_brain::router::local_server_discovery::{LocalModel, LocalServer};
use perry_brain::router::provider_router::RouteRequirement;
use perry_contract::state::brain::ModelChoice;
use perry_engine::brain::controller::{BrainController, BrainOptions, LocalCheckState, PrepareRequest};
use perry_engine::brain::profiles::{ModelProfile, ModelProfileStore};
use perry_engine::brain::runtimes::BYOK_VISION_KEYCHAIN_ACCOUNT;
use perry_engine::preferences;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSnapshot, Role};
use perry_guide::guide_plan::{
    GuideContext, GuideDecision, GuideError, GuideObservation, GuidePlanner, GuideProgress, Target,
};
use perry_platform::defaults::{Defaults, MemoryDefaults};
use serde_json::Value;
use url::Url;

fn custom_profile() -> ModelProfile {
    ModelProfile::new(Some("fixture".into()), "custom", "https://models.example.invalid/v1", "fixture", None, None)
}

fn openai_profile(model: &str) -> ModelProfile {
    ModelProfile::new(Some("openai".into()), "openai", "https://api.openai.com", model, None, None)
}

fn defaults_with(profile: &ModelProfile) -> Arc<MemoryDefaults> {
    let defaults = brain_support::defaults();
    let store = ModelProfileStore::new(defaults.as_ref());
    store.save(std::slice::from_ref(profile));
    store.set_active_id(Some(profile.id.clone()));
    defaults
}

fn credential_for(account: String, key: &'static str) -> perry_engine::brain::controller::ReadCredential {
    Arc::new(move |requested| Ok((requested == account).then(|| key.to_owned())))
}

fn codex_factory(provider: CodexAppServerProvider) -> perry_engine::brain::controller::CodexFactory {
    Arc::new(move || Some(provider.clone()))
}

fn assert_not_configured<T>(result: Result<T, BrainError>) {
    match result {
        Err(BrainError::Provider(error)) => assert_eq!(error.kind, ModelProviderErrorKind::NotConfigured),
        Err(other) => panic!("expected a not-configured error, got {other}"),
        Ok(_) => panic!("expected a not-configured error"),
    }
}

fn ollama(name: &str, revision: Option<String>) -> LocalModel {
    LocalModel::new(LocalServer::Ollama, Url::parse("http://127.0.0.1:11434").unwrap(), name, revision)
}

fn requirement(capabilities: ModelCapabilities, tier: ModelTier) -> RouteRequirement {
    RouteRequirement::new(capabilities, tier, None)
}

async fn stream_until_recorded(brain_provider: Arc<dyn perry_brain::model_types::ModelProvider>, tier: ModelTier) {
    send_until_recorded(brain_provider, "Test", tier).await;
}

async fn send_until_recorded(
    brain_provider: Arc<dyn perry_brain::model_types::ModelProvider>,
    text: &str,
    tier: ModelTier,
) {
    let mut events = brain_provider.stream(ModelRequest::new(vec![ModelMessage::user_text(text)]).tier(tier));
    loop {
        match events.next().await {
            Some(Ok(_)) => continue,
            Some(Err(error)) => {
                assert!(
                    error.to_string().contains(RECORDED),
                    "Expected the recording transport to stop the request: {error}"
                );
                return;
            }
            None => panic!("Expected the recording transport to stop the request"),
        }
    }
}

fn guide_observation(image: Option<Vec<u8>>) -> GuideObservation {
    let mut observation = GuideObservation::new(AXSnapshot::new(
        "fixture.editor",
        "Synthetic document",
        vec![
            AXElement::new("save", Role::Button, Some("Save"), AXElementFrame::new(10.0, 10.0, 80.0, 30.0), true),
            AXElement::new("delete", Role::Button, Some("Delete"), AXElementFrame::new(100.0, 10.0, 80.0, 30.0), true),
        ],
    ));
    observation.screenshot_data = image;
    observation.screenshot_mime_type = "image/png".into();
    observation
}

#[tokio::test]
async fn test_erased_model_preference_reloads_without_recreating_stored_data() {
    let defaults = brain_support::defaults();
    let brain = brain_support::brain(defaults.clone());
    brain.set_model_choice(ModelChoice::Local);
    brain.close_admission();
    brain.set_model_choice(ModelChoice::Direct);
    assert_eq!(defaults.object(preferences::MODEL_CHOICE.key), Some(Value::String("local".into())));
    brain.stop_setup().await;
    defaults.remove(preferences::MODEL_CHOICE.key);
    brain.reload_preferences();
    brain.reopen_admission();
    assert_eq!(brain.model_choice(), ModelChoice::ChatGpt);
    assert_eq!(defaults.object(preferences::MODEL_CHOICE.key), None);
}

#[tokio::test]
async fn test_maintenance_rejects_routes_and_drops_discovery_from_before_reset() {
    let model = ollama("fixture", None);
    let suspend = Arc::new(AtomicBool::new(true));
    let pending: Arc<Mutex<Option<tokio::sync::oneshot::Sender<Vec<LocalModel>>>>> = Arc::default();
    let started = Arc::new(tokio::sync::Notify::new());
    let mut options = brain_support::options(brain_support::defaults());
    options.read_credential = Arc::new(|_| Ok(None));
    options.discover_local_models = Some({
        let (suspend, pending, started, model) = (suspend.clone(), pending.clone(), started.clone(), model.clone());
        Arc::new(move || {
            let (suspend, pending, started, model) = (suspend.clone(), pending.clone(), started.clone(), model.clone());
            Box::pin(async move {
                if suspend.load(Ordering::SeqCst) {
                    let (sender, receiver) = tokio::sync::oneshot::channel();
                    *pending.lock().unwrap() = Some(sender);
                    started.notify_one();
                    return receiver.await.unwrap_or_default();
                }
                vec![model]
            })
        })
    });
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Local);
    let old_router = brain.router(&[], None).unwrap();
    let refresh = tokio::spawn({
        let brain = brain.clone();
        async move { brain.refresh().await }
    });
    tokio::time::timeout(Duration::from_secs(2), started.notified()).await.expect("Discovery suspended");
    brain.close_admission();
    assert!(matches!(brain.router(&[], None), Err(BrainError::Cancelled)));
    brain.stop_setup().await;
    brain.reopen_admission();
    let sender = pending.lock().unwrap().take().unwrap();
    let _ = sender.send(vec![model.clone()]);
    refresh.await.unwrap();
    assert!(brain.local_models().is_empty());
    assert_eq!(brain.account(), CodexAccountStatus::Unknown);
    assert!(!Arc::ptr_eq(&brain.router(&[], None).unwrap(), &old_router));
    suspend.store(false, Ordering::SeqCst);
    brain.refresh().await;
    assert_eq!(brain.local_models(), [model]);
}

#[tokio::test]
async fn test_maintenance_joins_browser_sign_in_before_its_home_is_removed() {
    let parent = brain_support::temp_dir();
    let root = parent.path().join("root");
    let (provider, _process, _log) = brain_support::fake_codex(&root, "b");
    let retained: Arc<Mutex<Option<CodexAppServerProvider>>> = Arc::new(Mutex::new(Some(provider)));
    let opened = Arc::new(tokio::sync::Notify::new());
    let mut options = brain_support::options(brain_support::defaults());
    options.codex_factory = {
        let retained = retained.clone();
        Some(Arc::new(move || retained.lock().unwrap().clone()))
    };
    options.open_authentication_url = {
        let opened = opened.clone();
        Arc::new(move |url: &Url| {
            assert_eq!(url.host_str(), Some("example.invalid"));
            opened.notify_one();
            true
        })
    };
    let brain = BrainController::new(options);
    let completions: Arc<Mutex<Vec<bool>>> = Arc::default();
    brain.sign_in_with_chat_gpt({
        let completions = completions.clone();
        Box::new(move |succeeded| completions.lock().unwrap().push(succeeded))
    });
    tokio::time::timeout(Duration::from_secs(5), opened.notified()).await.expect("Sign-in reached browser handoff");
    assert!(brain.is_signing_in());
    brain.stop_setup().await;
    assert!(!brain.is_signing_in());
    assert!(completions.lock().unwrap().is_empty());
    assert_eq!(brain.sign_in_error(), None);
    *retained.lock().unwrap() = None;
    std::fs::remove_dir_all(&root).unwrap();
    brain.reopen_admission();
    brain.refresh().await;
    assert_eq!(brain.account(), CodexAccountStatus::Unknown);
    assert!(!root.exists());
}

#[tokio::test]
async fn test_chat_gpt_with_no_codex_to_ask_routes_to_no_brain() {
    let brain = BrainController::new(brain_support::options(brain_support::defaults()));
    brain.refresh().await;
    assert_eq!(brain.account(), CodexAccountStatus::Unknown);
    match brain.route(requirement(ModelCapabilities::STREAMING, ModelTier::Deep)).await {
        Ok(_) => panic!("ChatGPT with no account must not route"),
        Err(BrainError::Provider(error)) => assert_eq!(error.message, PromptAssembler::NO_BRAIN_ANSWER),
        Err(other) => panic!("Expected the no-brain answer, got {other}"),
    }
    brain.stop_setup().await;
}

#[tokio::test]
async fn test_signed_out_chat_gpt_routes_to_no_brain() {
    let root = brain_support::temp_dir();
    let (provider, _process, _log) = brain_support::fake_codex(root.path(), "a");
    let mut options = brain_support::options(brain_support::defaults());
    options.codex_factory = Some(codex_factory(provider));
    let brain = BrainController::new(options);
    brain.refresh().await;
    assert_eq!(brain.account(), CodexAccountStatus::SignedOut);
    match brain.route(requirement(ModelCapabilities::STREAMING, ModelTier::Deep)).await {
        Ok(_) => panic!("A signed-out ChatGPT choice must not route"),
        Err(BrainError::Provider(error)) => assert_eq!(error.message, PromptAssembler::NO_BRAIN_ANSWER),
        Err(other) => panic!("Expected the no-brain answer, got {other}"),
    }
    brain.stop_setup().await;
}

#[tokio::test]
async fn test_maintenance_retires_provider_while_account_refresh_is_initializing() {
    let root = brain_support::temp_dir();
    let (provider, process, log) = brain_support::fake_codex(root.path(), "blocked-initialize");
    let retained: Arc<Mutex<Option<CodexAppServerProvider>>> = Arc::new(Mutex::new(Some(provider)));
    let mut options = brain_support::options(brain_support::defaults());
    options.read_credential = Arc::new(|_| Ok(None));
    options.codex_factory = {
        let retained = retained.clone();
        Some(Arc::new(move || retained.lock().unwrap().clone()))
    };
    let brain = BrainController::new(options);
    let refresh = tokio::spawn({
        let brain = brain.clone();
        async move { brain.refresh().await }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !std::fs::read_to_string(&log).is_ok_and(|text| text.contains("blocked_pid")) {
        if Instant::now() >= deadline {
            process.terminate().await;
            refresh.await.unwrap();
            panic!("Fixture did not enter initialization");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    brain.stop_setup().await;
    refresh.await.unwrap();
    *retained.lock().unwrap() = None;
    brain.reopen_admission();
    assert_eq!(brain.account(), CodexAccountStatus::Unknown);
    assert!(!brain.is_signing_in());
    assert_eq!(brain.sign_in_error(), None);
    match process.connection().await {
        Err(BrainError::Cancelled) => {}
        Err(other) => panic!("The previous provider must stay retired, got {other}"),
        Ok(_) => panic!("The previous provider must stay retired"),
    }
}

#[tokio::test]
async fn test_guide_uses_selected_provider_and_validates_both_presentations() {
    let transport = Arc::new(GuideTransport::new(vec![
        (r#"{"step":{"instruction":"Click Save","target":"save"}}"#, Some("stop")),
        (r#"{"steps":[{"instruction":"Click Save","target":"save"}]}"#, Some("stop")),
    ]));
    let mut profile = custom_profile();
    profile.model = "first-model".into();
    let mut options = brain_support::options(defaults_with(&profile));
    options.read_credential = credential_for(profile.key_account.clone(), "fixture-key");
    options.transport = transport.clone();
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Direct);
    let prepare: PrepareRequest = Arc::new(|_, mut request: ModelRequest| {
        request.messages.insert(0, ModelMessage::assistant("Prior conversation: Orchid document", Vec::new()));
        Box::pin(async move { Ok(request) })
    });
    let planner = brain.make_guide_planner(None, Some(prepare));
    let image = b"synthetic image fixture".to_vec();
    let observation = guide_observation(Some(image.clone()));
    let decision = planner
        .next_step("Save this document", &observation, &GuideProgress::default(), &GuideContext::empty())
        .await
        .unwrap();
    let GuideDecision::Step(step) = decision else { panic!("Expected grounded step") };
    assert_eq!(step.target, Target::AxElement { stable_id: "save".into() });
    profile.model = "second-model".into();
    brain.add_profile(profile, None).unwrap();
    let path = planner.visible_path("Save this document", &observation, &GuideContext::empty()).await.unwrap();
    assert_eq!(
        path.iter().map(|step| step.target.clone()).collect::<Vec<_>>(),
        [Target::AxElement { stable_id: "save".into() }]
    );
    let requests = transport.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    let payloads: Vec<_> = requests.iter().map(|request| request.body_json().unwrap()).collect();
    assert_eq!(
        payloads.iter().filter_map(|payload| payload.get("model").and_then(|model| model.as_str())).collect::<Vec<_>>(),
        ["first-model", "second-model"]
    );
    assert!(requests.iter().all(|request| request.url.host_str() == Some("models.example.invalid")));
    assert!(payloads.iter().all(|payload| payload.get("tools").is_none()));
    let sent = String::from_utf8(requests[0].body.clone().unwrap()).unwrap();
    assert!(sent.contains(&perry_brain::providers::base64(&image)));
    assert!(sent.contains("Prior conversation: Orchid document"));
}

#[tokio::test]
async fn test_guide_rejects_incomplete_and_ungrounded_responses() {
    let valid = r#"{"step":{"instruction":"Click Save","target":"save"}}"#;
    let long = "x".repeat(65_537);
    let responses: [(&str, Option<&str>); 4] = [
        (valid, Some("length")),
        (valid, None),
        (r#"{"step":{"instruction":"Invented control","target":"missing"}}"#, Some("stop")),
        (&long, Some("stop")),
    ];
    for response in responses {
        let profile = custom_profile();
        let mut options = brain_support::options(defaults_with(&profile));
        options.read_credential = credential_for(profile.key_account.clone(), "fixture-key");
        options.transport = Arc::new(GuideTransport::new(vec![response]));
        let brain = BrainController::new(options);
        brain.set_model_choice(ModelChoice::Direct);
        let result = brain
            .make_guide_planner(None, None)
            .next_step("Save", &guide_observation(None), &GuideProgress::default(), &GuideContext::empty())
            .await;
        match result {
            Ok(_) => panic!("Incomplete or ungrounded guidance must fail"),
            Err(GuideError::Planner(_)) => {}
            Err(GuideError::Other(error)) => {
                assert!(
                    matches!(error.downcast_ref::<BrainError>(), Some(BrainError::Provider(_))),
                    "Expected a provider error, got {error}"
                );
            }
            Err(GuideError::Cancelled) => panic!("Expected a provider or planner error"),
        }
    }
}

struct GuideAnswer;

#[async_trait::async_trait]
impl perry_brain::model_types::ModelProvider for GuideAnswer {
    fn id(&self) -> ProviderId {
        ProviderId::new("lab.scripted")
    }
    fn display_name(&self) -> String {
        "Lab".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::VISION | ModelCapabilities::STREAMING
    }
    fn stream(&self, _request: ModelRequest) -> perry_brain::model_types::EventStream {
        Box::pin(futures::stream::iter([
            Ok(perry_brain::model_types::ModelEvent::TextDelta(
                r#"{"step":{"instruction":"Click Save.","target":"save"}}"#.into(),
            )),
            Ok(perry_brain::model_types::ModelEvent::Done(perry_brain::model_types::ModelStopReason::EndTurn)),
        ]))
    }
    async fn warm(&self) {}
}

#[tokio::test]
async fn test_guide_answers_through_the_launch_model_when_the_brain_has_no_route() {
    let mut options = brain_support::options(brain_support::defaults());
    options.read_credential = Arc::new(|_| Ok(None));
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Local);
    let observation = guide_observation(None);
    let planner = brain.make_guide_planner_with(None, None, Some(Arc::new(GuideAnswer)));
    let decision = planner.next_step("Save", &observation, &GuideProgress::default(), &GuideContext::empty()).await;
    match decision {
        Ok(GuideDecision::Step(step)) => assert_eq!(step.target, Target::AxElement { stable_id: "save".into() }),
        other => panic!("Expected the launch model's step, got {other:?}"),
    }
}

#[tokio::test]
async fn test_guide_does_not_escape_unavailable_local_choice() {
    let mut options = brain_support::options(brain_support::defaults());
    options.read_credential = Arc::new(|_| panic!("Local Guide must not read remote credentials"));
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Local);
    let result = brain
        .make_guide_planner(None, None)
        .next_step("Save", &guide_observation(None), &GuideProgress::default(), &GuideContext::empty())
        .await;
    match result {
        Ok(_) => panic!("No verified local vision model is available"),
        Err(GuideError::Other(error)) => match error.downcast_ref::<BrainError>() {
            Some(BrainError::Provider(error)) => assert_eq!(error.kind, ModelProviderErrorKind::NotConfigured),
            _ => panic!("Expected a not-configured error, got {error}"),
        },
        Err(other) => panic!("Expected a not-configured error, got {other}"),
    }
}

#[tokio::test]
#[ignore = "uses the signed-in ChatGPT account; set PERRY_LIVE_CHATGPT_TESTS=1 and PERRY_LIVE_CODEX_RESOURCES"]
async fn test_live_chat_gpt_guide_uses_grounded_synthetic_control() {
    if std::env::var("PERRY_LIVE_CHATGPT_TESTS").as_deref() != Ok("1") {
        return;
    }
    let mut options = BrainOptions::new(
        Arc::new(MemoryDefaults::default()),
        perry_core::keychain_store::KeychainStore::new(
            "dev.perry.keys",
            Arc::new(perry_platform::testing::MemorySecretStore::default()),
        ),
    );
    options.read_credential = Arc::new(|_| panic!("ChatGPT Guide must not use BYOK credentials"));
    options.resources = std::env::var_os("PERRY_LIVE_CODEX_RESOURCES").map(Into::into);
    options.support_directory = dirs_support();
    let brain = BrainController::new(options);
    let decision = brain
        .make_guide_planner(None, None)
        .next_step(
            "Show the single button to save this synthetic document. Do not delete it.",
            &guide_observation(None),
            &GuideProgress::default(),
            &GuideContext::empty(),
        )
        .await
        .unwrap();
    let GuideDecision::Step(step) = decision else { panic!("Expected a grounded Save instruction") };
    assert_eq!(step.target, Target::AxElement { stable_id: "save".into() });
}

fn dirs_support() -> Option<std::path::PathBuf> {
    std::env::var_os("PERRY_LIVE_SUPPORT_DIRECTORY").map(Into::into)
}

#[tokio::test]
async fn test_discovered_vision_name_cannot_enable_unverified_screen_access() {
    let mut options = brain_support::options(brain_support::defaults());
    options.read_credential = Arc::new(|_| Ok(None));
    options.discover_local_models = Some(Arc::new(|| Box::pin(async { vec![ollama("vision-model", None)] })));
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Local);
    brain.refresh().await;
    assert_eq!(brain.local_models().len(), 1);
    assert_not_configured(brain.route(requirement(ModelCapabilities::VISION, ModelTier::Fast)).await);
}

#[tokio::test]
async fn test_only_passed_local_capabilities_route_and_changed_revision_invalidates_them() {
    let revision = Arc::new(Mutex::new("first-revision".to_owned()));
    let mut options = brain_support::options(brain_support::defaults());
    options.read_credential = Arc::new(|_| Ok(None));
    options.transport = Arc::new(CapabilityTestTransport);
    options.discover_local_models = Some({
        let revision = revision.clone();
        Arc::new(move || {
            let revision = revision.lock().unwrap().clone();
            Box::pin(async move { vec![ollama("test-model", Some(revision))] })
        })
    });
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Local);
    brain.refresh().await;
    let model = brain.local_models().first().cloned().unwrap();
    brain.check_local_model(&model);
    let deadline = Instant::now() + Duration::from_secs(5);
    while brain.local_check(&model.id()) == Some(LocalCheckState::Checking) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let Some(LocalCheckState::Checked(_, result)) = brain.local_check(&model.id()) else {
        panic!("Expected a completed capability check")
    };
    assert_eq!(result.capabilities(), ModelCapabilities::STREAMING | ModelCapabilities::TOOLS);
    let routed = brain.route(requirement(ModelCapabilities::TOOLS, ModelTier::Fast)).await.unwrap();
    assert_eq!(routed.provider.id(), model.id());
    assert_not_configured(brain.route(requirement(ModelCapabilities::VISION, ModelTier::Fast)).await);

    *revision.lock().unwrap() = "replaced-revision".into();
    brain.refresh().await;
    assert_eq!(brain.local_check(&model.id()), None);
    assert_not_configured(brain.route(requirement(ModelCapabilities::TOOLS, ModelTier::Fast)).await);
}

#[tokio::test]
async fn test_chat_gpt_is_the_default_without_reading_other_credentials() {
    let root = brain_support::temp_dir();
    let reads = Arc::new(AtomicUsize::new(0));
    let mut options = brain_support::options(brain_support::defaults());
    options.read_credential = {
        let reads = reads.clone();
        Arc::new(move |_| {
            reads.fetch_add(1, Ordering::SeqCst);
            Err(BrainError::other("You don’t have permission to view it."))
        })
    };
    options.codex_factory = Some(codex_factory(brain_support::idle_codex(root.path())));
    let brain = BrainController::new(options);
    for tier in [ModelTier::Fast, ModelTier::Deep] {
        let decision =
            brain.route(requirement(ModelCapabilities::VISION | ModelCapabilities::TOOLS, tier)).await.unwrap();
        assert_eq!(decision.provider.id().as_str(), ProviderId::CODEX);
    }
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_local_choice_persists_and_never_escapes_to_chat_gpt() {
    let root = brain_support::temp_dir();
    let defaults = brain_support::defaults();
    let mut options = brain_support::options(defaults.clone());
    options.codex_factory = Some(codex_factory(brain_support::idle_codex(root.path())));
    options.read_credential = Arc::new(|_| panic!("Local selection must not read remote credentials"));
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Local);
    match brain.route(requirement(ModelCapabilities::TOOLS | ModelCapabilities::VISION, ModelTier::Deep)).await {
        Ok(decision) => assert!(decision.provider.capabilities().contains(ModelCapabilities::LOCAL)),
        Err(BrainError::Provider(error)) => assert_eq!(error.kind, ModelProviderErrorKind::NotConfigured),
        Err(other) => panic!("Expected a local route or not-configured, got {other}"),
    }
    let restored = brain_support::brain(defaults.clone());
    assert_eq!(restored.model_choice(), ModelChoice::Local);
    defaults.set_object(preferences::MODEL_CHOICE.key, Value::String("unknown-choice".into()));
    let unreadable_choice = brain_support::brain(defaults);
    assert_eq!(
        unreadable_choice.model_choice(),
        ModelChoice::Local,
        "An unrecognized setting must not select a remote provider"
    );
}

#[tokio::test]
async fn test_custom_provider_receives_only_its_configured_endpoint_and_model() {
    let transport = Arc::new(CapturingTransport::default());
    let mut profile = custom_profile();
    profile.model = "custom-test-model".into();
    let mut options = brain_support::options(defaults_with(&profile));
    options.read_credential = credential_for(profile.key_account.clone(), "custom-test-key");
    options.transport = transport.clone();
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Direct);
    let decision =
        brain.route(requirement(ModelCapabilities::VISION | ModelCapabilities::TOOLS, ModelTier::Fast)).await.unwrap();
    assert_eq!(decision.provider.id().as_str(), "custom");
    stream_until_recorded(decision.provider, ModelTier::Fast).await;
    let requests = transport.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.url.as_str(), "https://models.example.invalid/v1/chat/completions");
    assert_eq!(request.body_json().unwrap().get("model").and_then(|model| model.as_str()), Some("custom-test-model"));
    assert_eq!(request.header("Authorization"), Some("Bearer custom-test-key"));
}

#[tokio::test]
async fn test_repeated_routing_retains_health_until_credentials_change() {
    let root = brain_support::temp_dir();
    let credential: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(Some("test-key-one".into())));
    let profile = openai_profile("gpt-5-mini");
    let mut options = brain_support::options(defaults_with(&profile));
    options.read_credential = {
        let (credential, account) = (credential.clone(), profile.key_account.clone());
        Arc::new(move |requested| Ok(if requested == account { credential.lock().unwrap().clone() } else { None }))
    };
    options.codex_factory = Some(codex_factory(brain_support::idle_codex(root.path())));
    let brain = BrainController::new(options);
    let openai = ProviderId::new(ProviderId::OPENAI);
    let first = brain.router(&[], None).unwrap();
    first.report_failure(&openai);
    first.report_failure(&openai);
    let repeated = brain.router(&[], None).unwrap();
    assert!(Arc::ptr_eq(&first, &repeated));
    assert!(!repeated.is_healthy(&openai));

    *credential.lock().unwrap() = Some("test-key-two".into());
    let replacement = brain.router(&[], None).unwrap();
    assert!(!Arc::ptr_eq(&replacement, &first));
    let refreshed = replacement.route(&requirement(ModelCapabilities::VISION, ModelTier::Fast)).unwrap();
    assert_eq!(refreshed.provider.id(), openai);
    assert!(replacement.is_healthy(&openai));

    *credential.lock().unwrap() = None;
    let removed = brain.router(&[], None).unwrap();
    assert!(!Arc::ptr_eq(&removed, &replacement));
    let after_removal = removed.route(&requirement(ModelCapabilities::VISION, ModelTier::Fast)).unwrap();
    assert_ne!(after_removal.provider.id(), openai);
}

#[tokio::test]
async fn test_configured_model_changes_reach_the_next_request() {
    let transport = Arc::new(CapturingTransport::default());
    let mut profile = openai_profile("configured-model-one");
    let mut options = brain_support::options(defaults_with(&profile));
    options.read_credential = credential_for(profile.key_account.clone(), "test-legacy-key");
    options.transport = transport.clone();
    let brain = BrainController::new(options);
    let openai = ProviderId::new(ProviderId::OPENAI);
    let first = brain.router(std::slice::from_ref(&openai), None).unwrap();
    let first_provider = first.route(&requirement(ModelCapabilities::NONE, ModelTier::Deep)).unwrap().provider;
    stream_until_recorded(first_provider, ModelTier::Deep).await;
    profile.model = "configured-model-two".into();
    brain.add_profile(profile, None).unwrap();
    let second = brain.router(std::slice::from_ref(&openai), None).unwrap();
    assert!(!Arc::ptr_eq(&first, &second));
    let second_provider = second.route(&requirement(ModelCapabilities::NONE, ModelTier::Fast)).unwrap().provider;
    stream_until_recorded(second_provider, ModelTier::Fast).await;
    let requests = transport.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests
            .iter()
            .filter_map(|request| request.body_json()?.get("model")?.as_str().map(str::to_owned))
            .collect::<Vec<_>>(),
        ["configured-model-one", "configured-model-two"]
    );
    assert_eq!(
        requests.iter().map(|request| request.header("Authorization")).collect::<Vec<_>>(),
        [Some("Bearer test-legacy-key"), Some("Bearer test-legacy-key")]
    );
}

#[test]
fn test_unreadable_credential_does_not_silently_select_another_provider() {
    let mut options = brain_support::options(defaults_with(&custom_profile()));
    options.read_credential = Arc::new(|_| Err(BrainError::other("You don’t have permission to view it.")));
    let brain = BrainController::new(options);
    assert!(brain.router(&[], None).is_err());
}

#[test]
fn test_legacy_single_endpoint_migrates_into_the_active_profile() {
    let defaults = brain_support::defaults();
    defaults.set_object(preferences::BYOK_VISION_ENDPOINT.key, Value::String("https://api.groq.com/openai/v1".into()));
    defaults.set_object(preferences::BYOK_VISION_MODEL.key, Value::String("llama-fixture".into()));
    let brain = brain_support::brain(defaults.clone());
    let profile = brain.active_profile().unwrap();
    assert_eq!(profile.preset_id, "groq");
    assert_eq!(profile.model, "llama-fixture");
    assert_eq!(profile.key_account, BYOK_VISION_KEYCHAIN_ACCOUNT);
    assert_eq!(ModelProfileStore::new(defaults.as_ref()).load(), [profile]);
}

#[test]
fn test_talk_tier_uses_the_profile_fast_model() {
    let profile = ModelProfile::new(None, "groq", "https://api.groq.com/openai", "big", Some("small"), None);
    assert_eq!(profile.models().model(ModelTier::Fast), "small");
    assert_eq!(profile.models().model(ModelTier::Deep), "big");
    assert_eq!(
        ModelProfile::new(None, "groq", profile.base_url.clone(), "big", None, None).models().model(ModelTier::Fast),
        "big"
    );
}

#[test]
fn removing_a_profile_keeps_a_key_another_profile_still_uses() {
    let defaults = brain_support::defaults();
    let deleted: Arc<Mutex<Vec<String>>> = Arc::default();
    let mut options = brain_support::options(defaults);
    options.delete_credential = {
        let deleted = deleted.clone();
        Arc::new(move |account| {
            deleted.lock().unwrap().push(account.to_owned());
            Ok(())
        })
    };
    let brain = BrainController::new(options);
    let shared =
        ModelProfile::new(Some("one".into()), "openai", "https://api.openai.com", "a", None, Some("shared".into()));
    let other =
        ModelProfile::new(Some("two".into()), "openai", "https://api.openai.com", "b", None, Some("shared".into()));
    brain.add_profile(shared.clone(), None).unwrap();
    brain.add_profile(other.clone(), None).unwrap();
    brain.remove_profile(&shared).unwrap();
    assert!(deleted.lock().unwrap().is_empty());
    brain.remove_profile(&other).unwrap();
    assert_eq!(*deleted.lock().unwrap(), ["shared"]);
}

async fn sent_to_custom_provider(hide_personal_details: bool) -> String {
    let transport = Arc::new(CapturingTransport::default());
    let profile = custom_profile();
    let defaults = defaults_with(&profile);
    preferences::HIDE_PERSONAL_DETAILS.set(defaults.as_ref(), hide_personal_details);
    let mut options = brain_support::options(defaults);
    options.read_credential = credential_for(profile.key_account.clone(), "custom-test-key");
    options.transport = transport.clone();
    let brain = BrainController::new(options);
    brain.set_redaction_vaults(Some(Arc::new(RedactionVaults::new(Arc::new(Vec::new)))));
    brain.set_model_choice(ModelChoice::Direct);
    let decision = brain.route(requirement(ModelCapabilities::NONE, ModelTier::Fast)).await.unwrap();
    send_until_recorded(decision.provider, "Email sam@example.com for me", ModelTier::Fast).await;
    let requests = transport.requests.lock().unwrap().clone();
    String::from_utf8(requests[0].body.clone().unwrap()).unwrap()
}

#[tokio::test]
async fn cloud_routes_hide_personal_details_only_when_the_setting_is_on() {
    let hidden = sent_to_custom_provider(true).await;
    assert!(!hidden.contains("sam@example.com"), "{hidden}");
    assert!(hidden.contains("⟨EMAIL_1⟩"), "{hidden}");
    let shown = sent_to_custom_provider(false).await;
    assert!(shown.contains("sam@example.com"), "{shown}");
}

#[tokio::test]
async fn guide_rejects_an_answer_longer_than_its_limit_even_when_it_parses() {
    let padded = format!("{}{}", r#"{"step":{"instruction":"Click Save","target":"save"}}"#, " ".repeat(65_537));
    let profile = custom_profile();
    let mut options = brain_support::options(defaults_with(&profile));
    options.read_credential = credential_for(profile.key_account.clone(), "fixture-key");
    options.transport = Arc::new(GuideTransport::new(vec![(&padded, Some("stop"))]));
    let brain = BrainController::new(options);
    brain.set_model_choice(ModelChoice::Direct);
    let result = brain
        .make_guide_planner(None, None)
        .next_step("Save", &guide_observation(None), &GuideProgress::default(), &GuideContext::empty())
        .await;
    match result {
        Err(GuideError::Other(error)) => match error.downcast_ref::<BrainError>() {
            Some(BrainError::Provider(error)) => {
                assert_eq!(error.kind, ModelProviderErrorKind::Malformed);
                assert_eq!(error.message, "The guide answer was too long. Try a more specific question.");
            }
            _ => panic!("Expected the length error, got {error}"),
        },
        Err(other) => panic!("Expected the length error, got {other}"),
        Ok(_) => panic!("An answer over the limit must fail"),
    }
}
