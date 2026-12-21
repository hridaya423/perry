mod home_support;
mod talk_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use futures::stream::StreamExt;
use home_support::{TempDir, coordinator, home_with, source, store};
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest,
    ModelStopReason, ProviderId,
};
use perry_brain::thread_store::{PerryThread, ThreadStore, TurnOutcome};
use perry_engine::agent::coordinator::{AgentCoordinator, SpatialContext};
use perry_engine::home::controller::HomeController;
use perry_engine::session::controller::{AskSessionState, SessionController, SessionState};
use perry_engine::talk::session::{AcceptedInput, TalkError, TalkRun, TalkServices, TalkSession};
use perry_guide::guide_plan::GuideObservation;
use perry_overlay::state::BuddyState;
use talk_support::{
    Barrier, Input, OutputStub, SilentOutput, ask_observation, main_actor, overlay, session_controller,
};
use uuid::Uuid;

struct AskSharedProvider {
    reason: Option<ModelStopReason>,
    suspend: bool,
    recorded: Mutex<Vec<ModelRequest>>,
}

impl AskSharedProvider {
    fn new(reason: Option<ModelStopReason>, suspend: bool) -> Arc<Self> {
        Arc::new(Self { reason, suspend, recorded: Mutex::new(Vec::new()) })
    }

    fn requests(&self) -> Vec<ModelRequest> {
        self.recorded.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for AskSharedProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("fixture.ask")
    }
    fn display_name(&self) -> String {
        "Ask fixture".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::VISION | ModelCapabilities::STREAMING
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        self.recorded.lock().unwrap().push(request);
        let (reason, suspend) = (self.reason.clone(), self.suspend);
        let rest = futures::stream::once(async move {
            if suspend {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            reason
        })
        .filter_map(|reason| async move { reason.map(|reason| Ok(ModelEvent::Done(reason))) });
        Box::pin(futures::stream::iter([Ok(ModelEvent::TextDelta("Orchid".into()))]).chain(rest))
    }
    async fn warm(&self) {}
}

type Session = Rc<RefCell<SessionController>>;

fn observed() -> futures::future::LocalBoxFuture<'static, Result<GuideObservation, TalkError>> {
    async { Ok(ask_observation("capture-1", Some(7), "Document")) }.boxed_local()
}

fn scripted_services(
    home: &HomeController,
    run: impl Fn(AcceptedInput, Option<SpatialContext>) -> TalkRun + 'static,
) -> TalkServices {
    let accepting = home.clone();
    TalkServices::new(
        Rc::new(|| -> Rc<dyn perry_voice::realtime::talk_voice::TalkSpeechInput> { Input::new("") }),
        Rc::new(SilentOutput::default()),
        Rc::new(|| async { Err(TalkError::Cancelled) }.boxed_local()),
        Rc::new(move |text, thread_id, _| accepting.accept_input(text, thread_id, None, None)),
        Rc::new(run),
    )
}

fn spoken(
    home: &HomeController,
    coordinator: &AgentCoordinator,
) -> impl Fn(AcceptedInput, Option<SpatialContext>) -> TalkRun + 'static {
    let (home, coordinator) = (home.clone(), coordinator.clone());
    move |input, spatial| home.run_spoken_turn(input, spatial, &coordinator)
}

fn make_controller(
    session: &Session,
    output: &Rc<OutputStub>,
    capture: impl Fn() -> futures::future::LocalBoxFuture<'static, Result<GuideObservation, TalkError>> + 'static,
    mut services: TalkServices,
) -> TalkSession {
    services.capture = Rc::new(capture);
    talk_support::talk_session(session, &overlay(), output.clone(), services)
}

fn asking(session: &Session) -> Option<AskSessionState> {
    match session.borrow().state() {
        SessionState::Asking(ask) => Some(ask.clone()),
        _ => None,
    }
}

#[test]
fn test_typed_input_is_saved_before_capture_and_survives_dismissal() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().to_path_buf();
        let store = store(&root);
        let home = home_with(&store);
        let mut original = PerryThread::new(Uuid::new_v4());
        original.draft = "Leave this draft alone".into();
        let original = store.upsert(original).unwrap();
        home.model().update(|state| {
            state.sidebar_selection = Some(perry_contract::state::home::Selection::Thread { id: original.id })
        });
        let capture = Barrier::default();
        let entered = Rc::new(Cell::new(false));
        let seen_at_capture: Rc<RefCell<Option<PerryThread>>> = Rc::default();
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let dispatched = Rc::new(Cell::new(false));
        let ran = dispatched.clone();
        let controller = make_controller(
            &session,
            &output,
            {
                let (capture, entered, seen, root, id) =
                    (capture.clone(), entered.clone(), seen_at_capture.clone(), root.clone(), original.id);
                move || {
                    let (capture, entered, seen, root) = (capture.clone(), entered.clone(), seen.clone(), root.clone());
                    async move {
                        *seen.borrow_mut() = ThreadStore::new(&root).thread(id);
                        entered.set(true);
                        capture.wait().await;
                        Ok(ask_observation("capture-1", Some(7), "Document"))
                    }
                    .boxed_local()
                }
            },
            scripted_services(&home, move |input, _| {
                ran.set(true);
                TalkRun { thread_id: input.thread_id, events: futures::stream::empty().boxed_local(), completion: None }
            }),
        );
        controller.submit_composer("Keep my typed request");
        assert!(talk_support::wait_until(|| entered.get()).await, "Capture started after save");
        let seen = seen_at_capture.borrow().clone();
        assert_eq!(
            seen.as_ref()
                .and_then(|thread| thread.waiting_inputs.clone())
                .map(|inputs| inputs.into_iter().map(|input| input.text).collect::<Vec<_>>()),
            Some(vec!["Keep my typed request".to_owned()])
        );
        assert_eq!(seen.map(|thread| thread.draft), Some(original.draft.clone()));
        controller.cancel();
        let _ = session.borrow_mut().request_dismissal();
        capture.release();
        home.join_input_saves().await;
        let saved = ThreadStore::new(&root).thread(original.id);
        assert_eq!(
            saved
                .as_ref()
                .and_then(|thread| thread.waiting_inputs.clone())
                .map(|inputs| inputs.into_iter().map(|input| input.text).collect::<Vec<_>>()),
            Some(vec!["Keep my typed request".to_owned()])
        );
        assert!(saved.and_then(|thread| thread.pending_turn).is_none());
        assert!(!dispatched.get());
    });
}

#[test]
fn test_shared_ask_persists_follow_ups_and_rejects_incomplete_answers() {
    for reason in [Some(ModelStopReason::EndTurn), Some(ModelStopReason::MaxTokens), None] {
        main_actor(async {
            let directory = TempDir::new();
            let store = store(directory.path());
            let provider = AskSharedProvider::new(reason.clone(), false);
            let coordinator = coordinator(source(provider.clone()), &store);
            let home = home_with(&store);
            let session = session_controller();
            let output = Rc::new(OutputStub::default());
            let controller =
                make_controller(&session, &output, observed, scripted_services(&home, spoken(&home, &coordinator)));
            controller.submit_composer("Remember Orchid");
            assert!(talk_support::wait_until(|| asking(&session).is_some_and(|ask| !ask.is_working)).await);
            if reason == Some(ModelStopReason::EndTurn) {
                let first = asking(&session).expect("Missing Ask session");
                let original_id = first.thread_id.unwrap();
                home.model().update(|state| {
                    state.sidebar_selection =
                        Some(perry_contract::state::home::Selection::Thread { id: Uuid::new_v4() })
                });
                controller.submit_composer("Which document?");
                assert!(
                    talk_support::wait_until(
                        || asking(&session).is_some_and(|ask| ask.turn_count == 2 && !ask.is_working)
                    )
                    .await
                );
                assert_eq!(
                    home.model().state().sidebar_selection,
                    Some(perry_contract::state::home::Selection::Thread { id: original_id })
                );
                let requests = provider.requests();
                assert_eq!(requests.len(), 2);
                assert!(requests.last().unwrap().messages.iter().any(|message| matches!(
                    message,
                    ModelMessage::User(parts) if parts == &[ModelContentPart::Text("Remember Orchid".into())]
                )));
                assert_eq!(*output.spoken.borrow(), ["Orchid", "Orchid"]);
            } else {
                assert!(output.spoken.borrow().is_empty());
                assert_eq!(output.buddy_states.borrow().last(), Some(&BuddyState::Blocked));
            }
            let saved = ThreadStore::new(directory.path()).list();
            assert_eq!(saved.len(), 1);
            let succeeded = reason == Some(ModelStopReason::EndTurn);
            assert_eq!(saved[0].turns.len(), if succeeded { 2 } else { 1 });
            assert_eq!(
                saved[0].turns.last().and_then(|turn| turn.outcome),
                Some(if succeeded { TurnOutcome::Completed } else { TurnOutcome::Failed })
            );
            assert!(saved[0].pending_turn.is_none());
            assert!(coordinator.running_threads().is_empty());
            controller.cancel();
        });
    }
}

#[test]
fn test_shared_ask_cancellation_preserves_partial_answer_and_stops_provider() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let provider = AskSharedProvider::new(Some(ModelStopReason::EndTurn), true);
        let coordinator = coordinator(source(provider), &store);
        let home = home_with(&store);
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let controller =
            make_controller(&session, &output, observed, scripted_services(&home, spoken(&home, &coordinator)));
        controller.submit_composer("Keep my question");
        assert!(
            talk_support::wait_until(
                || asking(&session).is_some_and(|ask| ask.answer_text.as_deref() == Some("Orchid"))
            )
            .await
        );
        controller.cancel();
        assert!(
            talk_support::wait_until(
                || coordinator.running_threads().is_empty() && home.model().state().pending_questions().is_empty()
            )
            .await
        );
        let saved = ThreadStore::new(directory.path()).list();
        let first = saved.first().unwrap();
        assert_eq!(first.turns.first().map(|turn| turn.answer.as_str()), Some("Orchid"));
        assert_eq!(first.turns.first().and_then(|turn| turn.outcome), Some(TurnOutcome::Interrupted));
        assert_eq!(first.draft, "Keep my question");
        assert!(first.pending_turn.is_none());
        assert!(output.spoken.borrow().is_empty());
    });
}

#[test]
fn test_follow_up_waits_for_previous_presentation_lifetime() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().to_path_buf();
        let store = store(&root);
        let home = home_with(&store);
        let coordinator = coordinator(source(AskSharedProvider::new(Some(ModelStopReason::EndTurn), false)), &store);
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let release = Barrier::default();
        let retired = Rc::new(Cell::new(false));
        let outran = Rc::new(Cell::new(false));
        let requests = Rc::new(Cell::new(0));
        let completion: Rc<RefCell<Option<perry_engine::talk::session::Completion>>> = Rc::default();
        let run = {
            let (home, coordinator, release, retired, outran, requests, completion) = (
                home.clone(),
                coordinator.clone(),
                release.clone(),
                retired.clone(),
                outran.clone(),
                requests.clone(),
                completion.clone(),
            );
            move |input: AcceptedInput, spatial: Option<SpatialContext>| {
                requests.set(requests.get() + 1);
                let run = home.run_spoken_turn(input, spatial, &coordinator);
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
        let controller = make_controller(&session, &output, observed, scripted_services(&home, run));
        controller.submit_composer("First");
        assert!(talk_support::wait_until(|| asking(&session).is_some_and(|ask| ask.turn_count == 1)).await);
        let thread_id = asking(&session).expect("Missing Ask session").thread_id.unwrap();
        let transitioned = Rc::new(Cell::new(false));
        let marked = transitioned.clone();
        controller.after_current_answer(|| async { true }.boxed_local(), move |_| marked.set(true));
        talk_support::sleep_ms(30).await;
        assert!(!transitioned.get());
        controller.submit_composer("Follow up");
        home.join_input_saves().await;
        assert_eq!(requests.get(), 1);
        let waiting = ThreadStore::new(&root).thread(thread_id).unwrap();
        assert_eq!(
            waiting.waiting_inputs.unwrap_or_default().into_iter().map(|input| input.text).collect::<Vec<_>>(),
            ["Follow up"]
        );
        assert_eq!(waiting.turns.len(), 1);
        release.release();
        assert!(talk_support::wait_until(|| asking(&session).is_some_and(|ask| ask.turn_count == 2)).await);
        assert_eq!(requests.get(), 2);
        assert!(!outran.get(), "A follow-up outran presentation cleanup");
        assert!(!transitioned.get());
        let finished = store.thread(thread_id).unwrap();
        assert!(finished.waiting_inputs.unwrap_or_default().is_empty());
        controller.cancel();
        let pending = completion.borrow().clone();
        if let Some(pending) = pending {
            pending.await;
        }
    });
}

#[test]
fn test_an_ask_marks_capture_and_first_answer_text_in_order() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let provider = AskSharedProvider::new(Some(ModelStopReason::EndTurn), false);
        let coordinator = coordinator(source(provider.clone()), &store);
        let home = home_with(&store);
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let marks: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let mut services = scripted_services(&home, spoken(&home, &coordinator));
        services.mark = {
            let marks = marks.clone();
            Rc::new(move |name| marks.borrow_mut().push(name))
        };
        let controller = make_controller(&session, &output, observed, services);
        controller.submit_composer("Remember Orchid");
        assert!(talk_support::wait_until(|| asking(&session).is_some_and(|ask| !ask.is_working)).await);
        assert_eq!(*marks.borrow(), ["talk.capture_begin", "capture.done", "answer.first_text"]);
        controller.cancel();
    });
}
