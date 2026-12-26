//! `App/Talk/TalkSession.swift` and `TalkSession+Ask.swift`: hold the talk key
//! and speak, type a question, or click to talk; Perry reads the window in
//! front, answers aloud, draws on it, or hands the request to the guide.
//!
//! Where the Mac wrote SwiftUI state (`overlayState.voiceState`,
//! `buddyState`, `@Published` click state) this changes the `overlay` and
//! `talk` slices, which the shell renders. Swift task cancellation is
//! `AbortHandle::abort`: an aborted turn stops at its next await, so nothing
//! after it is read, sent or spoken.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::future::Future;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::{LocalBoxFuture, Shared};
use futures::stream::LocalBoxStream;
use futures::{FutureExt, StreamExt};
use perry_brain::geometry::CgRect;
use perry_brain::model_types::{ModelProviderError, ModelProviderErrorKind};
use perry_brain::talk::deixis_resolver::{DeixisResolver, TraceSample};
use perry_brain::talk::inline_markup_parser::InlineMarkupParser;
use perry_brain::talk::sentence_chunker::SentenceChunker;
use perry_brain::talk::talk_prompt::ElementIndex;
use perry_brain::talk::tool_surface::OBSERVE_TOOLS;
use perry_brain::thread_store::WaitingInput;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoop, AgentLoopEvent};
use perry_contract::event::ShellEvent;
use perry_contract::state::talk::{ClickState, TalkSlice};
use perry_contract::ui::Cue;
use perry_core::date::Date;
use perry_core::end_of_turn_detector::{EndOfTurnDetector, Event as TurnEvent, Parameters};
use perry_drivers::models::screen::ScreenTargetHint;
use perry_guide::guide_plan::{GuideError, GuideObservation, GuideTargetValidator};
use perry_guide::guide_support::{GuideIntentParser, Intent};
use perry_overlay::state::{BuddyState, VoicePhase};
use perry_platform::image_codec::{ImageCodec, RustImageCodec};
use perry_voice::realtime::talk_voice::{TalkSpeechInput, TalkSpeechOutput};
use perry_voice::stt::DictationError;
use tokio::task::AbortHandle;
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::agent::coordinator::{SpatialContext, failure_reason};
use crate::agent::observations::observed_elements;
use crate::session::controller::{AskSessionState, SessionController, SessionState, TalkSessionState};
use crate::settings::SettingsPage;
use crate::talk::context::TalkContextKey;
use crate::talk::marks::{TalkMarks, WindowFrame};
use crate::talk::pointer_trace::PointerTraceRecorder;
use crate::voice::dictation::DictationController;

/// `TalkSession.Phase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Listening,
    Thinking,
    Speaking,
}

/// Answers longer than this do not fit the bubble.
pub const BUBBLE_CAPACITY: usize = 150;
/// The talk key is released a moment before the last word ends.
pub const RELEASE_TAIL: Duration = Duration::from_millis(250);

pub const STILL_ON_LAST_TASK: &str = if cfg!(target_os = "macos") {
    "I’m still on your last task. Finish or stop it, then hold ⌃⌥ again."
} else {
    "I’m still on your last task. Finish or stop it, then hold Ctrl+Alt again."
};
pub const COULD_NOT_START_LISTENING: &str = if cfg!(target_os = "macos") {
    "I couldn’t start listening. Hold ⌃⌥ to try again."
} else {
    "I couldn’t start listening. Hold Ctrl+Alt to try again."
};
pub const DID_NOT_CATCH: &str = if cfg!(target_os = "macos") {
    "I didn’t catch that. Hold ⌃⌥ and try again."
} else {
    "I didn’t catch that. Hold Ctrl+Alt and try again."
};
pub const CANNOT_SEE_SCREEN: &str =
    "I can’t see your screen. Until you turn on Screen Recording, I answer from window text.";
pub const SOUND_IS_OFF: &str = "Your sound is off, so the full answer is in our conversation.";
pub const ANSWER_ENDED_UNEXPECTEDLY: &str =
    "The spoken answer ended unexpectedly. Your question and partial answer are still shown.";
pub const COULD_NOT_FINISH: &str = "I couldn’t finish that answer. Try again.";
pub const COULD_NOT_HEAR: &str = "I couldn’t hear that. Try again.";
pub const NEED_MIC_ACCESS: &str = if cfg!(target_os = "macos") {
    "I need microphone and speech recognition access. Turn both on for Perry in System Settings."
} else if cfg!(windows) {
    "I need microphone access. Turn it on for Perry in Windows Settings > Privacy & security > Microphone."
} else {
    crate::voice::controller::NO_SOUND_SERVER
};
pub const COULD_NOT_START_MIC: &str = "I couldn’t start listening. Check your microphone.";
pub const HEARD_NOTHING: &str = "I didn’t hear anything. Check your microphone.";
pub const CLICK_DID_NOT_CATCH: &str = "I didn’t catch that. Try again.";
pub const ANSWER_STOPPED: &str = "My answer stopped before it finished. Try again.";
pub const COULD_NOT_START_QUESTION: &str = "I couldn’t start that question.";
pub const FINISH_BEFORE_ASKING: &str = "Finish or dismiss what I’m doing before you ask.";
pub const LOOKING: &str = "Looking at the screen…";
pub const ASK_FOLLOW_UP: &str = "Ask a follow-up or press Esc to finish.";
pub const ASK_ENDED_EARLY: &str = "The answer ended before completion. Try again.";

/// What ended a turn. Swift threw any `Error`; these are the kinds Talk tells apart.
#[derive(Debug, Clone, PartialEq)]
pub enum TalkError {
    /// `CancellationError`.
    Cancelled,
    /// A `LocalizedError`: its description is shown as is.
    Localized(String),
    /// Any other error, shown inside a sentence.
    Other(String),
    /// `TalkSession.ResponseError`: the model's answer did not complete.
    Response(String),
    Provider(ModelProviderError),
}

impl TalkError {
    /// `TalkSession.failureText(_:)`.
    pub fn failure_text(&self) -> String {
        match self {
            Self::Localized(message) | Self::Response(message) => message.clone(),
            Self::Provider(error) => error.message.clone(),
            Self::Cancelled => format!("I couldn’t answer that ({}). Try again.", "CancellationError()"),
            Self::Other(description) => format!("I couldn’t answer that ({description}). Try again."),
        }
    }
}

/// What Talk says when no app window is open to look at.
pub const NO_WINDOW_TO_SEE: &str =
    "I couldn’t find a window to look at. Open the app you’re asking about, then ask again.";

impl From<GuideError> for TalkError {
    fn from(error: GuideError) -> Self {
        match error {
            GuideError::Cancelled => Self::Cancelled,
            GuideError::Planner(error) => Self::Localized(error.to_string()),
            GuideError::Other(error)
                if error.downcast_ref::<crate::talk::observer::ObserveFailure>()
                    == Some(&crate::talk::observer::ObserveFailure::NoTargetWindow) =>
            {
                Self::Localized(NO_WINDOW_TO_SEE.into())
            }
            GuideError::Other(error) => Self::Other(error.to_string()),
        }
    }
}

/// `PrivacyPane`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyPane {
    Accessibility,
    ScreenRecording,
    InputMonitoring,
    Microphone,
}

/// `FailureRecovery`: the link a failure notice offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureRecovery {
    Settings(SettingsPage),
    Privacy(PrivacyPane),
    Thread(Uuid),
}

/// `GuideSpeechIdentity`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideSpeechIdentity {
    pub guide_id: Uuid,
    pub scope_id: Uuid,
    pub step_id: Option<Uuid>,
    pub text: String,
}

/// The part of `GuideSessionOutput` a talk session uses: the notch status,
/// failure notices, cues and the companion's mood.
pub trait TalkOutput {
    fn show_overlay(&self);
    fn set_status(&self, status: &str);
    fn speak(&self, text: &str, identity: GuideSpeechIdentity);
    fn play(&self, cue: Cue);
    fn set_buddy_state(&self, state: BuddyState);
    fn report_failure(&self, message: &str, _recovery: Option<FailureRecovery>) {
        self.set_status(message);
    }
    fn clear_failure(&self) {}
}

/// `VoiceConversationInput`: the microphone of a click-to-talk turn.
pub trait VoiceConversationInput {
    fn start(&self) -> Result<(), DictationError>;
    fn finish(&self);
    fn cancel(&self);
}

impl VoiceConversationInput for DictationController {
    fn start(&self) -> Result<(), DictationError> {
        DictationController::start(self)
    }

    fn finish(&self) {
        DictationController::finish(self);
    }

    fn cancel(&self) {
        DictationController::cancel(self);
    }
}

/// What a click-to-talk input reports. Each call is moved onto the main actor.
pub struct ClickCallbacks {
    pub on_timeout_transcript: Box<dyn Fn(String)>,
    pub on_transcript: Box<dyn Fn(String)>,
    pub on_partial: Box<dyn Fn(String)>,
    /// `(seconds, rms)`.
    pub on_level: Box<dyn Fn(f64, f64)>,
    pub on_failure: Box<dyn Fn(DictationError)>,
}

/// `HomeController.AcceptedInput.saved`, awaitable any number of times.
pub type Saved = Shared<LocalBoxFuture<'static, Result<(), TalkError>>>;
/// A run's presentation lifetime (`completion`), awaitable any number of times.
pub type Completion = Shared<LocalBoxFuture<'static, ()>>;

/// `HomeController.AcceptedInput`: a question the conversation has taken, and its save.
#[derive(Clone)]
pub struct AcceptedInput {
    pub thread_id: Uuid,
    pub request: WaitingInput,
    pub saved: Saved,
}

impl AcceptedInput {
    pub fn new(
        thread_id: Uuid,
        request: WaitingInput,
        saved: impl Future<Output = Result<(), TalkError>> + 'static,
    ) -> Self {
        Self { thread_id, request, saved: saved.boxed_local().shared() }
    }

    /// An input whose save has already finished.
    pub fn saved(thread_id: Uuid, text: &str) -> Self {
        Self::new(thread_id, WaitingInput::new(Uuid::new_v4(), text, Date::now()), async { Ok(()) })
    }
}

/// What `run` returns: the conversation, its events, and how long its presentation lasts.
pub struct TalkRun {
    pub thread_id: Uuid,
    pub events: LocalBoxStream<'static, AgentLoopEvent>,
    pub completion: Option<Completion>,
}

pub type MakeInput = Rc<dyn Fn() -> Rc<dyn TalkSpeechInput>>;
pub type Capture = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<GuideObservation, TalkError>>>;
pub type AcceptInput = Rc<dyn Fn(&str, Option<Uuid>, Option<TalkContextKey>) -> AcceptedInput>;
pub type Run = Rc<dyn Fn(AcceptedInput, Option<SpatialContext>) -> TalkRun>;
pub type Guide = Rc<dyn Fn(AcceptedInput, SpatialContext, bool)>;
pub type WaitForConversation = Rc<dyn Fn(Uuid) -> LocalBoxFuture<'static, ()>>;
pub type SkillFor = Rc<dyn Fn(&GuideObservation) -> Option<String>>;
pub type MakeClickInput = Rc<dyn Fn(ClickCallbacks) -> Rc<dyn VoiceConversationInput>>;

/// `TalkSession.Services`.
#[derive(Clone)]
pub struct TalkServices {
    pub make_input: MakeInput,
    pub output: Rc<dyn TalkSpeechOutput>,
    pub capture: Capture,
    pub composer_request: Rc<dyn Fn(crate::session::command_router::SpokenRequest)>,
    pub accept_input: AcceptInput,
    pub target_hint: Rc<dyn Fn() -> ScreenTargetHint>,
    /// The circled area in screen points, sent to the model as a close-up.
    pub circled_area: Rc<dyn Fn() -> Option<CgRect>>,
    pub run: Run,
    pub wait_for_conversation: WaitForConversation,
    pub guide: Option<Guide>,
    pub warm: Rc<dyn Fn() -> LocalBoxFuture<'static, ()>>,
    pub skill: SkillFor,
    /// Microphone and speech recognition access for click to talk. The app
    /// wires the voice controller's check; unwired, it is refused.
    pub request_permission: Rc<dyn Fn() -> LocalBoxFuture<'static, bool>>,
    pub make_click_input: MakeClickInput,
    pub stop: Rc<dyn Fn(Uuid)>,
    pub click_output: Option<Rc<dyn TalkSpeechOutput>>,
    pub speech_drain: Option<Rc<dyn Fn() -> LocalBoxFuture<'static, ()>>>,
    /// Seconds on a steady clock.
    pub now: Rc<dyn Fn() -> f64>,
    pub silence_timeout: f64,
    pub final_transcript_timeout: f64,
    /// `SpeechOutput.speechIsAudible()`.
    pub speech_audible: Rc<dyn Fn() -> bool>,
    /// `CGPreflightScreenCaptureAccess()`.
    pub screen_recording_granted: Rc<dyn Fn() -> bool>,
    pub codec: Arc<dyn ImageCodec>,
    /// Where a window is now, so marks follow it.
    pub window_frame: WindowFrame,
    /// `PerfMark.mark`: a fixed latency marker name, never anything heard or read.
    pub mark: Rc<dyn Fn(&'static str)>,
}

struct RefusedInput;

impl VoiceConversationInput for RefusedInput {
    fn start(&self) -> Result<(), DictationError> {
        Err(DictationError::Unavailable)
    }
    fn finish(&self) {}
    fn cancel(&self) {}
}

impl TalkServices {
    pub fn new(
        make_input: MakeInput,
        output: Rc<dyn TalkSpeechOutput>,
        capture: Capture,
        accept_input: AcceptInput,
        run: Run,
    ) -> Self {
        let epoch = Instant::now();
        Self {
            make_input,
            output,
            capture,
            composer_request: Rc::new(|_| {}),
            accept_input,
            target_hint: Rc::new(ScreenTargetHint::default),
            circled_area: Rc::new(|| None),
            run,
            wait_for_conversation: Rc::new(|_| async {}.boxed_local()),
            guide: None,
            warm: Rc::new(|| async {}.boxed_local()),
            skill: Rc::new(|_| None),
            request_permission: Rc::new(|| async { false }.boxed_local()),
            make_click_input: Rc::new(|_| Rc::new(RefusedInput)),
            stop: Rc::new(|_| {}),
            click_output: None,
            speech_drain: None,
            now: Rc::new(move || epoch.elapsed().as_secs_f64()),
            silence_timeout: 20.0,
            final_transcript_timeout: 2.0,
            speech_audible: Rc::new(|| true),
            screen_recording_granted: Rc::new(|| true),
            codec: Arc::new(RustImageCodec),
            window_frame: Rc::new(|_| None),
            mark: Rc::new(|_| {}),
        }
    }
}

#[derive(Clone)]
struct Job<T: Clone + 'static> {
    abort: AbortHandle,
    done: Shared<LocalBoxFuture<'static, Option<T>>>,
}

impl<T: Clone + 'static> Job<T> {
    fn spawn(future: impl Future<Output = T> + 'static) -> Self {
        let handle = tokio::task::spawn_local(future);
        let abort = handle.abort_handle();
        Self { abort, done: async move { handle.await.ok() }.boxed_local().shared() }
    }

    fn cancel(&self) {
        self.abort.abort();
    }

    async fn value(&self) -> Option<T> {
        self.done.clone().await
    }
}

fn cancel_job<T: Clone + 'static>(job: Option<Job<T>>) {
    if let Some(job) = job {
        job.cancel();
    }
}

fn abort(handle: Option<AbortHandle>) {
    if let Some(handle) = handle {
        handle.abort();
    }
}

struct State {
    phase: Phase,
    click_generation: u64,
    click_input: Option<Rc<dyn VoiceConversationInput>>,
    click_permission_task: Option<AbortHandle>,
    click_finalize_task: Option<AbortHandle>,
    click_silence_task: Option<AbortHandle>,
    click_turn_task: Option<AbortHandle>,
    click_opened_for_reply: bool,
    click_thread_id: Option<Uuid>,
    click_submitted: bool,
    click_detector: Option<EndOfTurnDetector>,
    click_metered_at: f64,
    screen_access_notice_shown: bool,
    input: Option<Rc<dyn TalkSpeechInput>>,
    input_start: Option<AbortHandle>,
    warm_task: Option<Job<()>>,
    capture_task: Option<Job<Result<GuideObservation, TalkError>>>,
    turn_task: Option<Job<()>>,
    presentation_task: Option<Completion>,
    ask_transition_task: Option<Job<()>>,
    ask_input_save_task: Option<Job<bool>>,
    active_ask_id: Option<Uuid>,
    answer_text: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            click_generation: 0,
            click_input: None,
            click_permission_task: None,
            click_finalize_task: None,
            click_silence_task: None,
            click_turn_task: None,
            click_opened_for_reply: false,
            click_thread_id: None,
            click_submitted: false,
            click_detector: None,
            click_metered_at: f64::NEG_INFINITY,
            screen_access_notice_shown: false,
            input: None,
            input_start: None,
            warm_task: None,
            capture_task: None,
            turn_task: None,
            presentation_task: None,
            ask_transition_task: None,
            ask_input_save_task: None,
            active_ask_id: None,
            answer_text: String::new(),
        }
    }
}

struct Inner {
    session: Rc<RefCell<SessionController>>,
    overlay: Rc<crate::overlay_cell::SharedOverlay>,
    output: Rc<dyn TalkOutput>,
    services: TalkServices,
    tracer: PointerTraceRecorder,
    marks: TalkMarks,
    state: RefCell<State>,
    slice: RefCell<TalkSlice>,
    on_turn_completed: RefCell<Option<Rc<dyn Fn()>>>,
    on_slice_change: RefCell<Option<SliceListener>>,
}

/// `TalkSession`. Main actor only; clones share one session.
#[derive(Clone)]
pub struct TalkSession {
    inner: Rc<Inner>,
}

fn trimmed(text: &str) -> &str {
    perry_core::text::trim(text)
}

impl TalkSession {
    pub fn new(
        session: Rc<RefCell<SessionController>>,
        overlay: Rc<crate::overlay_cell::SharedOverlay>,
        output: Rc<dyn TalkOutput>,
        services: TalkServices,
        tracer: PointerTraceRecorder,
    ) -> Self {
        let marks = TalkMarks::new(overlay.clone(), services.codec.clone(), services.window_frame.clone());
        Self {
            inner: Rc::new(Inner {
                session,
                overlay,
                output,
                services,
                tracer,
                marks,
                state: RefCell::new(State::default()),
                slice: RefCell::new(TalkSlice::default()),
                on_turn_completed: RefCell::new(None),
                on_slice_change: RefCell::new(None),
            }),
        }
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    fn state(&self) -> Ref<'_, State> {
        self.inner.state.borrow()
    }

    fn state_mut(&self) -> RefMut<'_, State> {
        self.inner.state.borrow_mut()
    }

    fn services(&self) -> &TalkServices {
        &self.inner.services
    }

    /// Called after a spoken or clicked turn's answer completes.
    pub fn set_on_turn_completed(&self, callback: impl Fn() + 'static) {
        *self.inner.on_turn_completed.borrow_mut() = Some(Rc::new(callback));
    }

    /// Called after every change to the `talk` slice.
    pub fn set_on_slice_change(&self, callback: impl Fn(&TalkSlice) + 'static) {
        *self.inner.on_slice_change.borrow_mut() = Some(Rc::new(callback));
    }

    fn turn_completed(&self) {
        let callback = self.inner.on_turn_completed.borrow().clone();
        if let Some(callback) = callback {
            callback();
        }
    }

    pub fn phase(&self) -> Phase {
        self.state().phase
    }

    pub fn slice(&self) -> TalkSlice {
        self.inner.slice.borrow().clone()
    }

    pub fn click_state(&self) -> ClickState {
        self.inner.slice.borrow().click_state
    }

    pub fn transcript(&self) -> String {
        self.inner.slice.borrow().transcript.clone()
    }

    pub fn answer(&self) -> String {
        self.inner.slice.borrow().answer.clone()
    }

    pub fn error(&self) -> Option<String> {
        self.inner.slice.borrow().error.clone()
    }

    pub fn level(&self) -> f64 {
        self.inner.slice.borrow().level
    }

    pub fn end_progress(&self) -> f64 {
        self.inner.slice.borrow().end_progress
    }

    pub fn marks(&self) -> &TalkMarks {
        &self.inner.marks
    }

    fn update_slice(&self, update: impl FnOnce(&mut TalkSlice)) {
        let slice = {
            let mut slice = self.inner.slice.borrow_mut();
            let before = slice.clone();
            update(&mut slice);
            if *slice == before {
                return;
            }
            slice.clone()
        };
        let callback = self.inner.on_slice_change.borrow().clone();
        if let Some(callback) = callback {
            callback(&slice);
        }
    }

    fn set_click_state(&self, state: ClickState) {
        self.update_slice(|slice| slice.click_state = state);
    }

    fn set_voice(&self, phase: VoicePhase) {
        self.inner.overlay.borrow_mut().voice_state = phase;
    }

    fn set_buddy(&self, state: BuddyState) {
        self.inner.overlay.borrow_mut().buddy_state = state;
    }

    fn update_talk(&self, update: impl FnOnce(&mut TalkSessionState)) {
        self.inner.session.borrow_mut().update_talk(update);
    }

    fn update_ask(&self, update: impl FnOnce(&mut AskSessionState)) {
        self.inner.session.borrow_mut().update_ask(update);
    }

    fn talking(&self) -> Option<TalkSessionState> {
        match self.inner.session.borrow().state() {
            SessionState::Talking(talk) => Some(talk.clone()),
            _ => None,
        }
    }

    fn asking(&self) -> Option<AskSessionState> {
        match self.inner.session.borrow().state() {
            SessionState::Asking(ask) => Some(ask.clone()),
            _ => None,
        }
    }

    /// Routes the shell's talk gestures and click-to-talk controls. Returns
    /// false for any other event.
    pub fn handle(&self, event: &ShellEvent) -> bool {
        match event {
            ShellEvent::TalkKeyDown => self.key_down(),
            ShellEvent::TalkHoldCommitted => self.hold_committed(),
            ShellEvent::TalkKeyUp => self.key_up(),
            ShellEvent::TalkHoldCancelled => self.hold_cancelled(),
            ShellEvent::BargeIn => self.barge_in(),
            ShellEvent::ClickStart { for_reply } => self.start_click(*for_reply),
            ShellEvent::ClickSendNow => self.send_now(),
            ShellEvent::ClickFinishListening => self.finish_listening(),
            ShellEvent::ClickReset => self.reset_conversation(),
            ShellEvent::ClickCancel => {
                if self.click_state() == ClickState::Failed {
                    self.reset_conversation();
                } else {
                    self.cancel_click();
                }
            }
            _ => return false,
        }
        true
    }

    pub fn key_down(&self) {
        let output = self.inner.output.clone();
        output.clear_failure();
        if self.phase() != Phase::Idle {
            self.barge_in();
        }
        let started = {
            let mut session = self.inner.session.borrow_mut();
            let mut talk = TalkSessionState::new(Uuid::new_v4(), Date::now(), "");
            talk.is_listening = true;
            match session.state().clone() {
                SessionState::Talking(_) => Ok(true),
                SessionState::Invoking(invocation) => session.start_talk(talk, invocation.id).map(|()| true),
                SessionState::Asking(_) | SessionState::Guiding(_) | SessionState::Executing(_) => Ok(false),
                state => {
                    if matches!(state, SessionState::Reporting(_) | SessionState::Failed(_)) {
                        session.request_dismissal();
                    }
                    let attempt_id = Uuid::new_v4();
                    session
                        .wake(Date::now(), attempt_id)
                        .and_then(|()| session.start_talk(talk, attempt_id))
                        .map(|()| true)
                }
            }
        };
        match started {
            Ok(true) => {}
            Ok(false) => {
                output.play(Cue::Fail);
                output.report_failure(STILL_ON_LAST_TASK, None);
                return;
            }
            Err(_) => {
                output.report_failure(COULD_NOT_START_LISTENING, None);
                return;
            }
        }
        self.state_mut().phase = Phase::Listening;
        self.set_voice(VoicePhase::Listening);
        self.set_buddy(BuddyState::Listening);
        self.update_talk(|talk| talk.is_listening = true);
        output.show_overlay();
    }

    /// The hold became deliberate: start hearing and reading the screen.
    pub fn hold_committed(&self) {
        if self.phase() != Phase::Listening || self.state().input.is_some() {
            return;
        }
        self.inner.tracer.start();
        let speech = (self.services().make_input)();
        self.state_mut().input = Some(speech.clone());
        let started_synchronously = match speech.start_if_ready() {
            Ok(started) => started,
            Err(error) => {
                self.input_failed(error.as_ref());
                return;
            }
        };
        if !started_synchronously {
            let session = self.weak();
            let speech = Rc::downgrade(&speech);
            let start = tokio::task::spawn_local(async move {
                let Some(speech) = speech.upgrade() else { return };
                if let Err(error) = speech.start().await
                    && let Some(session) = TalkSession::upgrade(&session)
                {
                    session.input_failed(error.as_ref());
                }
            });
            self.state_mut().input_start = Some(start.abort_handle());
        }
        self.services().output.prewarm();
        let capture = self.services().capture.clone();
        let warm = self.services().warm.clone();
        let mut state = self.state_mut();
        state.capture_task = Some(Job::spawn(async move { capture().await }));
        state.warm_task = Some(Job::spawn(async move { warm().await }));
    }

    pub fn key_up(&self) {
        if self.phase() != Phase::Listening {
            return;
        }
        self.state_mut().phase = Phase::Thinking;
        self.set_voice(VoicePhase::Processing);
        self.set_buddy(BuddyState::Thinking);
        self.update_talk(|talk| {
            talk.is_listening = false;
            talk.is_working = true;
        });
        let trace = self.inner.tracer.stop();
        let session = self.weak();
        let job = Job::spawn(async move {
            if let Some(session) = TalkSession::upgrade(&session) {
                session.run(trace).await;
            }
        });
        self.state_mut().turn_task = Some(job);
    }

    pub fn barge_in(&self) {
        self.abort_active_work();
    }

    pub fn hold_cancelled(&self) {
        if self.phase() != Phase::Listening {
            return;
        }
        self.abort_active_work();
        self.set_buddy(BuddyState::Idle);
        self.inner.session.borrow_mut().request_dismissal();
    }

    pub fn cancel(&self) {
        self.cancel_ask();
        self.abort_active_work();
        self.inner.marks.clear();
        self.set_buddy(BuddyState::Idle);
    }

    fn abort_active_work(&self) {
        if self.phase() == Phase::Listening {
            self.inner.tracer.stop();
        }
        abort(self.state_mut().input_start.take());
        let (turn, warm, capture, input) = {
            let mut state = self.state_mut();
            (state.turn_task.take(), state.warm_task.take(), state.capture_task.take(), state.input.take())
        };
        cancel_job(turn);
        cancel_job(warm);
        cancel_job(capture);
        if let Some(input) = input {
            input.cancel();
        }
        self.services().output.shut_up();
        self.update_talk(|talk| {
            talk.is_listening = false;
            talk.is_working = false;
        });
        self.set_voice(VoicePhase::Idle);
        self.state_mut().phase = Phase::Idle;
    }

    fn input_failed(&self, error: &(dyn std::error::Error + 'static)) {
        if self.phase() != Phase::Listening {
            let input = self.state_mut().input.take();
            if let Some(input) = input {
                input.cancel();
            }
            return;
        }
        self.abort_active_work();
        let dictation = error.downcast_ref::<DictationError>();
        let recovery = match dictation {
            Some(DictationError::PermissionDenied) => Some(FailureRecovery::Privacy(PrivacyPane::Microphone)),
            Some(DictationError::DeviceUnavailable) => Some(FailureRecovery::Settings(SettingsPage::Voice)),
            _ => None,
        };
        let message = dictation.map_or_else(|| COULD_NOT_HEAR.to_owned(), ToString::to_string);
        self.inner.output.report_failure(&message, recovery);
        self.set_buddy(BuddyState::Idle);
    }

    async fn run(&self, trace: Vec<TraceSample>) {
        let error = match self.turn(trace).await {
            Ok(()) => return,
            Err(error) => error,
        };
        self.services().output.shut_up();
        self.update_talk(|talk| talk.is_working = false);
        self.set_voice(VoicePhase::Idle);
        if error == TalkError::Cancelled {
            self.set_buddy(BuddyState::Idle);
        } else {
            self.set_buddy(BuddyState::Blocked);
            let (message, recovery) = match &error {
                TalkError::Provider(provider) => {
                    (AgentLoop::describe(provider), Some(FailureRecovery::Settings(SettingsPage::Brain)))
                }
                TalkError::Response(_) => (error.failure_text(), Some(FailureRecovery::Settings(SettingsPage::Brain))),
                _ => (error.failure_text(), None),
            };
            self.inner.output.report_failure(&message, recovery);
        }
        self.state_mut().phase = Phase::Idle;
    }

    async fn turn(&self, trace: Vec<TraceSample>) -> Result<(), TalkError> {
        let speech = self.state().input.clone().ok_or(TalkError::Cancelled)?;
        tokio::time::sleep(RELEASE_TAIL).await;
        let (transcript, words) = speech.finalize().await;
        abort(self.state_mut().input_start.take());
        self.state_mut().input = None;
        self.update_talk(|talk| talk.transcript = transcript.clone());
        if trimmed(&transcript).is_empty() {
            self.inner.output.report_failure(DID_NOT_CATCH, None);
            self.set_voice(VoicePhase::Idle);
            self.set_buddy(BuddyState::Idle);
            self.update_talk(|talk| talk.is_working = false);
            self.state_mut().phase = Phase::Idle;
            return Ok(());
        }
        let original = self.talking().ok_or(TalkError::Cancelled)?;
        if original.thread_id.is_none()
            && original.turn_count == 0
            && speech.has_final_transcript()
            && let Some(request) = crate::session::command_router::SpokenRequest::parse(&transcript)
        {
            self.state_mut().turn_task.take();
            self.abort_active_work();
            self.set_buddy(BuddyState::Idle);
            self.inner.session.borrow_mut().request_dismissal();
            (self.services().composer_request)(request);
            return Ok(());
        }
        let hint = (self.services().target_hint)();
        let context_key = match (hint.process_id, hint.window_id) {
            (Some(process_id), Some(window_id)) => Some(TalkContextKey { process_id, window_id }),
            _ => None,
        };
        let accepted = (self.services().accept_input)(&transcript, original.thread_id, context_key);
        self.update_talk(|talk| talk.thread_id = Some(accepted.thread_id));
        accepted.saved.clone().await?;
        let pending_capture = self.state().capture_task.clone();
        let observation = match pending_capture {
            Some(capture) => {
                let observation = capture.value().await.ok_or(TalkError::Cancelled)?;
                self.state_mut().capture_task = None;
                observation?
            }
            None => (self.services().capture)().await?,
        };
        GuideTargetValidator::require_unprotected(&observation)
            .map_err(|error| TalkError::Localized(error.to_string()))?;
        if observation.screenshot_data.is_none()
            && !self.state().screen_access_notice_shown
            && !(self.services().screen_recording_granted)()
        {
            self.state_mut().screen_access_notice_shown = true;
            self.inner
                .output
                .report_failure(CANNOT_SEE_SCREEN, Some(FailureRecovery::Privacy(PrivacyPane::ScreenRecording)));
        }
        let elements = observed_elements(&observation);
        self.inner.marks.set_index(ElementIndex::new(&elements, "e"));
        let bindings = DeixisResolver::resolve(&words, &trace, &elements, &HashMap::new());
        let spatial = SpatialContext {
            observation: observation.clone(),
            bindings,
            skill: (self.services().skill)(&observation),
            circled_area: (self.services().circled_area)(),
        };
        let presentation = self.state().presentation_task.clone();
        if let Some(presentation) = presentation {
            presentation.await;
        }
        let talk = self.talking().ok_or(TalkError::Cancelled)?;
        if let Some(guide) = self.services().guide.clone() {
            let full = match GuideIntentParser::parse(&transcript) {
                Intent::Guide { .. } => Some(false),
                Intent::ShowEverything { .. } => Some(true),
                _ => None,
            };
            if let Some(full) = full {
                if let Some(thread_id) = talk.thread_id {
                    (self.services().wait_for_conversation)(thread_id).await;
                }
                self.talking().filter(|current| current.id == talk.id).ok_or(TalkError::Cancelled)?;
                self.cancel();
                self.inner.session.borrow_mut().request_dismissal();
                guide(accepted, spatial, full);
                return Ok(());
            }
        }
        let run = (self.services().run)(accepted, Some(spatial));
        self.state_mut().presentation_task = run.completion.clone();
        self.update_talk(|talk| talk.thread_id = Some(run.thread_id));
        self.stream(run.events, &observation).await?;
        let answer = self.state().answer_text.clone();
        if answer.graphemes(true).count() > BUBBLE_CAPACITY && !(self.services().speech_audible)() {
            self.inner.output.report_failure(SOUND_IS_OFF, Some(FailureRecovery::Thread(run.thread_id)));
        }
        if Self::asks_for_reply(&answer) {
            while self.services().output.is_speaking() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            self.start_click(true);
        }
        Ok(())
    }

    async fn stream(
        &self,
        mut events: LocalBoxStream<'static, AgentLoopEvent>,
        observation: &GuideObservation,
    ) -> Result<(), TalkError> {
        let mut chunker = SentenceChunker::new();
        let mut completed = false;
        self.state_mut().answer_text.clear();
        while let Some(event) = events.next().await {
            match event {
                AgentLoopEvent::TextDelta(delta) => {
                    let answer = {
                        let mut state = self.state_mut();
                        state.answer_text.push_str(&delta);
                        state.answer_text.clone()
                    };
                    self.update_talk(|talk| talk.answer_text = Some(answer));
                    for sentence in chunker.feed(&delta) {
                        self.speak(&sentence);
                    }
                }
                AgentLoopEvent::Draw(command) => self.inner.marks.draw(&command, observation),
                AgentLoopEvent::Finished(AgentFinish::Completed) => completed = true,
                AgentLoopEvent::Finished(AgentFinish::Interrupted | AgentFinish::Paused) => {
                    return Err(TalkError::Cancelled);
                }
                AgentLoopEvent::Finished(finish) => {
                    return Err(TalkError::Response(
                        failure_reason(&finish).unwrap_or_else(|| COULD_NOT_FINISH.into()),
                    ));
                }
                AgentLoopEvent::ToolCallStarted(call) => {
                    if OBSERVE_TOOLS.contains(&call.name.as_str()) {
                        self.inner.marks.clear_for_new_observation();
                    }
                }
                AgentLoopEvent::ToolCallFinished(_) | AgentLoopEvent::Note(_) => {}
            }
        }
        if !completed {
            return Err(TalkError::Response(ANSWER_ENDED_UNEXPECTEDLY.into()));
        }
        if let Some(remainder) = chunker.finish() {
            self.speak(&remainder);
        }
        self.update_talk(|talk| {
            talk.is_working = false;
            talk.turn_count += 1;
        });
        while self.services().output.is_speaking() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        self.set_voice(VoicePhase::Idle);
        self.set_buddy(BuddyState::Success);
        self.state_mut().phase = Phase::Idle;
        self.turn_completed();
        Ok(())
    }

    fn speak(&self, sentence: &str) {
        self.state_mut().phase = Phase::Speaking;
        self.set_voice(VoicePhase::Responding);
        self.services().output.speak(sentence);
    }

    /// An answer that ends in a question waits for the person's reply.
    pub fn asks_for_reply(answer: &str) -> bool {
        trimmed(answer).ends_with('?')
    }

    pub fn submit_composer(&self, raw_question: &str) {
        let question = trimmed(raw_question).to_owned();
        if question.is_empty() {
            return;
        }
        let state = self.inner.session.borrow().state().clone();
        match state {
            SessionState::Asking(existing) => {
                self.state_mut().active_ask_id = Some(existing.id);
                let asked = question.clone();
                self.update_ask(|ask| {
                    ask.question = asked;
                    ask.pending_guide_request = None;
                    ask.is_working = true;
                });
                self.start_ask_turn(&question, existing.id);
            }
            SessionState::Idle | SessionState::Invoking(_) => {
                let started = {
                    let mut session = self.inner.session.borrow_mut();
                    let attempt_id = match &state {
                        SessionState::Invoking(invocation) => Ok(invocation.id),
                        _ => {
                            let attempt_id = Uuid::new_v4();
                            session.wake(Date::now(), attempt_id).map(|()| attempt_id)
                        }
                    };
                    attempt_id.and_then(|attempt_id| {
                        let mut ask = AskSessionState::new(Uuid::new_v4(), Date::now(), question.clone());
                        ask.is_working = true;
                        session.start_ask(ask, attempt_id)
                    })
                };
                if started.is_err() {
                    self.inner.output.set_status(COULD_NOT_START_QUESTION);
                    return;
                }
                let Some(ask) = self.asking() else { return };
                self.state_mut().active_ask_id = Some(ask.id);
                self.inner.output.show_overlay();
                self.start_ask_turn(&question, ask.id);
            }
            _ => self.inner.output.set_status(FINISH_BEFORE_ASKING),
        }
    }

    pub fn cancel_ask(&self) {
        let (transition, turn) = {
            let mut state = self.state_mut();
            state.active_ask_id = None;
            (state.ask_transition_task.take(), state.turn_task.take())
        };
        cancel_job(transition);
        cancel_job(turn);
        self.inner.overlay.borrow_mut().guidance_overlays.clear();
    }

    /// Waits for every pending `after_current_answer` save, even cancelled ones.
    pub async fn join_input_saves(&self) {
        let save = self.state().ask_input_save_task.clone();
        if let Some(save) = save {
            save.value().await;
        }
    }

    /// Runs `action` once the current answer and its presentation have
    /// finished, if the same ask is still showing and idle. A later call
    /// replaces an earlier one; `prepare` (an input save) runs in any case.
    pub fn after_current_answer(
        &self,
        prepare: impl FnOnce() -> LocalBoxFuture<'static, bool> + 'static,
        action: impl FnOnce(AskSessionState) + 'static,
    ) {
        let Some(original) = self.asking() else { return };
        let (answer, previous_save) = {
            let state = self.state();
            (state.turn_task.clone(), state.ask_input_save_task.clone())
        };
        cancel_job(self.state_mut().ask_transition_task.take());
        let save = Job::spawn(async move {
            if let Some(previous) = previous_save {
                previous.value().await;
            }
            prepare().await
        });
        self.state_mut().ask_input_save_task = Some(save.clone());
        let session = self.weak();
        let transition = Job::spawn(async move {
            if save.value().await != Some(true) {
                return;
            }
            if let Some(answer) = answer {
                answer.value().await;
            }
            let Some(this) = TalkSession::upgrade(&session) else { return };
            let presentation = this.state().presentation_task.clone();
            if let Some(presentation) = presentation {
                presentation.await;
            }
            let Some(current) = this.asking().filter(|current| current.id == original.id && !current.is_working) else {
                return;
            };
            this.state_mut().ask_transition_task = None;
            action(current);
        });
        self.state_mut().ask_transition_task = Some(transition);
    }

    fn start_ask_turn(&self, question: &str, ask_id: Uuid) {
        let (transition, turn) = {
            let mut state = self.state_mut();
            (state.ask_transition_task.take(), state.turn_task.take())
        };
        cancel_job(transition);
        cancel_job(turn);
        let Some(ask) = self.asking() else { return };
        let accepted = (self.services().accept_input)(question, ask.thread_id, None);
        let thread_id = accepted.thread_id;
        self.update_ask(|ask| ask.thread_id = Some(thread_id));
        self.inner.output.set_buddy_state(BuddyState::Thinking);
        self.inner.output.set_status(LOOKING);
        let session = self.weak();
        let job = Job::spawn(async move {
            if let Some(session) = TalkSession::upgrade(&session) {
                session.run_ask(ask_id, accepted).await;
            }
        });
        self.state_mut().turn_task = Some(job);
    }

    async fn run_ask(&self, ask_id: Uuid, accepted: AcceptedInput) {
        let error = match self.ask_turn(ask_id, accepted).await {
            Ok(()) | Err(TalkError::Cancelled) => return,
            Err(error) => error,
        };
        if self.state().active_ask_id != Some(ask_id) {
            return;
        }
        self.inner.overlay.borrow_mut().guidance_overlays.clear();
        self.update_ask(|ask| ask.is_working = false);
        self.inner.output.set_buddy_state(BuddyState::Blocked);
        self.inner.output.set_status(&error.failure_text());
    }

    async fn ask_turn(&self, ask_id: Uuid, accepted: AcceptedInput) -> Result<(), TalkError> {
        accepted.saved.clone().await?;
        let presentation = self.state().presentation_task.clone();
        if let Some(presentation) = presentation {
            presentation.await;
        }
        (self.services().mark)("talk.capture_begin");
        let baseline = (self.services().capture)().await?;
        (self.services().mark)("capture.done");
        GuideTargetValidator::require_unprotected(&baseline)
            .map_err(|error| TalkError::Localized(error.to_string()))?;
        self.asking().filter(|ask| ask.id == ask_id).ok_or(TalkError::Cancelled)?;
        self.inner.marks.set_index(ElementIndex::new(&observed_elements(&baseline), "e"));
        let spatial = SpatialContext {
            observation: baseline.clone(),
            bindings: Vec::new(),
            skill: (self.services().skill)(&baseline),
            circled_area: (self.services().circled_area)(),
        };
        let run = (self.services().run)(accepted, Some(spatial));
        self.state_mut().presentation_task = run.completion.clone();
        let thread_id = run.thread_id;
        self.update_ask(|ask| ask.thread_id = Some(thread_id));
        self.stream_ask(run.events, ask_id, &baseline).await
    }

    fn ask_is_current(&self, ask_id: Uuid) -> bool {
        self.state().active_ask_id == Some(ask_id) && self.asking().is_some_and(|ask| ask.id == ask_id)
    }

    async fn stream_ask(
        &self,
        mut events: LocalBoxStream<'static, AgentLoopEvent>,
        ask_id: Uuid,
        observation: &GuideObservation,
    ) -> Result<(), TalkError> {
        let mut answer = String::new();
        let mut finish = None;
        while let Some(event) = events.next().await {
            if !self.ask_is_current(ask_id) {
                return Err(TalkError::Cancelled);
            }
            match event {
                AgentLoopEvent::TextDelta(delta) => {
                    if answer.is_empty() {
                        (self.services().mark)("answer.first_text");
                    }
                    answer.push_str(&delta);
                    let text = answer.clone();
                    self.update_ask(|ask| ask.answer_text = Some(text));
                }
                AgentLoopEvent::Draw(command) => self.inner.marks.draw(&command, observation),
                AgentLoopEvent::Finished(outcome) => finish = Some(outcome),
                _ => {}
            }
        }
        if !self.ask_is_current(ask_id) {
            return Err(TalkError::Cancelled);
        }
        if finish != Some(AgentFinish::Completed) {
            let message = finish.as_ref().and_then(failure_reason).unwrap_or_else(|| ASK_ENDED_EARLY.into());
            return Err(TalkError::Provider(ModelProviderError::new(
                ModelProviderErrorKind::Unavailable,
                "ask",
                message,
            )));
        }
        self.update_ask(|ask| {
            ask.follow_up_prompt = None;
            ask.turn_count += 1;
            ask.is_working = false;
        });
        let identity = GuideSpeechIdentity { guide_id: ask_id, scope_id: ask_id, step_id: None, text: answer.clone() };
        self.inner.output.speak(&answer, identity);
        self.inner.output.set_buddy_state(BuddyState::Success);
        self.inner.output.set_status(ASK_FOLLOW_UP);
        Ok(())
    }

    fn click_speech(&self) -> Rc<dyn TalkSpeechOutput> {
        self.services().click_output.clone().unwrap_or_else(|| self.services().output.clone())
    }

    fn on_main<T: 'static>(session: &Weak<Inner>, value: T, handle: impl FnOnce(&TalkSession, T) + 'static) {
        let session = session.clone();
        tokio::task::spawn_local(async move {
            if let Some(session) = TalkSession::upgrade(&session) {
                handle(&session, value);
            }
        });
    }

    pub fn start_click(&self, for_reply: bool) {
        if !matches!(self.click_state(), ClickState::Idle | ClickState::Failed) {
            return;
        }
        let generation = {
            let mut state = self.state_mut();
            state.click_opened_for_reply = for_reply;
            state.click_generation += 1;
            state.click_submitted = false;
            state.click_thread_id = None;
            state.click_generation
        };
        self.update_slice(|slice| {
            slice.transcript.clear();
            slice.answer.clear();
            slice.error = None;
            slice.click_state = ClickState::RequestingPermission;
        });
        let weak = self.weak();
        let (transcript, partial, level, failure) = (weak.clone(), weak.clone(), weak.clone(), weak.clone());
        let timeout = weak.clone();
        let input = (self.services().make_click_input)(ClickCallbacks {
            on_timeout_transcript: Box::new(move |text| {
                Self::on_main(&timeout, text, move |session, text| {
                    session.handle_click_transcript(text, generation, false)
                });
            }),
            on_transcript: Box::new(move |text| {
                Self::on_main(&transcript, text, move |session, text| {
                    session.handle_click_transcript(text, generation, true)
                });
            }),
            on_partial: Box::new(move |text| {
                Self::on_main(&partial, text, move |session, text| session.handle_click_partial(text, generation));
            }),
            on_level: Box::new(move |time, rms| {
                Self::on_main(&level, (time, rms), move |session, (time, rms)| {
                    session.handle_click_level(rms, time, generation);
                });
            }),
            on_failure: Box::new(move |error| {
                Self::on_main(&failure, error, move |session, error| session.handle_click_failure(&error, generation));
            }),
        });
        self.state_mut().click_input = Some(input.clone());
        let request_permission = self.services().request_permission.clone();
        let task = tokio::task::spawn_local(async move {
            let granted = request_permission().await;
            let Some(this) = TalkSession::upgrade(&weak) else { return };
            if this.state().click_generation != generation || this.click_state() != ClickState::RequestingPermission {
                return;
            }
            if !granted {
                this.fail_click(NEED_MIC_ACCESS);
                return;
            }
            if let Err(error) = input.start() {
                this.fail_click(&error.to_string());
                return;
            }
            if this.state().click_generation != generation || this.click_state() != ClickState::RequestingPermission {
                input.cancel();
                return;
            }
            {
                let mut state = this.state_mut();
                state.click_detector =
                    Some(EndOfTurnDetector::new((this.services().now)(), None, Parameters::default()));
                state.click_metered_at = f64::NEG_INFINITY;
            }
            this.set_click_state(ClickState::Listening);
            this.arm_click_silence_timeout(generation);
        });
        self.state_mut().click_permission_task = Some(task.abort_handle());
    }

    pub fn send_now(&self) {
        if self.click_state() != ClickState::Listening {
            return;
        }
        if trimmed(&self.transcript()).is_empty() {
            self.cancel_click();
        } else {
            self.finish_listening();
        }
    }

    pub fn finish_listening(&self) {
        if self.click_state() != ClickState::Listening {
            return;
        }
        self.update_slice(|slice| {
            slice.level = 0.0;
            slice.end_progress = 0.0;
            slice.click_state = ClickState::Thinking;
        });
        let (finalize, silence, input, generation) = {
            let mut state = self.state_mut();
            (
                state.click_finalize_task.take(),
                state.click_silence_task.take(),
                state.click_input.clone(),
                state.click_generation,
            )
        };
        abort(finalize);
        abort(silence);
        if let Some(input) = input {
            input.finish();
        }
        let timeout = self.services().final_transcript_timeout;
        let session = self.weak();
        let task = tokio::task::spawn_local(async move {
            tokio::time::sleep(Duration::from_secs_f64(timeout)).await;
            let Some(this) = TalkSession::upgrade(&session) else { return };
            let ready = {
                let state = this.state();
                state.click_generation == generation && !state.click_submitted
            };
            if ready && this.click_state() == ClickState::Thinking {
                let transcript = this.transcript();
                this.submit_click(&transcript, generation);
            }
        });
        self.state_mut().click_finalize_task = Some(task.abort_handle());
    }

    pub fn reset_conversation(&self) {
        self.cancel_click();
        self.update_slice(|slice| {
            slice.transcript.clear();
            slice.answer.clear();
            slice.error = None;
        });
    }

    pub fn cancel_click(&self) {
        let (permission, finalize, silence, turn, input, thread_id) = {
            let mut state = self.state_mut();
            state.click_generation += 1;
            state.click_submitted = false;
            (
                state.click_permission_task.take(),
                state.click_finalize_task.take(),
                state.click_silence_task.take(),
                state.click_turn_task.take(),
                state.click_input.take(),
                state.click_thread_id.take(),
            )
        };
        abort(permission);
        abort(finalize);
        abort(silence);
        abort(turn);
        if let Some(input) = input {
            input.cancel();
        }
        if let Some(thread_id) = thread_id {
            (self.services().stop)(thread_id);
        }
        self.update_slice(|slice| {
            slice.level = 0.0;
            slice.end_progress = 0.0;
        });
        if self.click_state() == ClickState::Idle {
            return;
        }
        self.click_speech().shut_up();
        self.set_click_state(ClickState::Idle);
    }

    fn handle_click_transcript(&self, text: String, generation: u64, is_final: bool) {
        if self.state().click_generation != generation {
            return;
        }
        if matches!(self.click_state(), ClickState::Listening | ClickState::Thinking) {
            self.state_mut().click_input = None;
            let eligible = is_final && !self.state().click_submitted && !self.state().click_opened_for_reply;
            if eligible
                && *self.inner.session.borrow().state() == SessionState::Idle
                && let Some(request) = crate::session::command_router::SpokenRequest::parse(&text)
            {
                self.cancel_click();
                (self.services().composer_request)(request);
                return;
            }
            self.submit_click(&text, generation);
        }
    }

    fn handle_click_partial(&self, text: String, generation: u64) {
        if self.state().click_generation != generation
            || self.click_state() != ClickState::Listening
            || self.state().click_submitted
            || text.is_empty()
        {
            return;
        }
        let now = (self.services().now)();
        if let Some(detector) = self.state_mut().click_detector.as_mut() {
            detector.transcript(now, &text, 0.0);
        }
        self.update_slice(|slice| slice.transcript = text);
        self.arm_click_silence_timeout(generation);
    }

    fn handle_click_level(&self, rms: f64, time: f64, generation: u64) {
        if self.state().click_generation != generation || self.click_state() != ClickState::Listening {
            return;
        }
        let event = self.state_mut().click_detector.as_mut().and_then(|detector| detector.frame(time, rms));
        match event {
            Some(TurnEvent::Commit(_)) => self.finish_listening(),
            Some(TurnEvent::Abort(_)) => self.fail_click(HEARD_NOTHING),
            Some(TurnEvent::Silence { progress, .. }) => self.meter(rms, progress, time),
            _ => self.meter(rms, 0.0, time),
        }
    }

    fn meter(&self, rms: f64, progress: f64, time: f64) {
        {
            let mut state = self.state_mut();
            if time - state.click_metered_at < 0.05 {
                return;
            }
            state.click_metered_at = time;
        }
        let level = crate::talk::speech::meter_level(rms);
        self.update_slice(|slice| {
            slice.level = level;
            slice.end_progress = progress;
        });
    }

    fn handle_click_failure(&self, failure: &DictationError, generation: u64) {
        if self.state().click_generation != generation {
            return;
        }
        let submitted = self.state().click_submitted;
        match self.click_state() {
            ClickState::Listening => self.fail_click(&failure.to_string()),
            ClickState::Thinking if !submitted => {
                let transcript = self.transcript();
                if trimmed(&transcript).is_empty() {
                    self.fail_click(CLICK_DID_NOT_CATCH);
                } else {
                    self.submit_click(&transcript, generation);
                }
            }
            _ => {}
        }
    }

    fn submit_click(&self, text: &str, generation: u64) {
        {
            let state = self.state();
            if state.click_generation != generation || state.click_submitted {
                return;
            }
        }
        let text = trimmed(text).to_owned();
        if text.is_empty() {
            self.fail_click(CLICK_DID_NOT_CATCH);
            return;
        }
        let (finalize, silence) = {
            let mut state = self.state_mut();
            state.click_submitted = true;
            state.click_input = None;
            (state.click_finalize_task.take(), state.click_silence_task.take())
        };
        abort(finalize);
        abort(silence);
        self.update_slice(|slice| {
            slice.transcript = text.clone();
            slice.click_state = ClickState::Thinking;
        });
        let accepted = (self.services().accept_input)(&text, None, None);
        let run = (self.services().run)(accepted, None);
        self.state_mut().click_thread_id = Some(run.thread_id);
        let session = self.weak();
        let events = run.events;
        let task = tokio::task::spawn_local(async move {
            if let Some(this) = TalkSession::upgrade(&session) {
                this.consume_click(events, generation).await;
            }
        });
        self.state_mut().click_turn_task = Some(task.abort_handle());
    }

    fn speak_click(&self, sentence: &str) {
        self.set_click_state(ClickState::Speaking);
        self.click_speech().speak(sentence);
    }

    async fn consume_click(&self, mut events: LocalBoxStream<'static, AgentLoopEvent>, generation: u64) {
        let mut markup = InlineMarkupParser::new(Default::default());
        let mut chunker = SentenceChunker::new();
        let mut completed = false;
        let mut interrupted = false;
        let mut failure_message = None;
        while let Some(event) = events.next().await {
            if self.state().click_generation != generation {
                return;
            }
            match event {
                AgentLoopEvent::TextDelta(delta) => {
                    let (text, _) = markup.feed(&delta);
                    if !text.is_empty() {
                        self.update_slice(|slice| slice.answer.push_str(&text));
                        for sentence in chunker.feed(&text) {
                            self.speak_click(&sentence);
                        }
                    }
                }
                AgentLoopEvent::Finished(AgentFinish::Completed) => completed = true,
                AgentLoopEvent::Finished(AgentFinish::Interrupted | AgentFinish::Paused) => interrupted = true,
                AgentLoopEvent::Finished(finish) => {
                    failure_message = Some(failure_reason(&finish).unwrap_or_else(|| COULD_NOT_FINISH.into()));
                }
                AgentLoopEvent::ToolCallStarted(_)
                | AgentLoopEvent::ToolCallFinished(_)
                | AgentLoopEvent::Note(_)
                | AgentLoopEvent::Draw(_) => {}
            }
        }
        if self.state().click_generation != generation {
            return;
        }
        if completed {
            let (tail, _) = markup.finish();
            if !tail.is_empty() {
                self.update_slice(|slice| slice.answer.push_str(&tail));
                for sentence in chunker.feed(&tail) {
                    self.speak_click(&sentence);
                }
            }
            if let Some(remainder) = chunker.finish() {
                self.speak_click(&remainder);
            }
            if self.click_state() == ClickState::Speaking {
                self.wait_for_click_speech_end().await;
            }
            if self.state().click_generation != generation {
                return;
            }
            self.state_mut().click_thread_id = None;
            self.set_click_state(ClickState::Idle);
            self.turn_completed();
            if Self::asks_for_reply(&self.answer()) {
                self.start_click(true);
            }
        } else if interrupted {
            self.click_speech().shut_up();
            self.set_click_state(ClickState::Idle);
        } else {
            self.click_speech().shut_up();
            let message = failure_message.unwrap_or_else(|| ANSWER_STOPPED.into());
            self.update_slice(|slice| {
                slice.error = Some(message);
                slice.click_state = ClickState::Failed;
            });
        }
    }

    async fn wait_for_click_speech_end(&self) {
        if let Some(drain) = self.services().speech_drain.clone() {
            drain().await;
            return;
        }
        for _ in 0..1200 {
            if !self.click_speech().is_speaking() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn arm_click_silence_timeout(&self, generation: u64) {
        abort(self.state_mut().click_silence_task.take());
        let timeout = self.services().silence_timeout;
        let session = self.weak();
        let task = tokio::task::spawn_local(async move {
            tokio::time::sleep(Duration::from_secs_f64(timeout)).await;
            let Some(this) = TalkSession::upgrade(&session) else { return };
            if this.state().click_generation != generation || this.click_state() != ClickState::Listening {
                return;
            }
            if this.state().click_opened_for_reply {
                this.cancel_click();
            } else {
                this.fail_click(HEARD_NOTHING);
            }
        });
        self.state_mut().click_silence_task = Some(task.abort_handle());
    }

    fn fail_click(&self, message: &str) {
        let (finalize, silence, input) = {
            let mut state = self.state_mut();
            (state.click_finalize_task.take(), state.click_silence_task.take(), state.click_input.take())
        };
        abort(finalize);
        abort(silence);
        if let Some(input) = input {
            input.cancel();
        }
        self.update_slice(|slice| {
            slice.error = Some(message.to_owned());
            slice.click_state = ClickState::Failed;
        });
    }
}

type SliceListener = Rc<dyn Fn(&TalkSlice)>;
