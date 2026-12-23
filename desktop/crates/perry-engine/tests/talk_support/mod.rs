#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use futures::stream::StreamExt;
use perry_brain::geometry::CgPoint;
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_brain::tools::agent_loop::AgentLoopEvent;
use perry_contract::ui::Cue;
use perry_engine::executor::MainActor;
use perry_engine::session::controller::SessionController;
use perry_engine::talk::pointer_trace::{PointerTraceOptions, PointerTraceRecorder};
use perry_engine::talk::session::{
    AcceptedInput, FailureRecovery, GuideSpeechIdentity, TalkOutput, TalkRun, TalkServices, TalkSession,
};
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;
use perry_overlay::state::BuddyState;
use perry_voice::realtime::talk_voice::{TalkSpeechError, TalkSpeechInput, TalkSpeechOutput};
use tokio::sync::{Notify, mpsc};
use uuid::Uuid;

pub type Observed =
    futures::future::LocalBoxFuture<'static, Result<GuideObservation, perry_engine::talk::session::TalkError>>;

pub fn main_actor<F: Future>(future: F) -> F::Output {
    MainActor::new().unwrap().block_on(future)
}

pub async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// The Swift tests' `waitUntil`: up to 200 polls 10 ms apart.
pub async fn wait_until(predicate: impl Fn() -> bool) -> bool {
    for _ in 0..200 {
        if predicate() {
            return true;
        }
        sleep_ms(10).await;
    }
    predicate()
}

pub async fn yield_now() {
    tokio::task::yield_now().await;
}

#[derive(Default)]
pub struct OutputStub {
    pub statuses: RefCell<Vec<String>>,
    pub spoken: RefCell<Vec<String>>,
    pub buddy_states: RefCell<Vec<BuddyState>>,
    pub overlay_shows: Cell<usize>,
    pub failures: RefCell<Vec<(String, Option<FailureRecovery>)>>,
    pub cues: RefCell<Vec<Cue>>,
}

impl TalkOutput for OutputStub {
    fn show_overlay(&self) {
        self.overlay_shows.set(self.overlay_shows.get() + 1);
    }
    fn set_status(&self, status: &str) {
        self.statuses.borrow_mut().push(status.to_owned());
    }
    fn speak(&self, text: &str, _identity: GuideSpeechIdentity) {
        self.spoken.borrow_mut().push(text.to_owned());
    }
    fn play(&self, cue: Cue) {
        self.cues.borrow_mut().push(cue);
    }
    fn set_buddy_state(&self, state: BuddyState) {
        self.buddy_states.borrow_mut().push(state);
    }
    fn report_failure(&self, message: &str, recovery: Option<FailureRecovery>) {
        self.failures.borrow_mut().push((message.to_owned(), recovery));
        self.set_status(message);
    }
}

/// A held key's input: hears `text`, no words.
pub struct Input {
    pub text: String,
}

impl Input {
    pub fn new(text: &str) -> Rc<Self> {
        Rc::new(Self { text: text.to_owned() })
    }
}

#[async_trait(?Send)]
impl TalkSpeechInput for Input {
    async fn start(&self) -> Result<(), TalkSpeechError> {
        Ok(())
    }
    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        (self.text.clone(), Vec::new())
    }
    fn cancel(&self) {}
}

/// `StubTalkOutput`: never speaking.
#[derive(Default)]
pub struct SilentOutput {
    pub spoken: RefCell<Vec<String>>,
    pub shut_ups: Cell<usize>,
}

impl TalkSpeechOutput for SilentOutput {
    fn is_speaking(&self) -> bool {
        false
    }
    fn speak(&self, sentence: &str) {
        self.spoken.borrow_mut().push(sentence.to_owned());
    }
    fn shut_up(&self) {
        self.shut_ups.set(self.shut_ups.get() + 1);
    }
}

/// TalkCompletionTests' `Output`: each sentence speaks for 20 ms, or until released when held.
#[derive(Default)]
pub struct TimedOutput {
    pending: Cell<usize>,
    speaking: Cell<bool>,
    held: Cell<bool>,
    pub stopped: Cell<usize>,
    pub spoken: RefCell<Vec<String>>,
}

impl TimedOutput {
    pub fn set_speech_held(&self, held: bool) {
        self.held.set(held);
        if !held && self.pending.get() == 0 {
            self.speaking.set(false);
        }
    }
}

pub struct SharedTimedOutput(pub Rc<TimedOutput>);

impl TalkSpeechOutput for SharedTimedOutput {
    fn is_speaking(&self) -> bool {
        self.0.speaking.get()
    }
    fn speak(&self, sentence: &str) {
        let output = self.0.clone();
        output.spoken.borrow_mut().push(sentence.to_owned());
        output.pending.set(output.pending.get() + 1);
        output.speaking.set(true);
        tokio::task::spawn_local(async move {
            sleep_ms(20).await;
            output.pending.set(output.pending.get().saturating_sub(1));
            output.speaking.set(output.pending.get() > 0 || output.held.get());
        });
    }
    fn shut_up(&self) {
        self.0.pending.set(0);
        self.0.speaking.set(false);
        self.0.stopped.set(self.0.stopped.get() + 1);
    }
}

pub fn zero_tracer() -> PointerTraceRecorder {
    PointerTraceRecorder::new(Box::new(|| CgPoint::ZERO), PointerTraceOptions::default())
}

pub fn session_controller() -> Rc<RefCell<SessionController>> {
    Rc::new(RefCell::new(SessionController::new()))
}

pub fn overlay() -> Rc<perry_engine::overlay_cell::SharedOverlay> {
    perry_engine::overlay_cell::SharedOverlay::shared()
}

pub fn element(id: &str, role: Role, label: &str, frame: AXElementFrame, sensitivity: AXSensitivity) -> AXElement {
    let mut element = AXElement::new(id, role, Some(label), frame, true);
    element.sensitivity = sensitivity;
    element
}

pub fn frame(x: f64, y: f64, width: f64, height: f64) -> AXElementFrame {
    AXElementFrame { x, y, width, height }
}

pub fn editor_observation() -> GuideObservation {
    GuideObservation::new(AXSnapshot::new("com.example.Editor", "Document", Vec::new()))
}

/// A scripted run: its events arrive on `events`, finishing when the sender closes.
pub fn scripted_run(thread_id: Uuid, events: Vec<AgentLoopEvent>) -> TalkRun {
    TalkRun { thread_id, events: futures::stream::iter(events).boxed_local(), completion: None }
}

pub fn open_run(thread_id: Uuid) -> (TalkRun, mpsc::UnboundedSender<AgentLoopEvent>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let events = tokio_stream_from(receiver);
    (TalkRun { thread_id, events, completion: None }, sender)
}

pub fn tokio_stream_from(
    mut receiver: mpsc::UnboundedReceiver<AgentLoopEvent>,
) -> futures::stream::LocalBoxStream<'static, AgentLoopEvent> {
    futures::stream::poll_fn(move |cx| receiver.poll_recv(cx)).boxed_local()
}

pub fn accept_saved(text: &str, thread_id: Option<Uuid>) -> AcceptedInput {
    AcceptedInput::saved(thread_id.unwrap_or_else(Uuid::new_v4), text)
}

pub fn services_with(
    input: impl Fn() -> Rc<dyn TalkSpeechInput> + 'static,
    output: Rc<dyn TalkSpeechOutput>,
    capture: impl Fn() -> GuideObservation + 'static,
    run: impl Fn(AcceptedInput) -> TalkRun + 'static,
) -> TalkServices {
    let capture = Rc::new(capture);
    TalkServices::new(
        Rc::new(input),
        output,
        Rc::new(move || {
            let observation = capture();
            async move { Ok(observation) }.boxed_local()
        }),
        Rc::new(|text, thread_id, _| accept_saved(text, thread_id)),
        Rc::new(move |input, _| run(input)),
    )
}

pub fn talk_session(
    session: &Rc<RefCell<SessionController>>,
    overlay: &Rc<perry_engine::overlay_cell::SharedOverlay>,
    output: Rc<dyn TalkOutput>,
    services: TalkServices,
) -> TalkSession {
    TalkSession::new(session.clone(), overlay.clone(), output, services, zero_tracer())
}

/// `AsyncBarrier`.
#[derive(Clone, Default)]
pub struct Barrier {
    released: Rc<Cell<bool>>,
    notify: Rc<Notify>,
}

impl Barrier {
    pub async fn wait(&self) {
        while !self.released.get() {
            let notified = self.notify.notified();
            if self.released.get() {
                return;
            }
            notified.await;
        }
    }

    pub fn release(&self) {
        self.released.set(true);
        self.notify.notify_waiters();
    }
}

/// 1Password's app identifier on this system.
pub fn one_password_id() -> &'static str {
    perry_core::protected_apps::PROTECTED_APPS[1].current()[0]
}

/// TalkSessionAskTests' `observation(id:windowID:title:)`.
pub fn ask_observation(id: &str, window_id: Option<i64>, title: &str) -> GuideObservation {
    GuideObservation::new(AXSnapshot::new(
        "com.example.Editor",
        title,
        vec![element("save", Role::Button, "Save", frame(10.0, 20.0, 60.0, 24.0), AXSensitivity::Ordinary)],
    ))
    .identified(Some(42), window_id, Some(1))
    .with_window_bounds(frame(0.0, 0.0, 800.0, 600.0))
    .with_observation_id(id)
}

/// `scriptedRunner`: each run's events come from `script(call)` once it resolves, then the stream ends.
pub fn scripted_runner(
    on_run: impl Fn() + 'static,
    script: impl Fn(usize) -> futures::future::LocalBoxFuture<'static, Vec<AgentLoopEvent>> + 'static,
) -> TalkServices {
    let calls = Rc::new(Cell::new(0));
    TalkServices::new(
        Rc::new(|| -> Rc<dyn TalkSpeechInput> { Input::new("") }),
        Rc::new(SilentOutput::default()),
        Rc::new(|| async { Err(perry_engine::talk::session::TalkError::Cancelled) }.boxed_local()),
        Rc::new(|text, thread_id, _| accept_saved(text, thread_id)),
        Rc::new(move |input: AcceptedInput, _| {
            calls.set(calls.get() + 1);
            on_run();
            let events = script(calls.get());
            let (sender, receiver) = mpsc::unbounded_channel();
            tokio::task::spawn_local(async move {
                for event in events.await {
                    let _ = sender.send(event);
                }
            });
            TalkRun { thread_id: input.thread_id, events: tokio_stream_from(receiver), completion: None }
        }),
    )
}

pub fn answering(text: &str) -> Vec<AgentLoopEvent> {
    vec![
        AgentLoopEvent::TextDelta(text.to_owned()),
        AgentLoopEvent::Finished(perry_brain::tools::agent_loop::AgentFinish::Completed),
    ]
}
