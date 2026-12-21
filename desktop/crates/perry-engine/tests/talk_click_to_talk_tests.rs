mod talk_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use futures::FutureExt;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_contract::event::ShellEvent;
use perry_contract::state::talk::ClickState;
use perry_engine::talk::session::{
    AcceptedInput, ClickCallbacks, TalkRun, TalkServices, TalkSession, VoiceConversationInput,
};
use perry_voice::realtime::talk_voice::{TalkSpeechInput, TalkSpeechOutput};
use perry_voice::stt::DictationError;
use talk_support::{Input, OutputStub, main_actor, sleep_ms, tokio_stream_from, wait_until, yield_now};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

struct FakeInput {
    callbacks: ClickCallbacks,
    start_error: Option<DictationError>,
    start_calls: Cell<usize>,
    finish_calls: Cell<usize>,
    cancel_calls: Cell<usize>,
}

impl FakeInput {
    fn transcript(&self, text: &str) {
        (self.callbacks.on_transcript)(text.to_owned());
    }
    fn partial(&self, text: &str) {
        (self.callbacks.on_partial)(text.to_owned());
    }
    fn level(&self, time: f64, rms: f64) {
        (self.callbacks.on_level)(time, rms);
    }
}

struct SharedInput(Rc<FakeInput>);

impl VoiceConversationInput for SharedInput {
    fn start(&self) -> Result<(), DictationError> {
        self.0.start_calls.set(self.0.start_calls.get() + 1);
        match &self.0.start_error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }
    fn finish(&self) {
        self.0.finish_calls.set(self.0.finish_calls.get() + 1);
    }
    fn cancel(&self) {
        self.0.cancel_calls.set(self.0.cancel_calls.get() + 1);
    }
}

#[derive(Default)]
struct Probe {
    thread_id: Uuid,
    inputs: RefCell<Vec<Rc<FakeInput>>>,
    runs: RefCell<Vec<String>>,
    stopped: RefCell<Vec<Uuid>>,
    spoken: RefCell<Vec<String>>,
    shut_ups: Cell<usize>,
    clock: Cell<f64>,
    pending: RefCell<Option<mpsc::UnboundedSender<AgentLoopEvent>>>,
}

impl Probe {
    fn new() -> Rc<Self> {
        Rc::new(Self { thread_id: Uuid::new_v4(), clock: Cell::new(100.0), ..Self::default() })
    }

    fn input(&self, index: usize) -> Rc<FakeInput> {
        self.inputs.borrow()[index].clone()
    }

    fn yield_event(&self, event: AgentLoopEvent) {
        if let Some(pending) = self.pending.borrow().as_ref() {
            let _ = pending.send(event);
        }
    }

    fn finish(&self) {
        self.pending.borrow_mut().take();
    }
}

struct FakeOutput(Rc<Probe>);

impl TalkSpeechOutput for FakeOutput {
    fn is_speaking(&self) -> bool {
        false
    }
    fn speak(&self, sentence: &str) {
        self.0.spoken.borrow_mut().push(sentence.to_owned());
    }
    fn shut_up(&self) {
        self.0.shut_ups.set(self.0.shut_ups.get() + 1);
    }
}

type Events = Rc<dyn Fn(&Probe)>;

fn completes() -> Events {
    Rc::new(|probe: &Probe| {
        probe.yield_event(AgentLoopEvent::Finished(AgentFinish::Completed));
        probe.finish();
    })
}

fn granted() -> Rc<dyn Fn() -> futures::future::LocalBoxFuture<'static, bool>> {
    Rc::new(|| async { true }.boxed_local())
}

fn make_session(
    probe: &Rc<Probe>,
    permission: Rc<dyn Fn() -> futures::future::LocalBoxFuture<'static, bool>>,
    silence_timeout: f64,
    events: Events,
) -> TalkSession {
    let thread_id = probe.thread_id;
    let runs = probe.clone();
    let inputs = probe.clone();
    let stops = probe.clone();
    let clock = probe.clone();
    let mut services = TalkServices::new(
        Rc::new(|| -> Rc<dyn TalkSpeechInput> { Input::new("") }),
        Rc::new(FakeOutput(probe.clone())),
        Rc::new(|| async { Err(perry_engine::talk::session::TalkError::Cancelled) }.boxed_local()),
        Rc::new(move |text, _, _| AcceptedInput::saved(thread_id, text)),
        Rc::new(move |input: AcceptedInput, _| {
            runs.runs.borrow_mut().push(input.request.text.clone());
            let (sender, receiver) = mpsc::unbounded_channel();
            *runs.pending.borrow_mut() = Some(sender);
            events(&runs);
            TalkRun { thread_id: input.thread_id, events: tokio_stream_from(receiver), completion: None }
        }),
    );
    services.request_permission = permission;
    services.make_click_input = Rc::new(move |callbacks| {
        let input = Rc::new(FakeInput {
            callbacks,
            start_error: None,
            start_calls: Cell::new(0),
            finish_calls: Cell::new(0),
            cancel_calls: Cell::new(0),
        });
        inputs.inputs.borrow_mut().push(input.clone());
        Rc::new(SharedInput(input))
    });
    services.stop = Rc::new(move |id| stops.stopped.borrow_mut().push(id));
    services.speech_drain = Some(Rc::new(|| async {}.boxed_local()));
    services.now = Rc::new(move || clock.clock.get());
    services.silence_timeout = silence_timeout;
    services.final_transcript_timeout = 0.2;
    talk_support::talk_session(
        &talk_support::session_controller(),
        &talk_support::overlay(),
        Rc::new(OutputStub::default()),
        services,
    )
}

async fn hear(input: &FakeInput, probe: &Probe, seconds: f64, rms: f64) {
    for _ in 0..(seconds / 0.02).round() as usize {
        probe.clock.set(probe.clock.get() + 0.02);
        input.level(probe.clock.get(), rms);
    }
    for _ in 0..50 {
        yield_now().await;
    }
}

#[test]
fn test_new_conversation_clears_old_turn_and_rejects_late_answer() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 0.2, Rc::new(|_: &Probe| {}));
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        probe.input(0).transcript("First question");
        assert!(wait_until(|| probe.runs.borrow().len() == 1).await);
        probe.yield_event(AgentLoopEvent::TextDelta("First answer.".into()));
        assert!(wait_until(|| !session.answer().is_empty()).await);
        session.reset_conversation();
        probe.yield_event(AgentLoopEvent::TextDelta("Late answer.".into()));
        probe.finish();
        yield_now().await;
        assert_eq!(session.click_state(), ClickState::Idle);
        assert_eq!(session.transcript(), "");
        assert_eq!(session.answer(), "");
        assert_eq!(session.error(), None);
        assert_eq!(*probe.stopped.borrow(), [probe.thread_id]);
    });
}

#[test]
fn test_cancel_during_permission_await_never_starts_recording() {
    main_actor(async {
        let probe = Probe::new();
        let requested = Rc::new(Cell::new(false));
        let answer: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
        let (flag, slot) = (requested.clone(), answer.clone());
        let session = make_session(
            &probe,
            Rc::new(move || {
                flag.set(true);
                let (sender, receiver) = oneshot::channel();
                *slot.borrow_mut() = Some(sender);
                async move { receiver.await.unwrap_or(false) }.boxed_local()
            }),
            0.2,
            completes(),
        );
        session.start_click(false);
        assert_eq!(session.click_state(), ClickState::RequestingPermission);
        assert!(wait_until(|| requested.get()).await);

        session.cancel_click();
        if let Some(sender) = answer.borrow_mut().take() {
            let _ = sender.send(true);
        }
        sleep_ms(100).await;

        assert_eq!(session.click_state(), ClickState::Idle);
        assert_eq!(probe.inputs.borrow().len(), 1);
        assert_eq!(probe.input(0).start_calls.get(), 0);
        assert_eq!(probe.input(0).cancel_calls.get(), 1);
        assert!(probe.runs.borrow().is_empty());
    });
}

#[test]
fn cancel_made_while_permission_is_answered_never_starts_recording() {
    main_actor(async {
        let probe = Probe::new();
        let slot: Rc<RefCell<Option<TalkSession>>> = Rc::default();
        let prompt = slot.clone();
        let session = make_session(
            &probe,
            Rc::new(move || {
                let prompt = prompt.clone();
                futures::future::poll_fn(move |_| {
                    if let Some(session) = prompt.borrow().as_ref() {
                        session.cancel_click();
                    }
                    std::task::Poll::Ready(true)
                })
                .boxed_local()
            }),
            0.2,
            completes(),
        );
        *slot.borrow_mut() = Some(session.clone());
        session.start_click(false);
        sleep_ms(100).await;

        assert_eq!(session.click_state(), ClickState::Idle);
        assert_eq!(probe.input(0).start_calls.get(), 0);
        assert!(probe.runs.borrow().is_empty());
        slot.borrow_mut().take();
    });
}

#[test]
fn test_permission_denial_can_recover_without_reusing_capture() {
    main_actor(async {
        let probe = Probe::new();
        let granted = Rc::new(Cell::new(false));
        let current = granted.clone();
        let session = make_session(
            &probe,
            Rc::new(move || {
                let answer = current.get();
                async move { answer }.boxed_local()
            }),
            0.2,
            completes(),
        );
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Failed).await);
        assert_eq!(probe.input(0).start_calls.get(), 0);
        assert_eq!(probe.input(0).cancel_calls.get(), 1);
        assert!(session.error().is_some());
        assert!(probe.runs.borrow().is_empty());

        granted.set(true);
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        assert_eq!(probe.inputs.borrow().len(), 2);
        assert_eq!(probe.input(1).start_calls.get(), 1);
        assert_eq!(session.error(), None);
        probe.input(0).transcript("Stale capture");
        probe.input(1).transcript("Try again");
        assert!(wait_until(|| session.click_state() == ClickState::Idle).await);
        assert_eq!(*probe.runs.borrow(), ["Try again"]);
    });
}

#[test]
fn test_delivers_at_most_one_submission_per_capture() {
    main_actor(async {
        let probe = Probe::new();
        let completions = Rc::new(Cell::new(0));
        let session = make_session(&probe, granted(), 0.2, completes());
        let counter = completions.clone();
        session.set_on_turn_completed(move || counter.set(counter.get() + 1));
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        let input = probe.input(0);
        input.partial("hello");
        assert!(wait_until(|| session.transcript() == "hello").await);

        input.transcript("hello there");
        input.transcript("hello there again");

        assert!(wait_until(|| session.click_state() == ClickState::Idle).await);
        assert_eq!(probe.runs.borrow().len(), 1);
        assert_eq!(completions.get(), 1);
    });
}

#[test]
fn test_silence_after_a_clear_question_ends_the_turn() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 30.0, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        let input = probe.input(0);

        hear(&input, &probe, 0.4, 0.001).await;
        hear(&input, &probe, 0.8, 0.05).await;
        input.partial("What time is it in Tokyo?");
        assert!(wait_until(|| session.transcript() == "What time is it in Tokyo?").await);
        hear(&input, &probe, 0.4, 0.001).await;
        assert_eq!(input.finish_calls.get(), 0);
        hear(&input, &probe, 0.2, 0.001).await;
        assert!(wait_until(|| input.finish_calls.get() == 1).await);
        input.transcript("What time is it in Tokyo?");

        assert!(wait_until(|| probe.runs.borrow().len() == 1).await);
        assert_eq!(*probe.runs.borrow(), ["What time is it in Tokyo?"]);
    });
}

#[test]
fn test_filler_pause_keeps_listening_until_the_sentence_ends() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 30.0, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        let input = probe.input(0);

        hear(&input, &probe, 0.4, 0.001).await;
        hear(&input, &probe, 0.8, 0.05).await;
        input.partial("Open my notes and um");
        assert!(wait_until(|| session.transcript() == "Open my notes and um").await);
        hear(&input, &probe, 1.0, 0.001).await;
        assert_eq!(session.click_state(), ClickState::Listening);
        assert_eq!(input.finish_calls.get(), 0);

        hear(&input, &probe, 0.6, 0.05).await;
        input.partial("Open my notes and um the budget one.");
        assert!(wait_until(|| session.transcript() == "Open my notes and um the budget one.").await);
        hear(&input, &probe, 1.0, 0.001).await;
        assert!(wait_until(|| input.finish_calls.get() == 1).await);
    });
}

#[test]
fn test_input_that_goes_quiet_after_finish_still_settles() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 30.0, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        let input = probe.input(0);
        hear(&input, &probe, 0.4, 0.001).await;
        hear(&input, &probe, 0.6, 0.05).await;
        input.partial("Open my notes.");
        assert!(wait_until(|| session.transcript() == "Open my notes.").await);
        hear(&input, &probe, 1.0, 0.001).await;
        assert!(wait_until(|| input.finish_calls.get() == 1).await);

        assert!(wait_until(|| probe.runs.borrow().len() == 1).await);

        assert_eq!(*probe.runs.borrow(), ["Open my notes."]);
    });
}

#[test]
fn test_send_now_submits_speech_but_discards_silence() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 30.0, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        session.send_now();
        assert_eq!(session.click_state(), ClickState::Idle);
        assert_eq!(probe.input(0).cancel_calls.get(), 1);

        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        probe.input(1).partial("Open my notes");
        assert!(wait_until(|| session.transcript() == "Open my notes").await);
        session.send_now();
        assert_eq!(session.click_state(), ClickState::Thinking);
        assert_eq!(probe.input(1).finish_calls.get(), 1);
        assert!(wait_until(|| *probe.runs.borrow() == ["Open my notes"]).await);
    });
}

#[test]
fn test_meters_follow_the_voice_and_the_ending_silence() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 30.0, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        let input = probe.input(0);
        hear(&input, &probe, 0.4, 0.001).await;
        hear(&input, &probe, 0.6, 0.05).await;
        assert!(session.level() > 0.5);
        assert_eq!(session.end_progress(), 0.0);
        input.partial("Open my notes");
        assert!(wait_until(|| session.transcript() == "Open my notes").await);
        hear(&input, &probe, 0.5, 0.001).await;
        assert!(session.level() < 0.2);
        assert!((session.end_progress() - 0.47).abs() <= 0.05, "end progress {}", session.end_progress());
    });
}

#[test]
fn test_return_sends_and_escape_cancels_in_the_listening_view() {
    main_actor(async {
        for event in [ShellEvent::ClickSendNow, ShellEvent::ClickCancel] {
            let probe = Probe::new();
            let session = make_session(&probe, granted(), 30.0, completes());
            session.start_click(false);
            assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
            probe.input(0).partial("Open my notes");
            assert!(wait_until(|| session.transcript() == "Open my notes").await);
            assert!(session.handle(&event));
            assert!(wait_until(|| session.click_state() != ClickState::Listening).await);
            if event == ShellEvent::ClickSendNow {
                assert_eq!(probe.input(0).finish_calls.get(), 1);
            } else {
                assert_eq!(session.click_state(), ClickState::Idle);
                assert_eq!(probe.input(0).cancel_calls.get(), 1);
            }
        }
    });
}

#[test]
fn test_no_speech_ends_listening_with_actionable_error() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 30.0, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);

        hear(&probe.input(0), &probe, 8.1, 0.001).await;

        assert!(wait_until(|| session.click_state() == ClickState::Failed).await);
        assert_eq!(probe.input(0).cancel_calls.get(), 1);
        assert!(session.error().is_some());
        assert!(probe.runs.borrow().is_empty());
    });
}

#[test]
fn test_silence_timeout_stops_listening_with_actionable_error() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 0.2, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);

        assert!(wait_until(|| session.click_state() == ClickState::Failed).await);

        assert_eq!(probe.input(0).cancel_calls.get(), 1);
        assert!(session.error().is_some());
        assert!(probe.runs.borrow().is_empty());
    });
}

#[test]
fn test_cancel_after_partial_stops_capture_and_rejects_final_transcript() {
    main_actor(async {
        let probe = Probe::new();
        let session = make_session(&probe, granted(), 0.2, completes());
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        let input = probe.input(0);
        input.partial("unfinished request");
        assert!(wait_until(|| session.transcript() == "unfinished request").await);

        session.cancel_click();
        input.transcript("unfinished request completed late");
        sleep_ms(250).await;

        assert_eq!(session.click_state(), ClickState::Idle);
        assert_eq!(input.cancel_calls.get(), 1);
        assert_eq!(input.finish_calls.get(), 0);
        assert!(probe.runs.borrow().is_empty());
        assert_eq!(session.error(), None);
    });
}

#[test]
fn test_failed_run_can_be_retried() {
    main_actor(async {
        let probe = Probe::new();
        let succeed = Rc::new(Cell::new(false));
        let flag = succeed.clone();
        let session = make_session(
            &probe,
            granted(),
            0.2,
            Rc::new(move |probe: &Probe| {
                if flag.get() {
                    probe.yield_event(AgentLoopEvent::TextDelta("Done. ".into()));
                }
                probe.yield_event(AgentLoopEvent::Finished(if flag.get() {
                    AgentFinish::Completed
                } else {
                    AgentFinish::Failed("No model.".into())
                }));
                probe.finish();
            }),
        );
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        probe.input(0).transcript("first");
        assert!(wait_until(|| session.click_state() == ClickState::Failed).await);
        assert_eq!(session.error().as_deref(), Some("No model."));

        succeed.set(true);
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        probe.input(1).transcript("second");

        assert!(wait_until(|| session.click_state() == ClickState::Idle).await);
        assert_eq!(*probe.runs.borrow(), ["first", "second"]);
        assert_eq!(*probe.spoken.borrow(), ["Done."]);
        assert_eq!(session.error(), None);
    });
}

#[test]
fn test_cancel_during_turn_stops_provider_and_blocks_late_speech() {
    main_actor(async {
        let probe = Probe::new();
        let completions = Rc::new(Cell::new(0));
        let session = make_session(
            &probe,
            granted(),
            0.2,
            Rc::new(|probe: &Probe| probe.yield_event(AgentLoopEvent::TextDelta("Working. ".into()))),
        );
        let counter = completions.clone();
        session.set_on_turn_completed(move || counter.set(counter.get() + 1));
        session.start_click(false);
        assert!(wait_until(|| session.click_state() == ClickState::Listening).await);
        probe.input(0).transcript("do it");
        assert!(wait_until(|| *probe.spoken.borrow() == ["Working."]).await);

        session.cancel_click();

        assert_eq!(session.click_state(), ClickState::Idle);
        assert_eq!(*probe.stopped.borrow(), [probe.thread_id]);
        assert_eq!(probe.shut_ups.get(), 1);

        probe.yield_event(AgentLoopEvent::TextDelta("Late. ".into()));
        probe.yield_event(AgentLoopEvent::Finished(AgentFinish::Completed));
        sleep_ms(50).await;

        assert_eq!(*probe.spoken.borrow(), ["Working."]);
        assert_eq!(completions.get(), 0);
    });
}
