mod agent_support;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_support::recording_tool::RecordingTool;
use async_trait::async_trait;
use futures::FutureExt;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ModelTier, ProviderId,
};
use perry_brain::prompt::prompt_assembler::PromptAssembler;
use perry_brain::router::provider_router::RouteRequirement;
use perry_brain::talk::talk_prompt::ElementIndex;
use perry_brain::thread_store::{PerryThread, ThreadStore, Turn, TurnOutcome, WaitingInput};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_core::TrustTier;
use perry_core::date::Date;
use perry_engine::agent::coordinator::{
    AgentCoordinator, PromptEnvironment, ProviderSource, RunEvents, RunKind, SpatialContext,
};
use perry_engine::agent::observations::{AgentObservationStore, Snapshot};
use perry_engine::executor::MainActor;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;
use tokio::sync::{Notify, oneshot};
use uuid::Uuid;

struct ConversationTestProvider {
    capabilities: ModelCapabilities,
    stop_reason: Option<ModelStopReason>,
    condense_stop_reason: Option<ModelStopReason>,
    capacity: Option<i64>,
    recorded: Mutex<Vec<ModelRequest>>,
    id: &'static str,
    prepared: Mutex<Vec<ModelRequest>>,
}

impl Default for ConversationTestProvider {
    fn default() -> Self {
        Self {
            capabilities: ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
            stop_reason: Some(ModelStopReason::EndTurn),
            condense_stop_reason: None,
            capacity: None,
            recorded: Mutex::new(Vec::new()),
            id: ProviderId::CODEX,
            prepared: Mutex::new(Vec::new()),
        }
    }
}

impl ConversationTestProvider {
    fn requests(&self) -> Vec<ModelRequest> {
        self.recorded.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for ConversationTestProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new(self.id)
    }
    fn display_name(&self) -> String {
        "Test".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.capabilities
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        let reason = if request.system.contains("Condense earlier conversation") {
            self.condense_stop_reason.clone().or_else(|| self.stop_reason.clone())
        } else {
            self.stop_reason.clone()
        };
        self.recorded.lock().unwrap().push(request);
        let mut events = vec![Ok(ModelEvent::TextDelta("Understood".into()))];
        if let Some(reason) = reason {
            events.push(Ok(ModelEvent::Done(reason)));
        }
        Box::pin(futures::stream::iter(events))
    }
    async fn warm(&self) {}
    fn prepare(&self, request: &ModelRequest) {
        self.prepared.lock().unwrap().push(request.clone());
    }
    async fn context_window(&self, _tier: ModelTier) -> Result<Option<i64>, BrainError> {
        Ok(self.capacity)
    }
}

fn directory() -> PathBuf {
    let directory = std::env::temp_dir().join(format!("perry-coordinator-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn blocked_directory() -> PathBuf {
    let root = directory().join("blocked");
    std::fs::write(&root, "not a directory").unwrap();
    root
}

fn source(provider: &Arc<ConversationTestProvider>) -> ProviderSource {
    let provider = provider.clone();
    Rc::new(move |_| {
        let provider: Arc<dyn ModelProvider> = provider.clone();
        async move { Ok(provider) }.boxed_local()
    })
}

fn failing(kind: ModelProviderErrorKind, provider: &str, message: &str) -> ProviderSource {
    let error = ModelProviderError::new(kind, ProviderId::new(provider), message);
    Rc::new(move |_| {
        let error = error.clone();
        async move { Err(BrainError::Provider(error)) }.boxed_local()
    })
}

fn make_coordinator(provider: ProviderSource, threads: &Arc<ThreadStore>) -> AgentCoordinator {
    builder(provider, threads).build()
}

fn builder(
    provider: ProviderSource,
    threads: &Arc<ThreadStore>,
) -> perry_engine::agent::coordinator::AgentCoordinatorBuilder {
    AgentCoordinator::builder(
        provider,
        Arc::new(PerryToolHost::new(Vec::new())),
        threads.clone(),
        Arc::new(ToolConsentStore::new(None)),
    )
}

fn store(directory: &Path) -> Arc<ThreadStore> {
    Arc::new(ThreadStore::new(directory))
}

fn chat(coordinator: &AgentCoordinator, thread_id: Uuid, goal: &str) -> RunEvents {
    coordinator.run(thread_id, goal, RunKind::Chat, Uuid::new_v4(), None, None)
}

async fn collect(events: RunEvents) -> Vec<AgentLoopEvent> {
    let mut collected = Vec::new();
    events.to_end(|event| collected.push(event.clone())).await;
    collected
}

fn main_actor<F: std::future::Future>(future: F) -> F::Output {
    MainActor::new().unwrap().block_on(future)
}

fn ending(events: &[AgentLoopEvent]) -> Option<&AgentFinish> {
    match events.last() {
        Some(AgentLoopEvent::Finished(finish)) => Some(finish),
        _ => None,
    }
}

fn finish_recorder() -> (Rc<RefCell<Option<AgentFinish>>>, impl Fn(AgentFinish) + 'static) {
    let finish = Rc::new(RefCell::new(None));
    let record = finish.clone();
    (finish, move |done| *record.borrow_mut() = Some(done))
}

fn text(parts: &[ModelContentPart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            ModelContentPart::Text(text) => Some(text.as_str()),
            ModelContentPart::Image { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn assistant(text: &str) -> ModelMessage {
    ModelMessage::Assistant { text: text.into(), tool_calls: Vec::new() }
}

fn orchid_observation() -> GuideObservation {
    let mut observation = GuideObservation::new(AXSnapshot::new(
        "com.example.fixture",
        "Fixture",
        vec![AXElement::new(
            "project",
            Role::Button,
            Some("Orchid-73"),
            AXElementFrame::new(100.0, 100.0, 120.0, 30.0),
            true,
        )],
    ));
    observation.screenshot_data = Some(vec![1, 2, 3]);
    observation
}

#[test]
fn test_maintenance_rejects_new_runs_and_joins_cancelled_work() {
    main_actor(async {
        let threads = store(&directory());
        let coordinator = make_coordinator(source(&Arc::new(ConversationTestProvider::default())), &threads);
        let entered = Rc::new(Notify::new());
        let (release, released) = oneshot::channel::<()>();
        let id = Uuid::new_v4();
        let (finish, on_finish) = finish_recorder();
        let operation_entered = entered.clone();
        let _task = coordinator.run_guide(
            id,
            "Guide",
            Uuid::new_v4(),
            None,
            Box::new(move |_| {
                async move {
                    operation_entered.notify_one();
                    tokio::select! {
                        _ = released => {}
                        () = cancel::cancelled() => {}
                    }
                    Ok(("Partial work".to_owned(), AgentFinish::Completed))
                }
                .boxed_local()
            }),
            on_finish,
        );
        entered.notified().await;
        coordinator.close_admission();
        let rejected = collect(chat(&coordinator, Uuid::new_v4(), "Must not start")).await;
        assert!(matches!(ending(&rejected), Some(AgentFinish::Failed(_))), "Maintenance accepted a new run");
        coordinator.join_all().await;
        assert!(coordinator.running_threads().is_empty());
        assert_eq!(*finish.borrow(), Some(AgentFinish::Interrupted));
        let saved = threads.thread(id).unwrap();
        assert_eq!(saved.turns.last().and_then(|turn| turn.outcome), Some(TurnOutcome::Interrupted));
        assert!(saved.pending_turn.is_none());
        coordinator.reopen_admission();
        let resumed = collect(chat(&coordinator, Uuid::new_v4(), "New request")).await;
        assert_eq!(ending(&resumed), Some(&AgentFinish::Completed));
        drop(release);
    });
}

#[test]
fn test_discarded_guide_input_cannot_reach_its_operation() {
    main_actor(async {
        let threads = store(&directory());
        let id = Uuid::new_v4();
        let input = WaitingInput::new(Uuid::new_v4(), "Show me how to save", Date::now());
        threads.stage_input(input.clone(), id).unwrap();
        threads.remove_waiting_input(input.id, id).unwrap();
        let provider: ProviderSource =
            Rc::new(|_| async { panic!("Discarded input dispatched a provider") }.boxed_local());
        let coordinator = make_coordinator(provider, &threads);
        let (finish, on_finish) = finish_recorder();
        let task = coordinator
            .run_guide(
                id,
                &input.text,
                input.id,
                Some(input.id),
                Box::new(|_| async { panic!("Discarded input started Guide") }.boxed_local()),
                on_finish,
            )
            .expect("the run is admitted, then refused");
        task.wait().await;
        assert!(matches!(*finish.borrow(), Some(AgentFinish::Failed(_))), "Expected rejected admission");
        let saved = threads.thread(id);
        assert!(saved.as_ref().is_none_or(|saved| saved.pending_turn.is_none() && saved.turns.is_empty()));
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_guide_request_keeps_history_fresh_image_and_run_ownership() {
    main_actor(async {
        let threads = store(&directory());
        let provider = Arc::new(ConversationTestProvider::default());
        let coordinator = builder(source(&provider), &threads)
            .memory_context(Rc::new(|_| async { (true, Some("Use the Cedar workspace".to_owned())) }.boxed_local()))
            .build();
        let id = Uuid::new_v4();
        collect(chat(&coordinator, id, "The document is called Orchid")).await;
        let run_id = Uuid::new_v4();
        let fresh =
            vec![ModelContentPart::text("Fresh Guide observation"), ModelContentPart::image(vec![7, 8], "image/png")];
        let base = ModelRequest::new(vec![ModelMessage::User(fresh.clone())])
            .system("Explain only; do not act.")
            .tier(ModelTier::Deep)
            .max_output_tokens(2048);
        let (finish, on_finish) = finish_recorder();
        let inside = coordinator.clone();
        let inside_provider: Arc<dyn ModelProvider> = provider.clone();
        let inside_base = base.clone();
        let task = coordinator
            .run_guide(
                id,
                "Show me how to save it",
                run_id,
                None,
                Box::new(move |_| {
                    async move {
                        let request = inside
                            .prepare_guide_request(id, run_id, inside_provider.clone(), inside_base.clone())
                            .await?;
                        assert_eq!(
                            request.messages,
                            vec![
                                ModelMessage::user_text("The document is called Orchid"),
                                assistant("Understood"),
                                ModelMessage::User(fresh),
                            ]
                        );
                        assert!(request.system.contains("Use the Cedar workspace"));
                        assert!(request.system.ends_with("Explain only; do not act."));
                        assert!(request.tools.is_empty());
                        let borrowed = inside
                            .prepare_guide_request(id, Uuid::new_v4(), inside_provider.clone(), inside_base.clone())
                            .await;
                        assert!(
                            matches!(borrowed, Err(BrainError::Cancelled)),
                            "A different run borrowed the conversation"
                        );
                        Ok(("Guide complete".to_owned(), AgentFinish::Completed))
                    }
                    .boxed_local()
                }),
                on_finish,
            )
            .unwrap();
        task.wait().await;
        assert_eq!(*finish.borrow(), Some(AgentFinish::Completed));
        let retired = coordinator.prepare_guide_request(id, run_id, provider.clone(), base).await;
        assert!(matches!(retired, Err(BrainError::Cancelled)), "A retired run prepared another request");
    });
}

#[test]
fn test_guide_operation_saves_before_work_and_continues_in_same_conversation() {
    main_actor(async {
        let root = directory();
        let threads = store(&root);
        let provider = Arc::new(ConversationTestProvider::default());
        let coordinator = make_coordinator(source(&provider), &threads);
        let id = Uuid::new_v4();
        let run_id = Uuid::new_v4();
        let answer = "Observed completed steps: Open the document. Current instruction, not verified complete: Save.";
        let (finish, on_finish) = finish_recorder();
        let inside_root = root.clone();
        let inside_provider = provider.clone();
        let task = coordinator
            .run_guide(
                id,
                "Guide me through saving",
                run_id,
                None,
                Box::new(move |thread| {
                    async move {
                        let reopened = ThreadStore::new(inside_root).thread(id).unwrap();
                        let pending = reopened.pending_turn.expect("the turn is saved before work");
                        assert_eq!(pending.id, run_id);
                        assert_eq!(pending.question, "Guide me through saving");
                        assert_eq!(thread.id, id);
                        assert!(inside_provider.requests().is_empty());
                        Ok((answer.to_owned(), AgentFinish::Interrupted))
                    }
                    .boxed_local()
                }),
                on_finish,
            )
            .unwrap();
        task.wait().await;
        assert_eq!(*finish.borrow(), Some(AgentFinish::Interrupted));
        assert!(coordinator.running_threads().is_empty());
        let events = collect(chat(&coordinator, id, "Do the remaining step")).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        assert!(provider.requests().last().unwrap().messages.contains(&assistant(answer)));
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_eq!(saved.turns.len(), 2);
        assert!(saved.pending_turn.is_none());
    });
}

#[test]
fn test_guide_save_failure_prevents_operation_and_releases_ownership() {
    main_actor(async {
        let threads = store(&blocked_directory());
        let provider: ProviderSource =
            Rc::new(|_| async { panic!("Guide must not dispatch the agent provider") }.boxed_local());
        let coordinator = make_coordinator(provider, &threads);
        let (finish, on_finish) = finish_recorder();
        let task = coordinator
            .run_guide(
                Uuid::new_v4(),
                "Guide",
                Uuid::new_v4(),
                None,
                Box::new(|_| async { panic!("Work started before input was saved") }.boxed_local()),
                on_finish,
            )
            .unwrap();
        task.wait().await;
        let Some(AgentFinish::Failed(message)) = finish.borrow().clone() else { panic!("Expected storage failure") };
        assert!(message.contains("Couldn’t save your message"), "{message}");
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_completion_releases_only_its_own_captured_context() {
    main_actor(async {
        let observations = Arc::new(AgentObservationStore::default());
        let (run_id, other_run_id) = (Uuid::new_v4(), Uuid::new_v4());
        let mut snapshot = Snapshot::new(ElementIndex::new(&[], "e"));
        snapshot.screenshot_data = Some(vec![1, 2]);
        observations.store(snapshot.clone(), run_id);
        observations.store(snapshot, other_run_id);
        let provider = Arc::new(ConversationTestProvider::default());
        let threads = store(&directory());
        let coordinator = builder(source(&provider), &threads).observations(observations.clone()).build();
        let events = collect(coordinator.run(Uuid::new_v4(), "Finish", RunKind::Chat, run_id, None, None)).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        assert!(observations.snapshot(run_id).is_none());
        assert_eq!(observations.snapshot(other_run_id).and_then(|snapshot| snapshot.screenshot_data), Some(vec![1, 2]));
    });
}

#[test]
fn test_on_device_chat_sends_the_assembled_prompt_without_tool_talk() {
    main_actor(async {
        let provider = Arc::new(ConversationTestProvider {
            capabilities: ModelCapabilities::LOCAL | ModelCapabilities::STREAMING,
            ..ConversationTestProvider::default()
        });
        let threads = store(&directory());
        let coordinator = builder(source(&provider), &threads)
            .prompt_environment(Rc::new(|| {
                async { PromptEnvironment { accessibility: true, screen_recording: true, connected_apps: Vec::new() } }
                    .boxed_local()
            }))
            .build();
        let events = collect(chat(&coordinator, Uuid::new_v4(), "Summarise my week")).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        let system = provider.requests().first().expect("a request").system.clone();
        assert!(system.contains("Right now:"));
        assert!(system.contains(&format!("Model: Test, on this {}.", perry_core::machine::COMPUTER)));
        assert!(!system.contains("screen.observe"));
        assert!(!system.contains("cannot read apps"));
    });
}

#[test]
fn test_capability_question_answers_from_live_state_without_a_model_call() {
    main_actor(async {
        let provider = Arc::new(ConversationTestProvider::default());
        let threads = store(&directory());
        let coordinator = builder(source(&provider), &threads)
            .prompt_environment(Rc::new(|| {
                async { PromptEnvironment { accessibility: true, screen_recording: false, connected_apps: Vec::new() } }
                    .boxed_local()
            }))
            .build();
        let events = collect(chat(&coordinator, Uuid::new_v4(), "What can you help me with?")).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        let Some(AgentLoopEvent::TextDelta(answer)) = events.first() else { panic!("Expected the answer first") };
        assert!(answer.contains("Screen Recording"), "{answer}");
        assert!(provider.requests().is_empty());

        let unrouted =
            make_coordinator(failing(ModelProviderErrorKind::NotConfigured, "router", "none"), &store(&directory()));
        let none = collect(chat(&unrouted, Uuid::new_v4(), "what can you do")).await;
        assert_eq!(none.first(), Some(&AgentLoopEvent::TextDelta(PromptAssembler::NO_BRAIN_ANSWER.into())));
        assert_eq!(ending(&none), Some(&AgentFinish::Completed));
    });
}

#[test]
fn test_text_only_model_answers_ask_from_the_window_text() {
    main_actor(async {
        let provider = Arc::new(ConversationTestProvider {
            capabilities: ModelCapabilities::LOCAL | ModelCapabilities::STREAMING,
            ..ConversationTestProvider::default()
        });
        let routed = provider.clone();
        let source: ProviderSource = Rc::new(move |requirement: RouteRequirement| {
            let provider: Arc<dyn ModelProvider> = routed.clone();
            async move {
                if requirement.capabilities.contains(ModelCapabilities::VISION) {
                    return Err(BrainError::Provider(ModelProviderError::new(
                        ModelProviderErrorKind::NotConfigured,
                        ProviderId::new("router"),
                        "no vision",
                    )));
                }
                Ok(provider)
            }
            .boxed_local()
        });
        let threads = store(&directory());
        let coordinator = make_coordinator(source, &threads);
        let kind = RunKind::Talk(Some(Box::new(SpatialContext::new(orchid_observation(), Vec::new(), None))));
        let events =
            collect(coordinator.run(Uuid::new_v4(), "What is this button?", kind, Uuid::new_v4(), None, None)).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        let messages = provider.requests().first().expect("a request").messages.clone();
        let parts: Vec<ModelContentPart> = messages
            .into_iter()
            .flat_map(|message| match message {
                ModelMessage::User(parts) => parts,
                _ => Vec::new(),
            })
            .collect();
        assert!(
            parts.iter().any(|part| matches!(part, ModelContentPart::Text(text) if text.contains("\"Orchid-73\"")))
        );
        assert!(!parts.iter().any(ModelContentPart::is_image));
    });
}

#[test]
fn test_run_identity_is_durable_before_provider_work_starts() {
    main_actor(async {
        let threads = store(&directory());
        let (thread_id, run_id) = (Uuid::new_v4(), Uuid::new_v4());
        let provider = Arc::new(ConversationTestProvider::default());
        let (checked_threads, checked_provider) = (threads.clone(), provider.clone());
        let checked = Rc::new(Cell::new(false));
        let checked_flag = checked.clone();
        let source: ProviderSource = Rc::new(move |_| {
            let saved = checked_threads.thread(thread_id);
            assert_eq!(saved.and_then(|saved| saved.pending_turn).map(|pending| pending.id), Some(run_id));
            checked_flag.set(true);
            let provider: Arc<dyn ModelProvider> = checked_provider.clone();
            async move { Ok(provider) }.boxed_local()
        });
        let coordinator = make_coordinator(source, &threads);
        let events = collect(coordinator.run(thread_id, "Remember this run", RunKind::Chat, run_id, None, None)).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        assert!(checked.get());
        let saved = threads.thread(thread_id).unwrap();
        assert!(saved.pending_turn.is_none());
        assert_eq!(saved.turns.len(), 1);
    });
}

#[test]
fn test_spatial_turn_shares_durable_history_without_retaining_its_screenshot() {
    main_actor(async {
        let root = directory();
        let threads = store(&root);
        let observations = Arc::new(AgentObservationStore::default());
        let (id, run_id) = (Uuid::new_v4(), Uuid::new_v4());
        let provider = Arc::new(ConversationTestProvider::default());
        let mut observation = GuideObservation::new(AXSnapshot::new(
            "com.example.Editor",
            "Document",
            vec![
                AXElement::new("save", Role::Button, Some("Save"), AXElementFrame::new(10.0, 20.0, 30.0, 40.0), true),
                AXElement::new(
                    "secret",
                    Role::TextField,
                    Some("Private password"),
                    AXElementFrame::new(0.0, 0.0, 20.0, 20.0),
                    true,
                )
                .with_value(None, AXSensitivity::Secure),
            ],
        ));
        observation.process_id = Some(42);
        observation.window_id = Some(7);
        observation.screenshot_data = Some(vec![1, 2, 3]);
        let (checked_threads, checked_provider, checked_observations) =
            (threads.clone(), provider.clone(), observations.clone());
        let checks = Rc::new(Cell::new(0));
        let checks_seen = checks.clone();
        let source: ProviderSource = Rc::new(move |requirement: RouteRequirement| {
            if checked_provider.requests().is_empty() {
                assert!(requirement.capabilities.contains(ModelCapabilities::VISION));
                assert_eq!(
                    checked_observations.resolve_element("e1", run_id).map(|element| element.label),
                    Some("Save".into())
                );
                assert!(checked_observations.resolve_element("e2", run_id).is_none());
                let saved = checked_threads.thread(id);
                assert_eq!(saved.and_then(|saved| saved.pending_turn).map(|pending| pending.id), Some(run_id));
                checks_seen.set(checks_seen.get() + 1);
            }
            let provider: Arc<dyn ModelProvider> = checked_provider.clone();
            async move { Ok(provider) }.boxed_local()
        });
        let coordinator = builder(source, &threads).observations(observations.clone()).build();
        let spatial =
            SpatialContext::new(observation, Vec::new(), Some("Read the current page before explaining.".into()));
        let first =
            collect(coordinator.run(id, "Remember Cedar", RunKind::Talk(Some(Box::new(spatial))), run_id, None, None))
                .await;
        assert_eq!(ending(&first), Some(&AgentFinish::Completed));
        assert_eq!(checks.get(), 1);
        let requests = provider.requests();
        let messages = &requests[0].messages;
        let Some(ModelMessage::User(context_parts)) = messages.iter().rev().nth(1) else {
            panic!("spatial context should ride as its own user message")
        };
        let context = text(context_parts);
        assert!(context.contains("Save"));
        assert!(!context.contains("Private password"));
        assert!(context.contains("Read the current page"));
        assert!(!requests[0].system.contains("Save"));
        assert_eq!(
            messages.last(),
            Some(&ModelMessage::User(vec![
                ModelContentPart::text("Remember Cedar"),
                ModelContentPart::image(vec![1, 2, 3], "image/jpeg"),
            ]))
        );
        assert!(observations.snapshot(run_id).is_none());
        let second = collect(chat(&coordinator, id, "Which project?")).await;
        assert_eq!(ending(&second), Some(&AgentFinish::Completed));
        assert_eq!(
            provider.requests()[1].messages,
            vec![
                ModelMessage::user_text("Remember Cedar"),
                assistant("Understood"),
                ModelMessage::user_text("Which project?")
            ]
        );
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_eq!(saved.turns.len(), 2);
        assert!(saved.pending_turn.is_none());
    });
}

#[test]
fn test_plain_conversation_uses_text_model_without_requesting_action_capabilities() {
    main_actor(async {
        let root = directory();
        let provider = Arc::new(ConversationTestProvider {
            capabilities: ModelCapabilities::STREAMING,
            ..ConversationTestProvider::default()
        });
        let routed = provider.clone();
        let source: ProviderSource = Rc::new(move |requirement: RouteRequirement| {
            assert!(!requirement.capabilities.contains(ModelCapabilities::VISION));
            assert!(!requirement.capabilities.contains(ModelCapabilities::TOOLS));
            let provider: Arc<dyn ModelProvider> = routed.clone();
            async move { Ok(provider) }.boxed_local()
        });
        let coordinator = make_coordinator(source, &store(&root));
        let id = Uuid::new_v4();
        let events = collect(chat(&coordinator, id, "Help me phrase this sentence")).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        assert_eq!(provider.requests().first().map(|request| request.tools.clone()), Some(Vec::new()));
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_eq!(saved.turns.first().map(|turn| turn.answer.as_str()), Some("Understood"));
        assert!(saved.pending_turn.is_none());
    });
}

#[test]
fn test_follow_up_receives_prior_conversation_and_persists_exactly_once() {
    main_actor(async {
        let root = directory();
        let provider = Arc::new(ConversationTestProvider::default());
        let coordinator = make_coordinator(source(&provider), &store(&root));
        let id = Uuid::new_v4();
        collect(chat(&coordinator, id, "Remember the name Juniper")).await;
        let events = collect(chat(&coordinator, id, "What name?")).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        assert_eq!(
            provider.requests().last().unwrap().messages,
            vec![
                ModelMessage::user_text("Remember the name Juniper"),
                assistant("Understood"),
                ModelMessage::user_text("What name?"),
            ]
        );
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_eq!(saved.turns.len(), 2);
        assert!(saved.pending_turn.is_none());
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_long_conversation_answers_before_condensing_and_retains_sources() {
    main_actor(async {
        let root = directory();
        let threads = store(&root);
        let mut original = PerryThread::new(Uuid::new_v4());
        original.turns = (0..100)
            .map(|index| {
                if index == 0 {
                    Turn::new("The Orchid project ships Thursday.", "Recorded.", Vec::new(), Date::now())
                } else {
                    Turn::new(format!("Question {index}"), "a".repeat(600), Vec::new(), Date::now())
                }
            })
            .collect();
        threads.upsert(original.clone()).unwrap();
        let provider =
            Arc::new(ConversationTestProvider { capacity: Some(8192), ..ConversationTestProvider::default() });
        let coordinator = make_coordinator(source(&provider), &threads);
        let events = collect(chat(&coordinator, original.id, "When does the Orchid project ship?")).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        coordinator.wait_for_completion(original.id).await;
        let requests = provider.requests();
        assert!(requests.len() > 1);
        assert!(!requests[0].system.contains("Condense earlier conversation"));
        assert!(requests[0].messages.iter().any(|message| match message {
            ModelMessage::User(parts) => matches!(parts.first(), Some(ModelContentPart::Text(text))
                if text.starts_with("Selected original conversation turns") && text.contains("The Orchid project ships Thursday.")),
            _ => false,
        }));
        let condensations: Vec<_> = requests
            .iter()
            .skip(1)
            .filter(|request| request.system.contains("Condense earlier conversation"))
            .collect();
        assert!(!condensations.is_empty());
        assert!(condensations.iter().all(|request| request.tools.is_empty()));
        let saved = ThreadStore::new(root).thread(original.id).unwrap();
        assert!(saved.context_summary.is_some());
        assert_eq!(saved.turns.len(), 101);
        assert_eq!(saved.turns[0].question, original.turns[0].question);
    });
}

#[test]
fn test_failed_summary_maintenance_still_answers_and_retains_turn() {
    main_actor(async {
        let threads = store(&directory());
        let mut original = PerryThread::new(Uuid::new_v4());
        original.turns = vec![Turn::new("Earlier question", "a".repeat(50_000), Vec::new(), Date::now())];
        threads.upsert(original.clone()).unwrap();
        let provider = Arc::new(ConversationTestProvider {
            condense_stop_reason: Some(ModelStopReason::MaxTokens),
            ..ConversationTestProvider::default()
        });
        let coordinator = make_coordinator(source(&provider), &threads);
        let events = collect(chat(&coordinator, original.id, "Continue safely")).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Completed));
        coordinator.wait_for_completion(original.id).await;
        let requests = provider.requests();
        assert!(requests.len() > 1);
        assert!(!requests[0].system.contains("Condense earlier conversation"));
        assert!(requests.iter().skip(1).any(|request| request.system.contains("Condense earlier conversation")));
        let saved = threads.thread(original.id).unwrap();
        assert!(saved.context_summary.is_none());
        assert_eq!(saved.turns.len(), 2);
        let last = saved.turns.last().unwrap();
        assert_eq!(last.question, "Continue safely");
        assert_eq!(last.outcome, Some(TurnOutcome::Completed));
        assert!(saved.pending_turn.is_none());
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_unwritable_request_never_calls_provider() {
    main_actor(async {
        let provider = Arc::new(ConversationTestProvider::default());
        let routed = Rc::new(Cell::new(false));
        let (seen, inner) = (routed.clone(), provider.clone());
        let source: ProviderSource = Rc::new(move |_| {
            seen.set(true);
            let provider: Arc<dyn ModelProvider> = inner.clone();
            async move { Ok(provider) }.boxed_local()
        });
        let coordinator = make_coordinator(source, &store(&blocked_directory()));
        let events = collect(chat(&coordinator, Uuid::new_v4(), "Change a file")).await;
        assert!(matches!(ending(&events), Some(AgentFinish::Failed(_))), "Expected a visible save failure");
        assert!(!routed.get());
        assert!(provider.requests().is_empty());
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_second_run_cannot_replace_the_active_conversation_owner() {
    main_actor(async {
        let coordinator =
            make_coordinator(source(&Arc::new(ConversationTestProvider::default())), &store(&directory()));
        let id = Uuid::new_v4();
        let first = chat(&coordinator, id, "First");
        let second = chat(&coordinator, id, "Second");
        let rejected = collect(second).await;
        assert!(matches!(ending(&rejected), Some(AgentFinish::Failed(_))), "Expected the second run to be refused");
        let finished = collect(first).await;
        assert_eq!(ending(&finished), Some(&AgentFinish::Completed));
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_context_overflow_preserves_request_without_provider_dispatch() {
    main_actor(async {
        let root = directory();
        let id = Uuid::new_v4();
        let provider =
            Arc::new(ConversationTestProvider { capacity: Some(4096), ..ConversationTestProvider::default() });
        let coordinator = make_coordinator(source(&provider), &store(&root));
        let question = "🪴".repeat(2000);
        let events = collect(chat(&coordinator, id, &question)).await;
        assert!(matches!(ending(&events), Some(AgentFinish::ProviderError(_))), "Expected context failure");
        assert!(provider.requests().is_empty());
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_eq!(saved.draft, question);
        assert_eq!(saved.turns.last().and_then(|turn| turn.outcome), Some(TurnOutcome::Failed));
        assert!(saved.pending_turn.is_none());
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_truncated_answer_is_saved_as_failed_with_recoverable_input() {
    main_actor(async {
        let root = directory();
        let id = Uuid::new_v4();
        let provider = Arc::new(ConversationTestProvider { stop_reason: None, ..ConversationTestProvider::default() });
        let coordinator = make_coordinator(source(&provider), &store(&root));
        let events = collect(chat(&coordinator, id, "Summarize my document")).await;
        assert!(matches!(ending(&events), Some(AgentFinish::Failed(_))), "Expected incomplete response failure");
        let saved = ThreadStore::new(root).thread(id).unwrap();
        let last = saved.turns.last().unwrap();
        assert_eq!(last.outcome, Some(TurnOutcome::Failed));
        assert_eq!(last.answer, "Understood");
        assert_eq!(saved.draft, "Summarize my document");
        assert!(last.failure_reason.is_some());
        assert!(saved.pending_turn.is_none());
        assert!(coordinator.running_threads().is_empty());
        assert_eq!(provider.requests().len(), 1);
    });
}

#[test]
fn test_provider_failure_is_saved_and_does_not_fallback() {
    main_actor(async {
        let root = directory();
        let id = Uuid::new_v4();
        let coordinator = make_coordinator(
            failing(ModelProviderErrorKind::Unauthenticated, ProviderId::CODEX, "Sign in"),
            &store(&root),
        );
        let events = collect(chat(&coordinator, id, "Summarise my week")).await;
        assert!(
            matches!(ending(&events), Some(AgentFinish::ProviderError(_))),
            "Expected the original provider failure"
        );
        let saved = ThreadStore::new(root).thread(id).unwrap();
        let first = saved.turns.first().unwrap();
        assert_eq!(first.outcome, Some(TurnOutcome::Failed));
        assert!(first.failure_reason.as_deref().is_some_and(|reason| reason.contains("Sign in")));
        assert!(saved.pending_turn.is_none());
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_stop_during_provider_setup_retires_the_run() {
    main_actor(async {
        let root = directory();
        let id = Uuid::new_v4();
        let provider = Arc::new(ConversationTestProvider::default());
        let entered = Rc::new(Notify::new());
        let (signal, inner) = (entered.clone(), provider.clone());
        let source: ProviderSource = Rc::new(move |_| {
            let (signal, provider) = (signal.clone(), inner.clone());
            async move {
                signal.notify_one();
                cancel::sleep(Duration::from_secs(60)).await?;
                let provider: Arc<dyn ModelProvider> = provider;
                Ok(provider)
            }
            .boxed_local()
        });
        let coordinator = make_coordinator(source, &store(&root));
        let stream = chat(&coordinator, id, "Do something");
        entered.notified().await;
        coordinator.stop(id);
        let events = collect(stream).await;
        assert_eq!(ending(&events), Some(&AgentFinish::Interrupted));
        assert!(provider.requests().is_empty());
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_eq!(saved.turns.first().and_then(|turn| turn.outcome), Some(TurnOutcome::Interrupted));
        assert!(saved.pending_turn.is_none());
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_stop_while_paused_is_reported_as_interrupted_not_completed() {
    main_actor(async {
        let root = directory();
        let id = Uuid::new_v4();
        let provider = Arc::new(ConversationTestProvider::default());
        let entered = Rc::new(Notify::new());
        let (signal, inner) = (entered.clone(), provider.clone());
        let source: ProviderSource = Rc::new(move |_| {
            let (signal, provider) = (signal.clone(), inner.clone());
            async move {
                signal.notify_one();
                cancel::sleep(Duration::from_millis(50)).await?;
                let provider: Arc<dyn ModelProvider> = provider;
                Ok(provider)
            }
            .boxed_local()
        });
        let coordinator = make_coordinator(source, &store(&root));
        let stream = chat(&coordinator, id, "Do something");
        entered.notified().await;
        coordinator.pause(id);
        coordinator.stop(id);
        let events = collect(stream).await;
        assert_ne!(ending(&events), Some(&AgentFinish::Completed));
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_ne!(saved.turns.first().and_then(|turn| turn.outcome), Some(TurnOutcome::Completed));
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_dropping_the_event_stream_stops_the_run() {
    main_actor(async {
        let id = Uuid::new_v4();
        let entered = Rc::new(Notify::new());
        let signal = entered.clone();
        let source: ProviderSource = Rc::new(move |_| {
            let signal = signal.clone();
            async move {
                signal.notify_one();
                cancel::sleep(Duration::from_secs(60)).await?;
                unreachable!("the run was stopped")
            }
            .boxed_local()
        });
        let coordinator = make_coordinator(source, &store(&directory()));
        let stream = chat(&coordinator, id, "Do something");
        entered.notified().await;
        drop(stream);
        tokio::time::timeout(Duration::from_secs(5), coordinator.join_all()).await.expect("the run ended");
        assert!(coordinator.running_threads().is_empty());
    });
}

#[test]
fn test_a_busy_conversation_refuses_a_second_run_before_it_is_saved() {
    main_actor(async {
        let root = directory();
        let provider = Arc::new(ConversationTestProvider::default());
        let coordinator = make_coordinator(source(&provider), &store(&root));
        let id = Uuid::new_v4();
        let first = chat(&coordinator, id, "First");
        let rejected = collect(chat(&coordinator, id, "Second")).await;
        assert_eq!(
            ending(&rejected),
            Some(&AgentFinish::Failed("This conversation already has a task running.".into()))
        );
        collect(first).await;
        let saved = ThreadStore::new(root).thread(id).unwrap();
        assert_eq!(saved.turns.iter().map(|turn| turn.question.as_str()).collect::<Vec<_>>(), ["First"]);
        assert_eq!(provider.requests().len(), 1);
    });
}

#[test]
fn test_what_is_prepared_while_typing_is_what_the_typed_run_sends() {
    main_actor(async {
        for task in [false, true] {
            let provider = Arc::new(ConversationTestProvider {
                id: ProviderId::CLAUDE_CODE,
                ..ConversationTestProvider::default()
            });
            let threads = store(&directory());
            let tools = PerryToolHost::new(vec![RecordingTool::new("files.read", TrustTier::Green)]);
            let coordinator = AgentCoordinator::builder(
                source(&provider),
                Arc::new(tools),
                threads,
                Arc::new(ToolConsentStore::new(None)),
            )
            .build();
            coordinator.prepare_while_typing(None, "Sum", task);
            while provider.prepared.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
            let (thread, goal) = (Uuid::new_v4(), "Summarise my week");
            let events = if task {
                coordinator.run(thread, goal, RunKind::DoTask, Uuid::new_v4(), None, None)
            } else {
                chat(&coordinator, thread, goal)
            };
            collect(events).await;
            let prepared = provider.prepared.lock().unwrap()[0].clone();
            let sent = provider.requests()[0].clone();
            assert!(!sent.tools.is_empty());
            assert_eq!(
                (prepared.system, prepared.tools, prepared.tier),
                (sent.system, sent.tools, sent.tier),
                "{task}"
            );
            assert!(prepared.messages.is_empty());
        }
    });
}
