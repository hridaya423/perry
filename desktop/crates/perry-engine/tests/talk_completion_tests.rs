mod talk_support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use futures::{FutureExt, Stream, StreamExt};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelRequest, ModelStopReason, ModelTier, ProviderId,
    ToolCall,
};
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_brain::talk::inline_markup_parser::{DrawCommand, DrawVerb};
use perry_brain::thread_store::ThreadStore;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_engine::agent::coordinator::{AgentCoordinator, ProviderSource, RunKind};
use perry_engine::session::controller::SessionState;
use perry_engine::talk::session::{Phase, Run, TalkRun};
use perry_guide::ax_models::{AXSensitivity, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;
use perry_overlay::state::{BuddyState, VoicePhase};
use perry_voice::realtime::talk_voice::{TalkSpeechError, TalkSpeechInput, TalkSpeechOutput};
use talk_support::{
    Input, OutputStub, SharedTimedOutput, TimedOutput, editor_observation, element, frame, main_actor, overlay,
    services_with, session_controller, sleep_ms, talk_session, wait_until,
};
use tokio::time::Instant;
use uuid::Uuid;

struct Provider {
    reason: Option<ModelStopReason>,
}

#[async_trait]
impl ModelProvider for Provider {
    fn id(&self) -> ProviderId {
        ProviderId::new(ProviderId::CODEX)
    }
    fn display_name(&self) -> String {
        "Test".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::VISION | ModelCapabilities::STREAMING
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        let mut events = vec![Ok(ModelEvent::TextDelta("A partial answer. ".into()))];
        if let Some(reason) = self.reason.clone() {
            events.push(Ok(ModelEvent::Done(reason)));
        }
        Box::pin(futures::stream::iter(events))
    }
    async fn warm(&self) {}
    async fn context_window(&self, _tier: ModelTier) -> Result<Option<i64>, BrainError> {
        Ok(None)
    }
}

struct WaitingStream {
    sent: bool,
    started: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

impl Stream for WaitingStream {
    type Item = Result<ModelEvent, BrainError>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.sent {
            return Poll::Pending;
        }
        self.sent = true;
        self.started.store(true, Ordering::SeqCst);
        Poll::Ready(Some(Ok(ModelEvent::TextDelta("The first answer. ".into()))))
    }
}

impl Drop for WaitingStream {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

struct WaitingProvider {
    started: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

#[async_trait]
impl ModelProvider for WaitingProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new(ProviderId::CODEX)
    }
    fn display_name(&self) -> String {
        "Waiting".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::VISION | ModelCapabilities::STREAMING
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(WaitingStream { sent: false, started: self.started.clone(), cancelled: self.cancelled.clone() })
    }
    async fn warm(&self) {}
    async fn context_window(&self, _tier: ModelTier) -> Result<Option<i64>, BrainError> {
        Ok(None)
    }
}

fn directory() -> PathBuf {
    let directory = std::env::temp_dir().join(format!("perry-talk-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn execution(provider: Arc<dyn ModelProvider>) -> (AgentCoordinator, PathBuf) {
    let root = directory();
    let source: ProviderSource = Rc::new(move |_| {
        let provider = provider.clone();
        async move { Ok(provider) }.boxed_local()
    });
    let coordinator = AgentCoordinator::builder(
        source,
        Arc::new(PerryToolHost::new(Vec::new())),
        Arc::new(ThreadStore::new(&root)),
        Arc::new(ToolConsentStore::new(None)),
    )
    .build();
    (coordinator, root)
}

fn spoken_turn(coordinator: &AgentCoordinator) -> Run {
    let coordinator = coordinator.clone();
    Rc::new(move |input, spatial| TalkRun {
        thread_id: input.thread_id,
        events: coordinator
            .run(input.thread_id, &input.request.text, RunKind::Talk(spatial.map(Box::new)), Uuid::new_v4(), None, None)
            .boxed_local(),
        completion: None,
    })
}

#[test]
fn test_release_keeps_listening250ms_before_finalizing() {
    struct TimedInput {
        finalized_at: Cell<Option<Instant>>,
    }

    #[async_trait(?Send)]
    impl TalkSpeechInput for TimedInput {
        async fn start(&self) -> Result<(), TalkSpeechError> {
            Ok(())
        }
        async fn finalize(&self) -> (String, Vec<SpokenWord>) {
            self.finalized_at.set(Some(Instant::now()));
            ("Explain this".into(), Vec::new())
        }
        fn cancel(&self) {}
    }

    main_actor(async {
        let input = Rc::new(TimedInput { finalized_at: Cell::new(None) });
        let output = Rc::new(TimedOutput::default());
        let (coordinator, root) = execution(Arc::new(Provider { reason: Some(ModelStopReason::EndTurn) }));
        let mut services = services_with(
            {
                let input = input.clone();
                move || -> Rc<dyn TalkSpeechInput> { input.clone() }
            },
            Rc::new(SharedTimedOutput(output)),
            editor_observation,
            |_| unreachable!(),
        );
        services.run = spoken_turn(&coordinator);
        let talk = talk_session(&session_controller(), &overlay(), Rc::new(OutputStub::default()), services);
        talk.key_down();
        talk.hold_committed();
        let released = Instant::now();
        talk.key_up();
        for _ in 0..100 {
            if input.finalized_at.get().is_some() {
                break;
            }
            sleep_ms(10).await;
        }
        let finalized_at = input.finalized_at.get().expect("finalized");
        assert!(finalized_at - released >= Duration::from_millis(250));
        talk.cancel();
        let _ = std::fs::remove_dir_all(root);
    });
}

#[test]
fn test_barge_in_keeps_the_new_listening_session_active() {
    main_actor(async {
        let started = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let controller = session_controller();
        let overlay = overlay();
        let output = Rc::new(TimedOutput::default());
        let (coordinator, root) =
            execution(Arc::new(WaitingProvider { started: started.clone(), cancelled: cancelled.clone() }));
        let mut services = services_with(
            || -> Rc<dyn TalkSpeechInput> { Input::new("Explain this") },
            Rc::new(SharedTimedOutput(output.clone())),
            editor_observation,
            |_| unreachable!(),
        );
        services.run = spoken_turn(&coordinator);
        let talk = talk_session(&controller, &overlay, Rc::new(OutputStub::default()), services);
        let completed = Rc::new(Cell::new(0));
        let counter = completed.clone();
        talk.set_on_turn_completed(move || counter.set(counter.get() + 1));
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        assert!(wait_until(|| started.load(Ordering::SeqCst)).await, "First provider stream started");
        talk.key_down();
        assert!(wait_until(|| cancelled.load(Ordering::SeqCst)).await, "First provider stream cancelled");
        tokio::task::yield_now().await;
        assert_eq!(talk.phase(), Phase::Listening);
        assert_eq!(overlay.borrow().voice_state, VoicePhase::Listening);
        assert_eq!(overlay.borrow().buddy_state, BuddyState::Listening);
        assert!(!SharedTimedOutput(output).is_speaking());
        assert_eq!(completed.get(), 0);
        let SessionState::Talking(state) = controller.borrow().state().clone() else { panic!("Expected Talk state") };
        assert!(state.is_listening);
        assert!(!state.is_working);
        assert_eq!(state.turn_count, 0);
        talk.cancel();
        let _ = std::fs::remove_dir_all(root);
    });
}

#[test]
fn test_key_press_during_speech_playback_barges_in() {
    main_actor(async {
        let controller = session_controller();
        let output = Rc::new(TimedOutput::default());
        output.set_speech_held(true);
        let talk = talk_session(
            &controller,
            &overlay(),
            Rc::new(OutputStub::default()),
            services_with(
                || -> Rc<dyn TalkSpeechInput> { Input::new("Explain this") },
                Rc::new(SharedTimedOutput(output.clone())),
                editor_observation,
                |input| {
                    talk_support::scripted_run(
                        input.thread_id,
                        vec![
                            AgentLoopEvent::TextDelta("Done. ".into()),
                            AgentLoopEvent::Finished(AgentFinish::Completed),
                        ],
                    )
                },
            ),
        );
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        let turn_counted =
            || matches!(controller.borrow().state(), SessionState::Talking(state) if state.turn_count == 1);
        assert!(wait_until(turn_counted).await);
        sleep_ms(100).await;
        talk.key_down();
        assert_eq!(output.stopped.get(), 1);
        assert!(!SharedTimedOutput(output.clone()).is_speaking());
        assert_eq!(talk.phase(), Phase::Listening);
        output.set_speech_held(false);
        talk.cancel();
    });
}

#[test]
fn test_fresh_observation_invalidates_old_inline_ink_targets() {
    main_actor(async {
        let controller = session_controller();
        let overlay = overlay();
        let finished = Rc::new(Cell::new(false));
        let talk = talk_session(
            &controller,
            &overlay,
            Rc::new(OutputStub::default()),
            services_with(
                || -> Rc<dyn TalkSpeechInput> { Input::new("Explain this") },
                Rc::new(SharedTimedOutput(Rc::new(TimedOutput::default()))),
                || {
                    GuideObservation::new(AXSnapshot::new(
                        "com.example.Editor",
                        "Document",
                        vec![element(
                            "save",
                            Role::Button,
                            "Save",
                            frame(10.0, 20.0, 80.0, 30.0),
                            AXSensitivity::Unknown,
                        )],
                    ))
                },
                |input| {
                    talk_support::scripted_run(
                        input.thread_id,
                        vec![
                            AgentLoopEvent::TextDelta("Before Save. ".into()),
                            AgentLoopEvent::Draw(DrawCommand::new(
                                DrawVerb::Ring,
                                Some("e1".into()),
                                Some("Save".into()),
                            )),
                            AgentLoopEvent::ToolCallStarted(ToolCall::new(
                                "refresh",
                                "screen.observe",
                                JsonValue::Object(BTreeMap::new()),
                            )),
                            AgentLoopEvent::TextDelta("After Moved. ".into()),
                            AgentLoopEvent::Finished(AgentFinish::Completed),
                        ],
                    )
                },
            ),
        );
        let done = finished.clone();
        talk.set_on_turn_completed(move || done.set(true));
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        assert!(wait_until(|| finished.get()).await, "Spoken answer finished");
        assert!(overlay.borrow().guidance_overlays.is_empty());
        let SessionState::Talking(state) = controller.borrow().state().clone() else { panic!("Expected Talk state") };
        assert_eq!(state.answer_text.as_deref(), Some("Before Save. After Moved. "));
        talk.cancel();
    });
}
