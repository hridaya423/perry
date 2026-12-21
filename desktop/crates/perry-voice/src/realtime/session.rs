use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::future::poll_fn;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, SystemTime};

use perry_platform::audio_input::{AudioCapture, AudioFormat, AudioFrames, AudioInput, AudioRouteEvent};
use perry_platform::audio_output::{AudioOutput, PlaybackHandle};
use tokio::task::JoinHandle;

use super::ingress::{RealtimeVoiceAudioIngress, RealtimeVoiceAudioPacket};
use super::ledger::{RealtimeTaskLedger, RealtimeTaskSnapshot, RealtimeWorkerRole, RealtimeWorkerToken};
use super::models::{
    PerformanceMarker, PerformanceSample, RealtimeError, RealtimeFirstAudioTimer, RealtimeVoiceConfiguration,
    RealtimeVoiceError, RealtimeVoiceEvent, RealtimeVoiceSessionState, uptime_nanoseconds,
};
use super::pipeline::{CommitResult, EnqueueResult, Operation, OperationKind, RealtimeVoicePipeline, RealtimeVoiceTransport};
use super::provider::{Billing, RealtimeProvider};
use super::responses::{
    Admission, DispatchResult, RealtimeVoiceCommitBarrier, RealtimeVoiceOutputReservation,
    RealtimeVoiceOutputReservationLedger, RealtimeVoicePacketTag, RealtimeVoiceResponseRequest,
    RealtimeVoiceResponseTracker, RealtimeVoiceTranscriptCommit, RealtimeVoiceTranscriptCorrelation,
    RealtimeVoiceTranscriptSource, RealtimeVoiceTransportEvent, TranscriptResult,
};
use super::transport::OpenAiCompatibleRealtimeVoiceTransport;

/// The wire format both ways: 16-bit little-endian mono PCM at 24 kHz.
pub const WIRE_SAMPLE_RATE: u32 = 24_000;

/// The microphone and speaker a session uses.
#[derive(Clone)]
pub struct RealtimeAudio {
    pub input: Arc<dyn AudioInput>,
    pub output: Arc<dyn AudioOutput>,
}

type EventHandler = Rc<dyn Fn(RealtimeVoiceEvent)>;
type AudioStartOverride = Rc<dyn Fn() -> Result<(), RealtimeError>>;

#[derive(Default)]
struct Hooks {
    performance_sample: Option<Rc<dyn Fn(PerformanceSample)>>,
    performance_marker: Option<Rc<dyn Fn(PerformanceMarker)>>,
    task_snapshot: Option<Rc<dyn Fn(RealtimeTaskSnapshot)>>,
}

struct Slot {
    serial: u64,
    handle: JoinHandle<()>,
}

struct ReceiveSlot {
    serial: u64,
    handle: JoinHandle<()>,
    cancelled: Rc<Cell<bool>>,
}

struct Tap {
    capture: Rc<RefCell<Option<Box<dyn AudioCapture>>>>,
    task: JoinHandle<()>,
}

struct Ingress {
    ingress: Arc<RealtimeVoiceAudioIngress>,
    cancelled: Rc<Cell<bool>>,
}

struct State {
    output_reservations: RealtimeVoiceOutputReservationLedger,
    transcript_barrier: RealtimeVoiceCommitBarrier,
    playing: Vec<(RealtimeVoiceOutputReservation, Box<dyn PlaybackHandle>)>,
    serial: u64,
    start_task: Option<Slot>,
    receive_task: Option<ReceiveSlot>,
    commit_task: Option<Slot>,
    shutdown_task: Option<Slot>,
    route_task: Option<JoinHandle<()>>,
    metered_hang_up: Option<JoinHandle<()>>,
    shutdown_requested: bool,
    input_tap: Option<Tap>,
    turn_open: bool,
    audio_graph_installed: bool,
    audio_engine_started: bool,
    audio_ingress: Option<Ingress>,
    audio_ingress_task: Option<JoinHandle<()>>,
    input_tap_generation: Option<i64>,
    muted: bool,
    audio_send_failed: bool,
    input_finish_requested: bool,
    input_finished: bool,
    input_has_audio: bool,
    input_generation: i64,
    response_tracker: RealtimeVoiceResponseTracker,
    first_audio_timer: RealtimeFirstAudioTimer,
    task_ledger: RealtimeTaskLedger,
    pipeline_worker_tokens: HashMap<RealtimeWorkerRole, VecDeque<RealtimeWorkerToken>>,
    session_generation: i64,
    state: RealtimeVoiceSessionState,
    metered_idle_timeout: Duration,
    audio_start_override: Option<AudioStartOverride>,
}

impl State {
    fn current_tag(&self) -> RealtimeVoicePacketTag {
        RealtimeVoicePacketTag::new(self.session_generation, self.input_generation)
    }

    fn next_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn sweep_finished_output(&mut self) {
        let mut index = 0;
        while index < self.playing.len() {
            if self.playing[index].1.is_playing() {
                index += 1;
            } else {
                let (reservation, _) = self.playing.swap_remove(index);
                self.output_reservations.complete(&reservation);
            }
        }
    }
}

struct Inner {
    configuration: RealtimeVoiceConfiguration,
    api_key: String,
    transport: Rc<dyn RealtimeVoiceTransport>,
    audio: RealtimeAudio,
    on_event: EventHandler,
    hooks: RefCell<Hooks>,
    pipeline: RealtimeVoicePipeline,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let state = self.state.get_mut();
        for slot in [state.start_task.take(), state.commit_task.take(), state.shutdown_task.take()].into_iter().flatten() {
            slot.handle.abort();
        }
        if let Some(receive) = state.receive_task.take() {
            receive.cancelled.set(true);
            receive.handle.abort();
        }
        for task in [state.route_task.take(), state.metered_hang_up.take(), state.audio_ingress_task.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
        }
        if let Some(tap) = state.input_tap.take() {
            if let Some(mut capture) = tap.capture.borrow_mut().take() {
                capture.stop();
            }
            tap.task.abort();
        }
        if let Some(ingress) = state.audio_ingress.take() {
            ingress.cancelled.set(true);
            ingress.ingress.finish();
        }
        for (_, mut handle) in state.playing.drain(..) {
            handle.stop();
        }
    }
}

/// One realtime voice connection: microphone turns in, spoken responses out.
/// Every method runs on the engine's main actor (a tokio `LocalSet`).
#[derive(Clone)]
pub struct RealtimeVoiceSession {
    inner: Rc<Inner>,
}

impl fmt::Debug for RealtimeVoiceSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealtimeVoiceSession")
            .field("configuration", &self.inner.configuration)
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl RealtimeVoiceSession {
    pub fn new(
        configuration: RealtimeVoiceConfiguration,
        api_key: impl Into<String>,
        audio: RealtimeAudio,
        transport: Option<Rc<dyn RealtimeVoiceTransport>>,
        on_event: impl Fn(RealtimeVoiceEvent) + 'static,
    ) -> Self {
        let api_key = api_key.into();
        let transport = transport.unwrap_or_else(|| {
            Rc::new(OpenAiCompatibleRealtimeVoiceTransport::new(configuration.clone(), api_key.clone()))
        });
        let executor_transport = transport.clone();
        let pipeline = RealtimeVoicePipeline::new(RealtimeVoicePipeline::DEFAULT_CAPACITY, move |operation| {
            let transport = executor_transport.clone();
            async move { execute(transport.as_ref(), operation).await }
        });
        let inner = Rc::new(Inner {
            configuration,
            api_key,
            transport,
            audio,
            on_event: Rc::new(on_event),
            hooks: RefCell::default(),
            pipeline,
            state: RefCell::new(State {
                output_reservations: RealtimeVoiceOutputReservationLedger::default(),
                transcript_barrier: RealtimeVoiceCommitBarrier::default(),
                playing: Vec::new(),
                serial: 0,
                start_task: None,
                receive_task: None,
                commit_task: None,
                shutdown_task: None,
                route_task: None,
                metered_hang_up: None,
                shutdown_requested: false,
                input_tap: None,
                turn_open: false,
                audio_graph_installed: false,
                audio_engine_started: false,
                audio_ingress: None,
                audio_ingress_task: None,
                input_tap_generation: None,
                muted: false,
                audio_send_failed: false,
                input_finish_requested: false,
                input_finished: false,
                input_has_audio: false,
                input_generation: 0,
                response_tracker: RealtimeVoiceResponseTracker::default(),
                first_audio_timer: RealtimeFirstAudioTimer::default(),
                task_ledger: RealtimeTaskLedger::default(),
                pipeline_worker_tokens: HashMap::new(),
                session_generation: 0,
                state: RealtimeVoiceSessionState::Idle,
                metered_idle_timeout: Duration::from_secs(30),
                audio_start_override: None,
            }),
        });
        let weak = Rc::downgrade(&inner);
        inner.pipeline.set_on_failure(move |operation, error| {
            if let Some(inner) = weak.upgrade() {
                handle_pipeline_failure(&inner, operation, error);
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.pipeline.set_on_worker(move |role, started, tag| {
            if let Some(inner) = weak.upgrade() {
                record_pipeline_worker(&inner, role, started, tag);
            }
        });
        Self { inner }
    }

    pub fn set_performance_sample_handler(&self, handler: impl Fn(PerformanceSample) + 'static) {
        self.inner.hooks.borrow_mut().performance_sample = Some(Rc::new(handler));
    }

    pub fn set_performance_marker_handler(&self, handler: impl Fn(PerformanceMarker) + 'static) {
        self.inner.hooks.borrow_mut().performance_marker = Some(Rc::new(handler));
    }

    pub fn set_task_snapshot_handler(&self, handler: impl Fn(RealtimeTaskSnapshot) + 'static) {
        self.inner.hooks.borrow_mut().task_snapshot = Some(Rc::new(handler));
    }

    pub fn configuration(&self) -> &RealtimeVoiceConfiguration {
        &self.inner.configuration
    }

    pub fn state(&self) -> RealtimeVoiceSessionState {
        self.inner.state.borrow().state.clone()
    }

    pub fn is_shut_down(&self) -> bool {
        self.inner.state.borrow().shutdown_requested
    }

    pub fn has_pending_input_audio(&self) -> bool {
        self.inner.state.borrow().input_has_audio
    }

    pub fn metered_idle_timeout(&self) -> Duration {
        self.inner.state.borrow().metered_idle_timeout
    }

    pub fn set_metered_idle_timeout(&self, timeout: Duration) {
        self.inner.state.borrow_mut().metered_idle_timeout = timeout;
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }

    /// Connects and opens the microphone for the first turn at once, for a
    /// session the user started by pressing the talk key.
    pub fn start(&self) {
        start(&self.inner, true);
    }

    /// Connects without opening the microphone. The first `begin_input`
    /// opens it. Used to warm a session before any turn.
    pub fn start_without_input(&self) {
        start(&self.inner, false);
    }

    pub fn begin_input(&self) {
        begin_input(&self.inner);
    }

    pub fn discard_input(&self) {
        discard_input(&self.inner);
    }

    pub fn stop(&self) {
        stop(&self.inner);
    }

    pub fn finish_input(&self) {
        finish_input(&self.inner, true);
    }

    pub fn finish_input_transcribing(&self) {
        finish_input(&self.inner, false);
    }

    pub fn refresh_audio_route(&self) {
        recover_audio_route(&self.inner);
    }

    pub fn cancel_current_response(&self) {
        cancel_current_response(&self.inner);
    }

    pub fn speak_text(&self, text: &str, interrupting: bool) -> bool {
        speak_text(&self.inner, text, interrupting)
    }

    #[doc(hidden)]
    pub fn set_audio_start_override_for_testing(&self, start: Option<Box<dyn Fn() -> Result<(), RealtimeError>>>) {
        self.inner.state.borrow_mut().audio_start_override = start.map(Rc::from);
    }

    #[doc(hidden)]
    pub fn output_reservation_snapshot_for_testing(&self) -> (usize, usize) {
        let mut state = self.inner.state.borrow_mut();
        state.sweep_finished_output();
        (state.output_reservations.reserved_frames(), state.output_reservations.reserved_buffers())
    }

    #[doc(hidden)]
    pub fn output_reservations_for_testing(&self) -> Vec<RealtimeVoiceOutputReservation> {
        let mut state = self.inner.state.borrow_mut();
        state.sweep_finished_output();
        state.output_reservations.all_reservations()
    }

    #[doc(hidden)]
    pub fn submit_transcript(&self, text: &str, source: RealtimeVoiceTranscriptSource) {
        let result = {
            let mut state = self.inner.state.borrow_mut();
            let tag = state.current_tag();
            state.transcript_barrier.offer_transcript(text, source, tag)
        };
        if let TranscriptResult::Committed(commit) = result {
            publish_transcript(&self.inner, &commit);
        }
    }

    #[doc(hidden)]
    pub async fn receive_current_fixture_events(&self) {
        let session_id = self.inner.state.borrow().session_generation;
        receive_events(Rc::downgrade(&self.inner), session_id, Rc::new(Cell::new(false))).await;
    }

    #[doc(hidden)]
    pub fn begin_empty_input_fixture(&self) {
        let (session_id, generation, tag) = {
            let mut state = self.inner.state.borrow_mut();
            state.session_generation += 1;
            state.input_generation += 1;
            (state.session_generation, state.input_generation, state.current_tag())
        };
        self.inner.pipeline.advance(session_id, generation);
        let mut state = self.inner.state.borrow_mut();
        state.transcript_barrier.advance(tag);
        state.state = RealtimeVoiceSessionState::Listening;
    }

    #[doc(hidden)]
    pub fn install_audio_ingress_fixture_for_testing(&self, ingress: Arc<RealtimeVoiceAudioIngress>) {
        let tag = {
            let mut state = self.inner.state.borrow_mut();
            state.input_tap_generation = Some(state.input_generation);
            state.current_tag()
        };
        install_audio_ingress_consumer(&self.inner, ingress, tag);
    }
}

async fn execute(transport: &dyn RealtimeVoiceTransport, operation: Operation) -> Result<(), RealtimeError> {
    let tag = operation.tag();
    match operation.kind {
        OperationKind::Audio(data) => transport.send_audio(&data).await,
        OperationKind::ClearInput => transport.clear_input().await,
        OperationKind::CancelResponse => transport.cancel_response().await,
        OperationKind::FinishInput => {
            let request = operation.response_request.ok_or(RealtimeVoiceError::ResponseCorrelationUnavailable)?;
            transport.finish_input(tag, &request).await
        }
        OperationKind::CommitInput => transport.commit_input(tag).await,
        OperationKind::SendText(text) => {
            let request = operation.response_request.ok_or(RealtimeVoiceError::ResponseCorrelationUnavailable)?;
            transport.send_text(&text, &request).await
        }
    }
}

fn emit(inner: &Inner, event: RealtimeVoiceEvent) {
    (inner.on_event)(event);
}

fn emit_error(inner: &Inner, message: String) {
    emit(inner, RealtimeVoiceEvent::Error(message));
}

fn set_state(inner: &Inner, state: RealtimeVoiceSessionState) {
    inner.state.borrow_mut().state = state;
}

fn session_state(inner: &Inner) -> RealtimeVoiceSessionState {
    inner.state.borrow().state.clone()
}

fn start_worker(inner: &Inner, role: RealtimeWorkerRole, tag: Option<RealtimeVoicePacketTag>) -> RealtimeWorkerToken {
    let (token, snapshot) = {
        let mut state = inner.state.borrow_mut();
        let tag = tag.unwrap_or_else(|| state.current_tag());
        state.task_ledger.start(role, tag.session_id, tag.utterance_generation)
    };
    report_snapshot(inner, snapshot);
    token
}

fn finish_worker(inner: &Inner, token: RealtimeWorkerToken) {
    let snapshot = inner.state.borrow_mut().task_ledger.finish(token);
    if let Some(snapshot) = snapshot {
        report_snapshot(inner, snapshot);
    }
}

fn report_snapshot(inner: &Inner, snapshot: RealtimeTaskSnapshot) {
    let handler = inner.hooks.borrow().task_snapshot.clone();
    if let Some(handler) = handler {
        handler(snapshot);
    }
}

fn record_pipeline_worker(inner: &Inner, role: RealtimeWorkerRole, started: bool, tag: RealtimeVoicePacketTag) {
    if started {
        let token = start_worker(inner, role, Some(tag));
        inner.state.borrow_mut().pipeline_worker_tokens.entry(role).or_default().push_back(token);
        return;
    }
    let token = {
        let mut state = inner.state.borrow_mut();
        let tokens = state.pipeline_worker_tokens.get_mut(&role);
        let token = tokens.and_then(VecDeque::pop_front);
        if state.pipeline_worker_tokens.get(&role).is_some_and(VecDeque::is_empty) {
            state.pipeline_worker_tokens.remove(&role);
        }
        token
    };
    if let Some(token) = token {
        finish_worker(inner, token);
    }
}

type ClearSlot = fn(&mut State, u64);

struct TaskExit {
    session: Weak<Inner>,
    token: RealtimeWorkerToken,
    clear: Option<(u64, ClearSlot)>,
}

impl Drop for TaskExit {
    fn drop(&mut self) {
        let Some(inner) = self.session.upgrade() else { return };
        if let Some((serial, clear)) = self.clear {
            clear(&mut inner.state.borrow_mut(), serial);
        }
        finish_worker(&inner, self.token);
    }
}

fn clear_start(state: &mut State, serial: u64) {
    if state.start_task.as_ref().is_some_and(|slot| slot.serial == serial) {
        state.start_task = None;
    }
}

fn clear_receive(state: &mut State, serial: u64) {
    if state.receive_task.as_ref().is_some_and(|slot| slot.serial == serial) {
        state.receive_task = None;
    }
}

fn clear_commit(state: &mut State, serial: u64) {
    if state.commit_task.as_ref().is_some_and(|slot| slot.serial == serial) {
        state.commit_task = None;
    }
}

fn clear_shutdown(state: &mut State, serial: u64) {
    if state.shutdown_task.as_ref().is_some_and(|slot| slot.serial == serial) {
        state.shutdown_task = None;
    }
}

fn start(inner: &Rc<Inner>, opens_input: bool) {
    {
        let state = inner.state.borrow();
        if state.state != RealtimeVoiceSessionState::Idle || state.shutdown_task.is_some() || state.shutdown_requested {
            return;
        }
    }
    set_state(inner, RealtimeVoiceSessionState::Connecting);
    schedule_metered_hang_up(inner);
    let session_id = {
        let mut state = inner.state.borrow_mut();
        state.turn_open = opens_input;
        state.session_generation += 1;
        state.session_generation
    };
    let token = start_worker(inner, RealtimeWorkerRole::Connection, None);
    let serial = inner.state.borrow_mut().next_serial();
    let exit = TaskExit { session: Rc::downgrade(inner), token, clear: Some((serial, clear_start)) };
    let weak = Rc::downgrade(inner);
    let transport = inner.transport.clone();
    let api_key_missing = inner.api_key.is_empty();
    let handle = tokio::task::spawn_local(async move {
        let _exit = exit;
        let connected = if api_key_missing {
            Err(RealtimeVoiceError::MissingApiKey.into())
        } else {
            transport.connect().await
        };
        let Some(inner) = weak.upgrade() else { return };
        match connected.and_then(|()| finish_connecting(&inner, session_id, opens_input)) {
            Ok(()) | Err(RealtimeError::Cancelled) => {}
            Err(error) => {
                let current = {
                    let state = inner.state.borrow();
                    state.state == RealtimeVoiceSessionState::Connecting && state.session_generation == session_id
                };
                if current {
                    let message = error.to_string();
                    set_state(&inner, RealtimeVoiceSessionState::Failed(message.clone()));
                    emit_error(&inner, message);
                    stop(&inner);
                }
            }
        }
    });
    inner.state.borrow_mut().start_task = Some(Slot { serial, handle });
}

fn finish_connecting(inner: &Rc<Inner>, session_id: i64, opens_input: bool) -> Result<(), RealtimeError> {
    {
        let state = inner.state.borrow();
        if state.state != RealtimeVoiceSessionState::Connecting || state.session_generation != session_id {
            return Ok(());
        }
        if state.input_finish_requested {
            return Err(RealtimeVoiceError::EmptyInput.into());
        }
    }
    start_audio_graph(inner);
    if opens_input {
        start_input_audio(inner)?;
    }
    let (tag, generation) = {
        let state = inner.state.borrow();
        if state.state != RealtimeVoiceSessionState::Connecting || state.session_generation != session_id {
            return Ok(());
        }
        (RealtimeVoicePacketTag::new(session_id, state.input_generation), state.input_generation)
    };
    inner.pipeline.advance(session_id, generation);
    {
        let mut state = inner.state.borrow_mut();
        state.transcript_barrier.advance(tag);
        state.state = RealtimeVoiceSessionState::Listening;
    }
    let receiver_token = start_worker(inner, RealtimeWorkerRole::Receiver, Some(tag));
    let serial = inner.state.borrow_mut().next_serial();
    let exit = TaskExit { session: Rc::downgrade(inner), token: receiver_token, clear: Some((serial, clear_receive)) };
    let cancelled = Rc::new(Cell::new(false));
    let weak = Rc::downgrade(inner);
    let flag = cancelled.clone();
    let handle = tokio::task::spawn_local(async move {
        let _exit = exit;
        receive_events(weak, session_id, flag).await;
    });
    inner.state.borrow_mut().receive_task = Some(ReceiveSlot { serial, handle, cancelled });
    emit(inner, RealtimeVoiceEvent::SessionReady);
    if inner.state.borrow().input_finish_requested {
        finish_input(inner, true);
    }
    Ok(())
}

fn begin_input(inner: &Rc<Inner>) {
    schedule_metered_hang_up(inner);
    let queued_cancellation = inner.pipeline.has_queued_response_cancellation();
    let (was_responding, cancel_response, flush, session_id, generation, tag) = {
        let mut state = inner.state.borrow_mut();
        if let Some(slot) = state.commit_task.take() {
            slot.handle.abort();
        }
        let was_responding = state.state == RealtimeVoiceSessionState::Responding;
        let cancel_response =
            was_responding || state.response_tracker.authorized_request_count() > 0 || queued_cancellation;
        let previous = state.current_tag();
        state.output_reservations.invalidate(previous, None);
        state.response_tracker.cancel_tag(previous);
        state.input_generation += 1;
        state.turn_open = true;
        state.input_finish_requested = false;
        state.input_finished = false;
        state.input_has_audio = false;
        state.audio_send_failed = false;
        state.first_audio_timer.reset();
        let flush = state.state == RealtimeVoiceSessionState::Listening || was_responding;
        (was_responding, cancel_response, flush, state.session_generation, state.input_generation, state.current_tag())
    };
    if flush {
        if was_responding {
            let handler = inner.hooks.borrow().performance_marker.clone();
            if let Some(handler) = handler {
                handler(PerformanceMarker { name: "voice.barge_in_requested".into(), captured_at: SystemTime::now() });
            }
        }
        flush_player(inner);
    }
    if was_responding {
        emit(inner, RealtimeVoiceEvent::ResponseInterrupted(None));
    }
    inner.pipeline.advance(session_id, generation);
    inner.state.borrow_mut().transcript_barrier.advance(tag);
    if matches!(session_state(inner), RealtimeVoiceSessionState::Idle | RealtimeVoiceSessionState::Connecting) {
        return;
    }
    if cancel_response {
        inner.pipeline.enqueue(OperationKind::CancelResponse, session_id, generation, None);
    }
    inner.pipeline.enqueue(OperationKind::ClearInput, session_id, generation, None);
    let start_override = inner.state.borrow().audio_start_override.clone();
    let started = match start_override {
        Some(start) => start(),
        None => {
            start_audio_graph(inner);
            start_input_audio(inner)
        }
    };
    match started {
        Ok(()) => set_state(inner, RealtimeVoiceSessionState::Listening),
        Err(error) => {
            let message = error.to_string();
            set_state(inner, RealtimeVoiceSessionState::Failed(message.clone()));
            emit_error(inner, message);
        }
    }
}

fn discard_input(inner: &Rc<Inner>) {
    let (session_id, generation, tag) = {
        let mut state = inner.state.borrow_mut();
        if let Some(slot) = state.commit_task.take() {
            slot.handle.abort();
        }
        let previous = state.current_tag();
        state.output_reservations.invalidate(previous, None);
        state.response_tracker.cancel_tag(previous);
        state.input_generation += 1;
        state.turn_open = false;
        state.input_finish_requested = false;
        state.input_finished = false;
        state.input_has_audio = false;
        state.audio_send_failed = false;
        state.first_audio_timer.reset();
        (state.session_generation, state.input_generation, state.current_tag())
    };
    stop_input_audio(inner);
    inner.pipeline.advance(session_id, generation);
    inner.state.borrow_mut().transcript_barrier.advance(tag);
    if matches!(session_state(inner), RealtimeVoiceSessionState::Idle | RealtimeVoiceSessionState::Connecting) {
        return;
    }
    inner.pipeline.enqueue(OperationKind::ClearInput, session_id, generation, None);
}

fn stop(inner: &Rc<Inner>) {
    {
        let state = inner.state.borrow();
        if state.state == RealtimeVoiceSessionState::Idle
            && state.start_task.is_none()
            && state.receive_task.is_none()
            && state.commit_task.is_none()
            && state.shutdown_task.is_none()
        {
            return;
        }
    }
    shutdown(inner, None);
}

fn shutdown(inner: &Rc<Inner>, failure: Option<String>) {
    let receive = {
        let mut state = inner.state.borrow_mut();
        if state.shutdown_task.is_some() || state.shutdown_requested {
            if failure.is_none() {
                state.state = RealtimeVoiceSessionState::Idle;
            }
            return;
        }
        state.shutdown_requested = true;
        state.turn_open = false;
        state.state = match &failure {
            Some(message) => RealtimeVoiceSessionState::Failed(message.clone()),
            None => RealtimeVoiceSessionState::Idle,
        };
        state.session_generation += 1;
        state.input_generation += 1;
        let tag = state.current_tag();
        state.transcript_barrier.advance(tag);
        state.start_task = None;
        let receive = state.receive_task.take();
        if let Some(receive) = &receive {
            receive.cancelled.set(true);
        }
        if let Some(slot) = state.commit_task.take() {
            slot.handle.abort();
        }
        state.audio_send_failed = true;
        receive
    };
    stop_input_audio(inner);
    {
        let mut state = inner.state.borrow_mut();
        state.output_reservations.invalidate_all();
        for (_, mut handle) in state.playing.drain(..) {
            handle.stop();
        }
    }
    let token = start_worker(inner, RealtimeWorkerRole::Shutdown, None);
    let serial = inner.state.borrow_mut().next_serial();
    let exit = TaskExit { session: Rc::downgrade(inner), token, clear: Some((serial, clear_shutdown)) };
    let transport = inner.transport.clone();
    let pipeline = inner.pipeline.clone();
    let handle = tokio::task::spawn_local(async move {
        let _exit = exit;
        transport.close().await;
        pipeline.stop().await;
        if let Some(receive) = receive {
            let _ = receive.handle.await;
        }
    });
    let mut state = inner.state.borrow_mut();
    state.shutdown_task = Some(Slot { serial, handle });
    state.audio_engine_started = false;
    state.input_finish_requested = false;
    state.input_finished = false;
    state.input_has_audio = false;
    state.response_tracker.reset();
    state.first_audio_timer.reset();
}

fn finish_input(inner: &Rc<Inner>, creates_response: bool) {
    let (session_id, generation, tag) = {
        let mut state = inner.state.borrow_mut();
        state.input_finish_requested = true;
        state.turn_open = false;
        if state.state != RealtimeVoiceSessionState::Listening || state.input_finished {
            return;
        }
        state.input_finished = true;
        state.first_audio_timer.mark_speech_end(uptime_nanoseconds());
        (state.session_generation, state.input_generation, state.current_tag())
    };
    let request = creates_response.then(|| RealtimeVoiceResponseRequest::new(tag));
    let drain = finish_input_audio(inner);
    let token = start_worker(inner, RealtimeWorkerRole::Commit, Some(tag));
    let serial = inner.state.borrow_mut().next_serial();
    let exit = TaskExit { session: Rc::downgrade(inner), token, clear: Some((serial, clear_commit)) };
    let weak = Rc::downgrade(inner);
    let pipeline = inner.pipeline.clone();
    let handle = tokio::task::spawn_local(async move {
        let _exit = exit;
        if let Some(drain) = drain {
            let _ = drain.await;
        }
        let Some(inner) = weak.upgrade() else { return };
        {
            let mut state = inner.state.borrow_mut();
            if state.session_generation != session_id
                || state.input_generation != generation
                || state.state != RealtimeVoiceSessionState::Listening
                || !state.input_finished
                || state.audio_send_failed
            {
                return;
            }
            if !state.input_has_audio {
                state.transcript_barrier.fail_input(tag);
                let message = RealtimeVoiceError::EmptyInput.to_string();
                state.state = RealtimeVoiceSessionState::Failed(message.clone());
                drop(state);
                emit_error(&inner, message);
                return;
            }
            if let Some(request) = &request {
                if !state.response_tracker.authorize(request) {
                    state.transcript_barrier.fail_input(tag);
                    let message = RealtimeVoiceError::ResponseCorrelationUnavailable.to_string();
                    state.state = RealtimeVoiceSessionState::Failed(message.clone());
                    drop(state);
                    emit_error(&inner, message);
                    return;
                }
                state.state = RealtimeVoiceSessionState::Responding;
            }
        }
        let committed_state = if creates_response {
            RealtimeVoiceSessionState::Responding
        } else {
            RealtimeVoiceSessionState::Listening
        };
        drop(inner);
        let result = match &request {
            Some(request) => pipeline.commit(session_id, generation, Some(request.clone())).await,
            None => pipeline.commit_transcribing(session_id, generation).await,
        };
        let Some(inner) = weak.upgrade() else { return };
        let cancel_request = |inner: &Inner| {
            if let Some(request) = &request {
                inner.state.borrow_mut().response_tracker.cancel_request(request);
            }
        };
        match result {
            Ok(result) => {
                let commit = {
                    let mut state = inner.state.borrow_mut();
                    let current = result == CommitResult::Committed
                        && state.transcript_barrier.active_tag() == Some(tag)
                        && generation == state.input_generation
                        && state.state == committed_state
                        && !state.audio_send_failed;
                    if !current {
                        drop(state);
                        cancel_request(&inner);
                        return;
                    }
                    state.transcript_barrier.mark_input_committed(tag)
                };
                if let Some(commit) = commit {
                    publish_transcript(&inner, &commit);
                }
            }
            Err(RealtimeError::Cancelled) => cancel_request(&inner),
            Err(error) => {
                cancel_request(&inner);
                let message = error.to_string();
                {
                    let mut state = inner.state.borrow_mut();
                    if matches!(state.state, RealtimeVoiceSessionState::Failed(_))
                        || state.transcript_barrier.active_tag() != Some(tag)
                        || generation != state.input_generation
                        || state.audio_send_failed
                    {
                        return;
                    }
                    state.transcript_barrier.fail_input(tag);
                    state.state = RealtimeVoiceSessionState::Failed(message.clone());
                }
                emit_error(&inner, message);
            }
        }
    });
    inner.state.borrow_mut().commit_task = Some(Slot { serial, handle });
}

fn cancel_current_response(inner: &Rc<Inner>) {
    let (session_id, generation) = {
        let mut state = inner.state.borrow_mut();
        if state.state != RealtimeVoiceSessionState::Responding && state.response_tracker.authorized_request_count() == 0 {
            return;
        }
        let tag = state.current_tag();
        let active = state.response_tracker.active_response_id().map(str::to_owned);
        state.output_reservations.invalidate(tag, active.as_deref());
        state.response_tracker.cancel();
        (state.session_generation, state.input_generation)
    };
    flush_player(inner);
    set_state(inner, RealtimeVoiceSessionState::Listening);
    emit(inner, RealtimeVoiceEvent::ResponseInterrupted(None));
    inner.pipeline.enqueue(OperationKind::CancelResponse, session_id, generation, None);
}

fn schedule_metered_hang_up(inner: &Rc<Inner>) {
    if RealtimeProvider::new(inner.configuration.provider).billing != Billing::PerMinute {
        return;
    }
    let timeout = {
        let mut state = inner.state.borrow_mut();
        if let Some(previous) = state.metered_hang_up.take() {
            previous.abort();
        }
        state.metered_idle_timeout
    };
    let weak = Rc::downgrade(inner);
    let handle = tokio::task::spawn_local(async move {
        tokio::time::sleep(timeout).await;
        let Some(inner) = weak.upgrade() else { return };
        let busy = {
            let state = inner.state.borrow();
            state.state == RealtimeVoiceSessionState::Responding || state.input_has_audio
        };
        if busy {
            schedule_metered_hang_up(&inner);
        } else {
            stop(&inner);
        }
    });
    inner.state.borrow_mut().metered_hang_up = Some(handle);
}

fn speak_text(inner: &Rc<Inner>, text: &str, interrupting: bool) -> bool {
    if matches!(session_state(inner), RealtimeVoiceSessionState::Idle | RealtimeVoiceSessionState::Failed(_)) {
        return false;
    }
    if text.trim().is_empty() {
        return false;
    }
    schedule_metered_hang_up(inner);
    let (cancel_response, tag) = {
        let state = inner.state.borrow();
        let cancel = interrupting
            && (state.state == RealtimeVoiceSessionState::Responding
                || state.response_tracker.authorized_request_count() > 0);
        (cancel, state.current_tag())
    };
    if interrupting {
        inner.state.borrow_mut().output_reservations.invalidate(tag, None);
        flush_player(inner);
    }
    if cancel_response {
        inner.state.borrow_mut().response_tracker.cancel_tag(tag);
        flush_player(inner);
        set_state(inner, RealtimeVoiceSessionState::Listening);
        emit(inner, RealtimeVoiceEvent::ResponseInterrupted(None));
    }
    let (session_id, generation) = {
        let state = inner.state.borrow();
        (state.session_generation, state.input_generation)
    };
    let request = RealtimeVoiceResponseRequest::new(tag);
    if !inner.state.borrow_mut().response_tracker.authorize(&request) {
        return false;
    }
    if cancel_response {
        inner.pipeline.enqueue(OperationKind::CancelResponse, session_id, generation, None);
    }
    let result =
        inner.pipeline.enqueue(OperationKind::SendText(text.to_owned()), session_id, generation, Some(request.clone()));
    if result != EnqueueResult::Accepted {
        inner.state.borrow_mut().response_tracker.cancel_request(&request);
        return false;
    }
    true
}

fn flush_player(inner: &Inner) {
    let mut state = inner.state.borrow_mut();
    let State { playing, output_reservations, .. } = &mut *state;
    for (reservation, mut handle) in playing.drain(..) {
        handle.stop();
        output_reservations.complete(&reservation);
    }
}

fn start_audio_graph(inner: &Rc<Inner>) {
    let install_route_listener = {
        let mut state = inner.state.borrow_mut();
        let first = !state.audio_graph_installed;
        state.audio_graph_installed = true;
        state.audio_engine_started = true;
        first
    };
    if install_route_listener {
        let mut events = inner.audio.input.route_events();
        let weak = Rc::downgrade(inner);
        let task = tokio::task::spawn_local(async move {
            while let Some(event) = events.recv().await {
                let Some(inner) = weak.upgrade() else { return };
                handle_route_event(&inner, event);
            }
        });
        inner.state.borrow_mut().route_task = Some(task);
    }
}

fn handle_route_event(inner: &Rc<Inner>, event: AudioRouteEvent) {
    match event {
        AudioRouteEvent::Muted(true) => {
            inner.state.borrow_mut().muted = true;
            stop_input_audio(inner);
        }
        AudioRouteEvent::Muted(false) => {
            inner.state.borrow_mut().muted = false;
            route_recovery(inner);
        }
        AudioRouteEvent::DefaultInputChanged(_) | AudioRouteEvent::DevicesChanged => route_recovery(inner),
    }
}

fn route_recovery(inner: &Rc<Inner>) {
    let token = start_worker(inner, RealtimeWorkerRole::RouteRecovery, None);
    recover_audio_route(inner);
    finish_worker(inner, token);
}

fn start_input_audio(inner: &Rc<Inner>) -> Result<(), RealtimeError> {
    {
        let state = inner.state.borrow();
        if !state.turn_open || !state.audio_engine_started || state.muted {
            return Ok(());
        }
        if state.input_tap.is_some() {
            if state.input_tap_generation == Some(state.input_generation) {
                return Ok(());
            }
            drop(state);
            stop_input_audio(inner);
            return start_input_audio(inner);
        }
    }
    let (session_id, generation) = {
        let mut state = inner.state.borrow_mut();
        state.input_tap_generation = Some(state.input_generation);
        (state.session_generation, state.input_generation)
    };
    let ingress = Arc::new(RealtimeVoiceAudioIngress::new(inner.pipeline.capacity_limit()));
    install_audio_ingress_consumer(inner, ingress.clone(), RealtimeVoicePacketTag::new(session_id, generation));
    let capture = inner
        .audio
        .input
        .start(None, AudioFormat { sample_rate: WIRE_SAMPLE_RATE, channels: 1 })
        .map_err(|_| RealtimeVoiceError::AudioUnavailable)?;
    let capture = Rc::new(RefCell::new(Some(capture)));
    let source = capture.clone();
    let task = tokio::task::spawn_local(async move {
        loop {
            let frames = poll_fn(|context| match source.borrow_mut().as_mut() {
                Some(capture) => capture.frames().poll_recv(context),
                None => Poll::Ready(None),
            })
            .await;
            let Some(frames) = frames else { return };
            yield_frames(&ingress, &frames, session_id, generation);
        }
    });
    inner.state.borrow_mut().input_tap = Some(Tap { capture, task });
    Ok(())
}

fn yield_frames(ingress: &RealtimeVoiceAudioIngress, frames: &AudioFrames, session_id: i64, generation: i64) {
    let data = pcm16_wire_bytes(frames);
    if !data.is_empty() {
        ingress.yield_packet(RealtimeVoiceAudioPacket { data, session_id, utterance_generation: generation });
    }
}

/// Mixes to mono, resamples linearly to 24 kHz and writes 16-bit
/// little-endian PCM, in place of `AVAudioConverter` to the wire format.
pub fn pcm16_wire_bytes(frames: &AudioFrames) -> Vec<u8> {
    let channels = usize::from(frames.format.channels.max(1));
    let mono: Vec<f32> =
        frames.samples.chunks(channels).map(|frame| frame.iter().sum::<f32>() / frame.len() as f32).collect();
    if mono.is_empty() || frames.format.sample_rate == 0 {
        return Vec::new();
    }
    let ratio = f64::from(WIRE_SAMPLE_RATE) / f64::from(frames.format.sample_rate);
    let count = ((mono.len() as f64) * ratio).round().max(1.0) as usize;
    let mut bytes = Vec::with_capacity(count * 2);
    for index in 0..count {
        let position = index as f64 / ratio;
        let left = (position.floor() as usize).min(mono.len() - 1);
        let right = (left + 1).min(mono.len() - 1);
        let fraction = (position - left as f64) as f32;
        let sample = mono[left] + (mono[right] - mono[left]) * fraction;
        let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn install_audio_ingress_consumer(inner: &Rc<Inner>, ingress: Arc<RealtimeVoiceAudioIngress>, tag: RealtimeVoicePacketTag) {
    let cancelled = Rc::new(Cell::new(false));
    inner.state.borrow_mut().audio_ingress = Some(Ingress { ingress: ingress.clone(), cancelled: cancelled.clone() });
    let token = start_worker(inner, RealtimeWorkerRole::AudioIngress, Some(tag));
    let exit = TaskExit { session: Rc::downgrade(inner), token, clear: None };
    let weak = Rc::downgrade(inner);
    let task = tokio::task::spawn_local(async move {
        let _exit = exit;
        while let Some(packet) = ingress.next().await {
            if cancelled.get() {
                return;
            }
            let Some(inner) = weak.upgrade() else { return };
            {
                let state = inner.state.borrow();
                if state.session_generation != tag.session_id || state.input_generation != tag.utterance_generation {
                    return;
                }
            }
            if ingress.consume_overflow() {
                fail_input_audio(&inner, tag, Some(&ingress));
                return;
            }
            enqueue_audio(&inner, packet.data, packet.session_id, packet.utterance_generation);
        }
    });
    inner.state.borrow_mut().audio_ingress_task = Some(task);
}

fn stop_input_audio(inner: &Inner) {
    let (tap, ingress) = {
        let mut state = inner.state.borrow_mut();
        state.audio_ingress_task = None;
        (state.input_tap.take(), state.audio_ingress.take())
    };
    if let Some(tap) = tap {
        if let Some(mut capture) = tap.capture.borrow_mut().take() {
            capture.stop();
        }
        tap.task.abort();
    }
    if let Some(ingress) = ingress {
        ingress.cancelled.set(true);
        ingress.ingress.finish();
    }
}

fn finish_input_audio(inner: &Inner) -> Option<JoinHandle<()>> {
    let (tap, ingress, drain, tag) = {
        let mut state = inner.state.borrow_mut();
        (state.input_tap.take(), state.audio_ingress.take(), state.audio_ingress_task.take(), state.current_tag())
    };
    if let Some(tap) = tap {
        if let Some(mut capture) = tap.capture.borrow_mut().take() {
            if let Some(ingress) = &ingress {
                while let Ok(frames) = capture.frames().try_recv() {
                    yield_frames(&ingress.ingress, &frames, tag.session_id, tag.utterance_generation);
                }
            }
            capture.stop();
        }
        tap.task.abort();
    }
    if let Some(ingress) = ingress {
        ingress.ingress.finish();
    }
    drain
}

fn enqueue_audio(inner: &Rc<Inner>, data: Vec<u8>, session_id: i64, generation: i64) {
    {
        let state = inner.state.borrow();
        if session_id != state.session_generation
            || generation != state.input_generation
            || Some(generation) != state.input_tap_generation
            || state.state != RealtimeVoiceSessionState::Listening
            || state.audio_send_failed
        {
            return;
        }
    }
    match inner.pipeline.enqueue_audio(data, session_id, generation) {
        EnqueueResult::Accepted => inner.state.borrow_mut().input_has_audio = true,
        EnqueueResult::Stale | EnqueueResult::Failed => {}
        EnqueueResult::Full => fail_input_audio(inner, RealtimeVoicePacketTag::new(session_id, generation), None),
    }
}

fn fail_input_audio(inner: &Rc<Inner>, tag: RealtimeVoicePacketTag, ingress: Option<&Arc<RealtimeVoiceAudioIngress>>) {
    {
        let mut state = inner.state.borrow_mut();
        if tag != state.current_tag() {
            return;
        }
        if let (Some(ingress), Some(current)) = (ingress, &state.audio_ingress)
            && !Arc::ptr_eq(ingress, &current.ingress)
        {
            return;
        }
        if state.audio_send_failed {
            return;
        }
        state.audio_send_failed = true;
        state.transcript_barrier.fail_input(tag);
    }
    stop_input_audio(inner);
    emit_error(inner, RealtimeVoiceError::AudioBufferFull.to_string());
}

fn handle_pipeline_failure(inner: &Rc<Inner>, operation: Operation, error: RealtimeError) {
    if matches!(operation.kind, OperationKind::FinishInput | OperationKind::CommitInput) {
        return;
    }
    {
        let mut state = inner.state.borrow_mut();
        if state.shutdown_requested || operation.tag() != state.current_tag() {
            return;
        }
        state.transcript_barrier.fail_input(operation.tag());
    }
    let message = error.to_string();
    shutdown(inner, Some(message.clone()));
    emit_error(inner, message);
}

async fn receive_events(weak: Weak<Inner>, session_id: i64, cancelled: Rc<Cell<bool>>) {
    loop {
        if cancelled.get() {
            return;
        }
        let Some(inner) = weak.upgrade() else { return };
        let received_generation = inner.state.borrow().input_generation;
        let transport = inner.transport.clone();
        drop(inner);
        let received = transport.receive().await;
        if cancelled.get() {
            return;
        }
        let Some(inner) = weak.upgrade() else { return };
        match received {
            Err(RealtimeError::Cancelled) => return,
            Err(error) => {
                if inner.state.borrow().session_generation != session_id {
                    return;
                }
                let message = error.to_string();
                set_state(&inner, RealtimeVoiceSessionState::Failed(message.clone()));
                stop_input_audio(&inner);
                emit_error(&inner, message);
                return;
            }
            Ok(event) => {
                if inner.state.borrow().session_generation != session_id {
                    continue;
                }
                handle_transport_event(&inner, event, session_id, received_generation);
            }
        }
    }
}

fn handle_transport_event(
    inner: &Rc<Inner>,
    event: RealtimeVoiceTransportEvent,
    session_id: i64,
    received_generation: i64,
) {
    use RealtimeVoiceTransportEvent as Event;
    let same_generation = || inner.state.borrow().input_generation == received_generation;
    match event {
        Event::TranscriptDelta(text, correlation) => {
            let RealtimeVoiceTranscriptCorrelation::Matched(tag) = correlation else { return };
            if inner.state.borrow().transcript_barrier.active_tag() == Some(tag) {
                emit(inner, RealtimeVoiceEvent::TranscriptDelta(text));
            }
        }
        Event::TranscriptFinal(text, correlation) => {
            let RealtimeVoiceTranscriptCorrelation::Matched(tag) = correlation else { return };
            let result =
                inner.state.borrow_mut().transcript_barrier.offer_transcript(&text, RealtimeVoiceTranscriptSource::Realtime, tag);
            if let TranscriptResult::Committed(commit) = result {
                publish_transcript(inner, &commit);
            }
        }
        Event::SessionReady => {
            if same_generation() {
                emit(inner, RealtimeVoiceEvent::SessionReady);
            }
        }
        Event::SpeechStopped => {
            if same_generation() {
                emit(inner, RealtimeVoiceEvent::SpeechStopped);
            }
        }
        Event::SpeechStarted => {
            if !same_generation() {
                return;
            }
            let cancels = {
                let mut state = inner.state.borrow_mut();
                let responding = state.state == RealtimeVoiceSessionState::Responding;
                if responding {
                    let active = state.response_tracker.active_response_id().map(str::to_owned);
                    state
                        .output_reservations
                        .invalidate(RealtimeVoicePacketTag::new(session_id, received_generation), active.as_deref());
                }
                responding
            };
            if cancels {
                flush_player(inner);
                inner.state.borrow_mut().response_tracker.cancel();
                inner.pipeline.enqueue(OperationKind::CancelResponse, session_id, received_generation, None);
            }
            set_state(inner, RealtimeVoiceSessionState::Listening);
            emit(inner, RealtimeVoiceEvent::SpeechStarted);
        }
        Event::Audio(data, response_id) => {
            let response_tag = {
                let state = inner.state.borrow();
                let current = state.current_tag();
                match (&response_id, state.response_tracker.active_request()) {
                    (Some(id), Some(request))
                        if request.tag == current
                            && state.response_tracker.accepts_for_tag(Some(id), current) =>
                    {
                        Some(request.tag)
                    }
                    _ => None,
                }
            };
            let (Some(tag), Some(response_id)) = (response_tag, response_id) else { return };
            set_state(inner, RealtimeVoiceSessionState::Responding);
            schedule_audio(inner, &data, &response_id, tag);
        }
        Event::ResponseStarted(response_id, metadata) => {
            let (admission, current) = {
                let mut state = inner.state.borrow_mut();
                let admission = state.response_tracker.admit(response_id.as_deref(), metadata.as_ref());
                (admission, state.current_tag())
            };
            match admission {
                Admission::Accepted(request) => {
                    if request.tag != current {
                        inner.state.borrow_mut().response_tracker.cancel_request(&request);
                        emit_error(inner, RealtimeVoiceError::ResponseCorrelationUnavailable.to_string());
                        return;
                    }
                    set_state(inner, RealtimeVoiceSessionState::Responding);
                    emit(inner, RealtimeVoiceEvent::ResponseStarted(response_id));
                }
                Admission::MissingMetadata => {
                    inner.state.borrow_mut().response_tracker.cancel();
                    emit_error(inner, RealtimeVoiceError::ResponseCorrelationUnavailable.to_string());
                }
                Admission::DuplicateActive | Admission::Stale | Admission::ActiveResponse => {}
            }
        }
        Event::ResponseFinished(response_id) => {
            let finished = {
                let mut state = inner.state.borrow_mut();
                let current = state.current_tag();
                state.response_tracker.active_request().is_some_and(|request| request.tag == current)
                    && state.response_tracker.finish(response_id.as_deref())
            };
            if !finished {
                return;
            }
            set_state(inner, RealtimeVoiceSessionState::Listening);
            schedule_metered_hang_up(inner);
            emit(inner, RealtimeVoiceEvent::ResponseFinished(response_id));
        }
        Event::ResponseInterrupted(response_id) => {
            let interrupted = {
                let mut state = inner.state.borrow_mut();
                let current = state.current_tag();
                let Some(tag) = state.response_tracker.active_request().map(|request| request.tag) else { return };
                if tag != current || !state.response_tracker.interrupt(response_id.as_deref()) {
                    return;
                }
                state.output_reservations.invalidate(tag, response_id.as_deref());
                true
            };
            if interrupted {
                flush_player(inner);
                set_state(inner, RealtimeVoiceSessionState::Listening);
                emit(inner, RealtimeVoiceEvent::ResponseInterrupted(response_id));
            }
        }
        Event::AssistantTranscriptDelta(text, response_id) => {
            let accepted = {
                let state = inner.state.borrow();
                state.response_tracker.accepts_for_tag(response_id.as_deref(), state.current_tag())
            };
            if accepted {
                emit(inner, RealtimeVoiceEvent::AssistantTranscriptDelta(text, response_id));
            }
        }
        Event::AssistantTranscriptFinal(text, response_id) => {
            let accepted = {
                let state = inner.state.borrow();
                state.response_tracker.accepts_for_tag(response_id.as_deref(), state.current_tag())
            };
            if accepted {
                emit(inner, RealtimeVoiceEvent::AssistantTranscriptFinal(text, response_id));
            }
        }
        Event::Error(message) => {
            if !same_generation() {
                return;
            }
            inner
                .state
                .borrow_mut()
                .transcript_barrier
                .fail_input(RealtimeVoicePacketTag::new(session_id, received_generation));
            emit_error(inner, message);
        }
        Event::Ignored => {}
    }
}

fn publish_transcript(inner: &Inner, commit: &RealtimeVoiceTranscriptCommit) {
    if inner.state.borrow_mut().transcript_barrier.dispatch(commit) == DispatchResult::Dispatched {
        emit(inner, RealtimeVoiceEvent::TranscriptFinal(commit.text.clone()));
    }
}

fn schedule_audio(inner: &Rc<Inner>, data: &[u8], response_id: &str, tag: RealtimeVoicePacketTag) {
    if data.is_empty() || !data.len().is_multiple_of(2) {
        return;
    }
    let frame_count = data.len() / 2;
    let reservation = {
        let mut state = inner.state.borrow_mut();
        state.sweep_finished_output();
        state.output_reservations.reserve(tag, response_id, frame_count)
    };
    let Some(reservation) = reservation else {
        fail_output_audio(inner, response_id, RealtimeVoiceError::AudioOutputBufferFull);
        return;
    };
    let samples: Vec<f32> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0)
        .collect();
    match inner.audio.output.play(samples, WIRE_SAMPLE_RATE) {
        Ok(handle) => inner.state.borrow_mut().playing.push((reservation, handle)),
        Err(_) => {
            inner.state.borrow_mut().output_reservations.complete(&reservation);
            fail_output_audio(inner, response_id, RealtimeVoiceError::AudioUnavailable);
            return;
        }
    }
    let sample = inner.state.borrow_mut().first_audio_timer.mark_first_audio(uptime_nanoseconds());
    if let Some(sample) = sample {
        let handler = inner.hooks.borrow().performance_sample.clone();
        if let Some(handler) = handler {
            handler(sample);
        }
    }
}

fn fail_output_audio(inner: &Rc<Inner>, response_id: &str, error: RealtimeVoiceError) {
    let (session_id, generation) = {
        let mut state = inner.state.borrow_mut();
        let tag = state.current_tag();
        state.output_reservations.invalidate(tag, None);
        if !state.response_tracker.accepts(Some(response_id)) {
            return;
        }
        state.response_tracker.cancel();
        (state.session_generation, state.input_generation)
    };
    flush_player(inner);
    set_state(inner, RealtimeVoiceSessionState::Listening);
    emit(inner, RealtimeVoiceEvent::ResponseInterrupted(None));
    inner.pipeline.enqueue(OperationKind::CancelResponse, session_id, generation, None);
    emit_error(inner, error.to_string());
}

fn recover_audio_route(inner: &Rc<Inner>) {
    let was_listening = {
        let state = inner.state.borrow();
        let listening = state.state == RealtimeVoiceSessionState::Listening;
        if !listening && state.state != RealtimeVoiceSessionState::Responding {
            return;
        }
        if listening && (state.input_finish_requested || state.input_finished) {
            return;
        }
        listening
    };
    stop_input_audio(inner);
    {
        let mut state = inner.state.borrow_mut();
        state.output_reservations.invalidate_all();
        state.audio_engine_started = false;
        for (_, mut handle) in state.playing.drain(..) {
            handle.stop();
        }
    }
    start_audio_graph(inner);
    let restarted = if was_listening { start_input_audio(inner) } else { Ok(()) };
    if let Err(error) = restarted {
        let message = error.to_string();
        set_state(inner, RealtimeVoiceSessionState::Failed(message.clone()));
        emit_error(inner, message);
    }
}
