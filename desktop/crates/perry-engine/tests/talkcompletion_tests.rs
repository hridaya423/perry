mod home_support;
mod talk_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use async_trait::async_trait;
use futures::FutureExt;
use futures::stream::StreamExt;
use home_support::{TempDir, coordinator, forbidden, home_with, source, store};
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelRequest, ModelStopReason, ProviderId,
};
use perry_brain::thread_store::{PerryThread, ThreadStore, TurnOutcome};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_contract::state::home::Selection;
use perry_engine::agent::coordinator::{AgentCoordinator, SpatialContext};
use perry_engine::home::controller::HomeController;
use perry_engine::session::controller::{SessionController, SessionState, TalkSessionState};
use perry_engine::talk::session::{Completion, Phase, TalkError, TalkRun, TalkServices, TalkSession};
use perry_guide::ax_models::AXSnapshot;
use perry_guide::guide_plan::GuideObservation;
use perry_overlay::state::BuddyState;
use perry_voice::realtime::talk_voice::{TalkSpeechInput, TalkSpeechOutput};
use talk_support::{
    Barrier, Input, OutputStub, SharedTimedOutput, TimedOutput, main_actor, overlay, session_controller,
};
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
}

struct Execution {
    _directory: TempDir,
    home: HomeController,
    coordinator: AgentCoordinator,
    store: Arc<ThreadStore>,
}

fn execution(reason: Option<ModelStopReason>) -> Execution {
    let directory = TempDir::new();
    let store = store(directory.path());
    let home = home_with(&store);
    let coordinator = coordinator(source(Arc::new(Provider { reason })), &store);
    Execution { _directory: directory, home, coordinator, store }
}

fn fixture_observation(bundle: &str, title: &str) -> GuideObservation {
    GuideObservation::new(AXSnapshot::new(bundle, title, Vec::new()))
}

fn services(
    execution: &Execution,
    output: &Rc<TimedOutput>,
    capture: impl Fn() -> futures::future::LocalBoxFuture<'static, Result<GuideObservation, TalkError>> + 'static,
    run: impl Fn(perry_engine::talk::session::AcceptedInput, Option<SpatialContext>) -> TalkRun + 'static,
) -> TalkServices {
    let home = execution.home.clone();
    TalkServices::new(
        Rc::new(|| -> Rc<dyn TalkSpeechInput> { Input::new("Explain this") }),
        Rc::new(SharedTimedOutput(output.clone())),
        Rc::new(capture),
        Rc::new(move |text, thread_id, key| home.accept_input(text, thread_id, key, None)),
        Rc::new(run),
    )
}

fn spoken(
    execution: &Execution,
) -> impl Fn(perry_engine::talk::session::AcceptedInput, Option<SpatialContext>) -> TalkRun + 'static {
    let (home, coordinator) = (execution.home.clone(), execution.coordinator.clone());
    move |input, spatial| home.run_spoken_turn(input, spatial, &coordinator)
}

fn talk(
    session: &Rc<RefCell<SessionController>>,
    overlay: &Rc<perry_engine::overlay_cell::SharedOverlay>,
    services: TalkServices,
) -> TalkSession {
    talk_support::talk_session(session, overlay, Rc::new(OutputStub::default()), services)
}

fn speak_once(talk: &TalkSession) {
    talk.key_down();
    talk.hold_committed();
    talk.key_up();
}

async fn until_idle(talk: &TalkSession) {
    for _ in 0..200 {
        if talk.phase() == Phase::Idle {
            break;
        }
        talk_support::sleep_ms(10).await;
    }
}

fn talking(session: &Rc<RefCell<SessionController>>) -> Option<TalkSessionState> {
    match session.borrow().state() {
        SessionState::Talking(state) => Some(state.clone()),
        _ => None,
    }
}

fn texts(thread: &Option<PerryThread>) -> Option<Vec<String>> {
    thread
        .as_ref()
        .and_then(|thread| thread.waiting_inputs.clone())
        .map(|inputs| inputs.into_iter().map(|input| input.text).collect())
}

#[test]
fn test_spoken_input_survives_cancellation_while_capture_is_pending() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(TimedOutput::default());
        let execution = execution(Some(ModelStopReason::EndTurn));
        let (home, store) = (execution.home.clone(), execution.store.clone());
        let mut thread = PerryThread::new(Uuid::new_v4());
        thread.draft = "Separate conversation draft".into();
        let thread = store.upsert(thread).unwrap();
        home.model().update(|state| {
            state.sidebar_selection = Some(Selection::Thread { id: thread.id });
            state.new_conversation_draft = "Separate welcome draft".into();
        });
        let capture = Barrier::default();
        let dispatched = Rc::new(Cell::new(false));
        let mut services = services(
            &execution,
            &output,
            {
                let capture = capture.clone();
                move || {
                    let capture = capture.clone();
                    async move {
                        capture.wait().await;
                        Ok(fixture_observation("fixture.app", "Fixture"))
                    }
                    .boxed_local()
                }
            },
            {
                let (dispatched, run) = (dispatched.clone(), spoken(&execution));
                move |input, spatial| {
                    dispatched.set(true);
                    run(input, spatial)
                }
            },
        );
        services.make_input = Rc::new(|| -> Rc<dyn TalkSpeechInput> { Input::new("Keep my spoken request") });
        let talk = talk(&session, &overlay(), services);
        speak_once(&talk);
        for _ in 0..200 {
            if store.thread(thread.id).and_then(|thread| thread.waiting_inputs).is_some_and(|inputs| !inputs.is_empty())
            {
                break;
            }
            talk_support::sleep_ms(10).await;
        }
        let saved = store.thread(thread.id);
        assert_eq!(texts(&saved), Some(vec!["Keep my spoken request".to_owned()]));
        assert_eq!(saved.as_ref().map(|thread| thread.draft.as_str()), Some("Separate conversation draft"));
        assert!(saved.and_then(|thread| thread.pending_turn).is_none());
        assert!(!dispatched.get());
        talk.cancel();
        capture.release();
        home.join_input_saves().await;
        assert!(!dispatched.get());
        assert_eq!(home.model().state().new_conversation_draft, "Separate welcome draft");
        let after_cancellation = store.thread(thread.id);
        assert_eq!(
            after_cancellation.as_ref().and_then(|thread| thread.waiting_inputs.as_ref()).map(Vec::len),
            Some(1)
        );
        assert!(after_cancellation.is_some_and(|thread| thread.turns.is_empty()));
    });
}

#[test]
fn test_spoken_save_failure_releases_presentation_without_provider_work() {
    main_actor(async {
        let blocked = TempDir::new();
        home_support::block(blocked.path());
        let store = store(blocked.path());
        let home = home_with(&store);
        home.model().update(|state| state.new_conversation_draft = "Keep this separate draft".into());
        let coordinator = coordinator(forbidden("Saving the input must precede provider work"), &store);
        let observation = fixture_observation("com.example.Editor", "Document");
        let mut stream = home
            .run_spoken_turn(
                home.accept_input("Explain this", None, None, None),
                Some(SpatialContext::new(observation, Vec::new(), None)),
                &coordinator,
            )
            .events;
        let Some(Selection::Thread { id }) = home.model().state().sidebar_selection else {
            panic!("Missing conversation")
        };
        home.model().on_stop(id);
        let mut finish = None;
        while let Some(event) = stream.next().await {
            if let AgentLoopEvent::Finished(result) = event {
                finish = Some(result);
            }
        }
        assert!(matches!(finish, Some(AgentFinish::Failed(_))), "Expected save failure");
        let state = home.model().state();
        assert_eq!(
            state.unsaved_inputs.iter().map(|input| input.request.text.as_str()).collect::<Vec<_>>(),
            ["Explain this"]
        );
        assert!(!state.unsaved_inputs.first().map(|input| input.error.is_empty()).unwrap_or(true));
        assert!(state.pending_questions().is_empty());
        assert!(state.stopping_threads.is_empty());
        assert!(coordinator.running_threads().is_empty());
        assert_eq!(state.new_conversation_draft, "Keep this separate draft");
    });
}

#[test]
fn test_spoken_follow_up_waits_for_previous_presentation_lifetime() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(TimedOutput::default());
        let execution = execution(Some(ModelStopReason::EndTurn));
        let store = execution.store.clone();
        let mut thread = PerryThread::new(Uuid::new_v4());
        thread.draft = "Unrelated draft".into();
        let thread = store.upsert(thread).unwrap();
        execution.home.model().update(|state| state.sidebar_selection = Some(Selection::Thread { id: thread.id }));
        let release = Barrier::default();
        let retired = Rc::new(Cell::new(false));
        let outran = Rc::new(Cell::new(false));
        let wrong_thread = Rc::new(Cell::new(false));
        let requests = Rc::new(Cell::new(0));
        let completion: Rc<RefCell<Option<Completion>>> = Rc::default();
        let run = {
            let (run, release, retired, outran, wrong_thread, requests, completion, expected) = (
                spoken(&execution),
                release.clone(),
                retired.clone(),
                outran.clone(),
                wrong_thread.clone(),
                requests.clone(),
                completion.clone(),
                thread.id,
            );
            move |input: perry_engine::talk::session::AcceptedInput, spatial| {
                requests.set(requests.get() + 1);
                if input.thread_id != expected {
                    wrong_thread.set(true);
                }
                let run = run(input, spatial);
                if requests.get() > 1 {
                    if !retired.get() {
                        outran.set(true);
                    }
                    return run;
                }
                let (previous, release, retired) = (run.completion.clone(), release.clone(), retired.clone());
                let task = async move {
                    if let Some(previous) = previous {
                        previous.await;
                    }
                    release.wait().await;
                    retired.set(true);
                }
                .boxed_local()
                .shared();
                tokio::task::spawn_local(task.clone());
                *completion.borrow_mut() = Some(task.clone());
                TalkRun { thread_id: run.thread_id, events: run.events, completion: Some(task) }
            }
        };
        let services = services(
            &execution,
            &output,
            || async { Ok(fixture_observation("fixture.app", "Fixture")) }.boxed_local(),
            run,
        );
        let talk = talk(&session, &overlay(), services);
        speak_once(&talk);
        until_idle(&talk).await;
        assert_eq!(requests.get(), 1);
        speak_once(&talk);
        for _ in 0..200 {
            if store.thread(thread.id).and_then(|thread| thread.waiting_inputs).is_some_and(|inputs| inputs.len() == 1)
            {
                break;
            }
            talk_support::sleep_ms(10).await;
        }
        assert_eq!(requests.get(), 1);
        let waiting = store.thread(thread.id);
        assert_eq!(texts(&waiting), Some(vec!["Explain this".to_owned()]));
        assert_eq!(waiting.as_ref().map(|thread| thread.draft.as_str()), Some("Unrelated draft"));
        assert_eq!(waiting.map(|thread| thread.turns.len()), Some(1));
        release.release();
        for _ in 0..200 {
            if requests.get() == 2 && talk.phase() == Phase::Idle {
                break;
            }
            talk_support::sleep_ms(10).await;
        }
        assert_eq!(requests.get(), 2);
        assert!(!outran.get(), "Spoken follow-up outran presentation cleanup");
        assert!(!wrong_thread.get());
        let state = talking(&session).expect("Missing Talk");
        assert_eq!(state.turn_count, 2);
        let finished = store.thread(thread.id);
        assert!(finished.as_ref().and_then(|thread| thread.waiting_inputs.as_ref()).is_some_and(Vec::is_empty));
        assert_eq!(finished.map(|thread| thread.draft), Some("Unrelated draft".to_owned()));
        talk.cancel();
        let pending = completion.borrow().clone();
        if let Some(pending) = pending {
            pending.await;
        }
    });
}

#[test]
fn test_talk_follow_up_retains_conversation_when_home_selection_changes() {
    main_actor(async {
        let controller = session_controller();
        let output = Rc::new(TimedOutput::default());
        let execution = execution(Some(ModelStopReason::EndTurn));
        let services = services(
            &execution,
            &output,
            || async { Ok(fixture_observation("com.example.Editor", "Document")) }.boxed_local(),
            spoken(&execution),
        );
        let talk = talk(&controller, &overlay(), services);
        let mut original_id = None;
        for count in 1..=2 {
            speak_once(&talk);
            until_idle(&talk).await;
            assert_eq!(talk.phase(), Phase::Idle);
            let state = talking(&controller).expect("Missing Talk session");
            let thread_id = state.thread_id.unwrap();
            match original_id {
                Some(original) => assert_eq!(thread_id, original),
                None => original_id = Some(thread_id),
            }
            assert_eq!(state.turn_count, count);
            let saved = execution.store.list();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].turns.len(), count as usize);
            execution
                .home
                .model()
                .update(|state| state.sidebar_selection = Some(Selection::Thread { id: Uuid::new_v4() }));
        }
        talk.cancel();
    });
}

#[test]
fn test_only_completed_answers_advance_talk_and_onboarding() {
    let reasons = [
        None,
        Some(ModelStopReason::MaxTokens),
        Some(ModelStopReason::Cancelled),
        Some(ModelStopReason::Other("incomplete".into())),
        Some(ModelStopReason::ToolUse),
        Some(ModelStopReason::EndTurn),
    ];
    for reason in reasons {
        main_actor(async {
            let controller = session_controller();
            let overlay = overlay();
            let output = Rc::new(TimedOutput::default());
            let execution = execution(reason.clone());
            let services = services(
                &execution,
                &output,
                || {
                    async {
                        Ok(fixture_observation("com.example.Editor", "Document").identified(Some(42), Some(7), None))
                    }
                    .boxed_local()
                },
                spoken(&execution),
            );
            let talk = talk(&controller, &overlay, services);
            let completed = Rc::new(Cell::new(0));
            let counted = completed.clone();
            talk.set_on_turn_completed(move || counted.set(counted.get() + 1));
            speak_once(&talk);
            until_idle(&talk).await;
            assert_eq!(talk.phase(), Phase::Idle);
            let state = talking(&controller).expect("Expected Talk state");
            let succeeded = reason == Some(ModelStopReason::EndTurn);
            assert_eq!(completed.get(), if succeeded { 1 } else { 0 });
            assert_eq!(state.turn_count, if succeeded { 1 } else { 0 });
            assert!(!state.is_working);
            assert_eq!(state.transcript, "Explain this");
            assert!(state.answer_text.is_some_and(|answer| answer.contains("partial answer")));
            let Some(Selection::Thread { id }) = execution.home.model().state().sidebar_selection else {
                panic!("Missing shared conversation")
            };
            let saved = execution.store.thread(id);
            assert_eq!(saved.as_ref().map(|thread| thread.turns.len()), Some(1));
            let expected = if succeeded {
                TurnOutcome::Completed
            } else if reason == Some(ModelStopReason::Cancelled) {
                TurnOutcome::Interrupted
            } else {
                TurnOutcome::Failed
            };
            assert_eq!(
                saved.as_ref().and_then(|thread| thread.turns.last()).and_then(|turn| turn.outcome),
                Some(expected)
            );
            assert_eq!(saved.map(|thread| thread.draft), Some(if succeeded { "" } else { "Explain this" }.to_owned()));
            assert_eq!(execution.home.model().state().threads().first().map(|thread| thread.id), Some(id));
            if !succeeded {
                assert_ne!(overlay.borrow().buddy_state, BuddyState::Success);
                assert!(!SharedTimedOutput(output.clone()).is_speaking());
            }
            talk.cancel();
        });
    }
}
