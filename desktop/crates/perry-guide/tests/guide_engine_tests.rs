use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_guide::ax_models::{AXElement, AXElementFrame, AXSnapshot, Point, Role};
use perry_guide::click_advance_matcher::{ClickAdvanceMatcher, ClickOutcome};
use perry_guide::guide_engine::{AdvanceResult, GuideEngine, Phase};
use perry_guide::guide_plan::{
    AXGuidePlanner, GuideCompletionEvidence, GuideContext, GuideDecision, GuideError, GuideObservation, GuideObserving,
    GuidePlanner, GuidePlannerError, GuideProgress, GuideResult, GuideStep, Postcondition, Target,
};
use perry_runtimes::BoxFuture;
use tokio::sync::{Notify, oneshot};

#[derive(Debug)]
struct CaptureUnavailable;

impl fmt::Display for CaptureUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("captureUnavailable")
    }
}

impl std::error::Error for CaptureUnavailable {}

#[derive(Default)]
struct StubState {
    index: usize,
    element_reads: usize,
    probe_reads: usize,
    scripted_signals: VecDeque<bool>,
    held_values: VecDeque<bool>,
    held_signal_waiter: Option<oneshot::Sender<bool>>,
    waiting_for_signal: bool,
}

struct StubObserver {
    observations: Vec<GuideObservation>,
    failure_at_read: Option<usize>,
    failure_at_probe: Option<usize>,
    hold_signals: bool,
    state: Mutex<StubState>,
    waiting: Notify,
}

impl StubObserver {
    fn new(observations: Vec<GuideObservation>) -> Self {
        Self {
            observations,
            failure_at_read: None,
            failure_at_probe: None,
            hold_signals: false,
            state: Mutex::new(StubState::default()),
            waiting: Notify::new(),
        }
    }

    fn snapshots(snapshots: Vec<AXSnapshot>) -> Self {
        Self::new(
            snapshots.into_iter().map(|s| GuideObservation::new(s).identified(Some(42), Some(7), Some(1))).collect(),
        )
    }

    fn failure_at_read(mut self, index: usize) -> Self {
        self.failure_at_read = Some(index);
        self
    }

    fn failure_at_probe(mut self, index: usize) -> Self {
        self.failure_at_probe = Some(index);
        self
    }

    fn signals(self, signals: &[bool]) -> Self {
        self.state.lock().unwrap().scripted_signals = signals.iter().copied().collect();
        self
    }

    fn hold_signals(mut self) -> Self {
        self.hold_signals = true;
        self
    }

    fn current(&self, index: usize) -> GuideObservation {
        self.observations[index.min(self.observations.len() - 1)].clone()
    }

    fn read(&self) -> GuideResult<GuideObservation> {
        let mut state = self.state.lock().unwrap();
        if Some(state.index) == self.failure_at_read {
            state.index += 1;
            return Err(GuideError::other(CaptureUnavailable));
        }
        let observation = self.current(state.index);
        state.index += 1;
        Ok(observation)
    }

    fn emit(&self, signaled: bool) {
        let mut state = self.state.lock().unwrap();
        if let Some(waiter) = state.held_signal_waiter.take() {
            state.waiting_for_signal = false;
            let _ = waiter.send(signaled);
        } else {
            state.held_values.push_back(signaled);
        }
    }

    async fn until_waiting(&self) {
        if self.state.lock().unwrap().waiting_for_signal {
            return;
        }
        self.waiting.notified().await;
    }

    fn read_count(&self) -> usize {
        self.state.lock().unwrap().index
    }

    fn element_read_count(&self) -> usize {
        self.state.lock().unwrap().element_reads
    }

    fn probe_read_count(&self) -> usize {
        self.state.lock().unwrap().probe_reads
    }
}

impl GuideObserving for StubObserver {
    fn observe(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        let result = self.read();
        Box::pin(async move { result })
    }

    fn observe_elements(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        self.state.lock().unwrap().element_reads += 1;
        self.observe()
    }

    fn probe_target(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        let result = {
            let mut state = self.state.lock().unwrap();
            if Some(state.probe_reads) == self.failure_at_probe {
                state.probe_reads += 1;
                Err(GuideError::other(CaptureUnavailable))
            } else {
                state.probe_reads += 1;
                Ok(self.current(state.index))
            }
        };
        Box::pin(async move { result })
    }

    fn await_ui_change(&self, _within: Duration) -> BoxFuture<'_, bool> {
        let receiver = {
            let mut state = self.state.lock().unwrap();
            if let Some(signal) = state.scripted_signals.pop_front() {
                return Box::pin(async move { signal });
            }
            if let Some(signal) = state.held_values.pop_front() {
                return Box::pin(async move { signal });
            }
            if !self.hold_signals {
                return Box::pin(async { false });
            }
            let (sender, receiver) = oneshot::channel();
            state.held_signal_waiter = Some(sender);
            state.waiting_for_signal = true;
            receiver
        };
        self.waiting.notify_one();
        Box::pin(async move { receiver.await.unwrap_or(false) })
    }
}

fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

struct CountingPlanner {
    path: Vec<GuideStep>,
    decisions: Mutex<VecDeque<GuideDecision>>,
    next_step_calls: AtomicUsize,
    visible_path_calls: AtomicUsize,
}

impl CountingPlanner {
    fn new(path: Vec<GuideStep>, decisions: Vec<GuideDecision>) -> Arc<Self> {
        Arc::new(Self {
            path,
            decisions: Mutex::new(decisions.into()),
            next_step_calls: AtomicUsize::new(0),
            visible_path_calls: AtomicUsize::new(0),
        })
    }

    fn next_step_calls(&self) -> usize {
        self.next_step_calls.load(Ordering::SeqCst)
    }

    fn visible_path_calls(&self) -> usize {
        self.visible_path_calls.load(Ordering::SeqCst)
    }
}

impl GuidePlanner for CountingPlanner {
    fn next_step<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _progress: &'a GuideProgress,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<GuideDecision>> {
        self.next_step_calls.fetch_add(1, Ordering::SeqCst);
        let decision = self
            .decisions
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly });
        ready(Ok(decision))
    }

    fn visible_path<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<Vec<GuideStep>>> {
        self.visible_path_calls.fetch_add(1, Ordering::SeqCst);
        ready(Ok(self.path.clone()))
    }
}

struct QueueGuidePlanner {
    steps: Vec<Option<GuideStep>>,
    position: Mutex<usize>,
}

impl QueueGuidePlanner {
    fn new(steps: Vec<GuideStep>) -> Arc<Self> {
        Arc::new(Self { steps: steps.into_iter().map(Some).collect(), position: Mutex::new(0) })
    }
}

impl GuidePlanner for QueueGuidePlanner {
    fn next_step<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _progress: &'a GuideProgress,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<GuideDecision>> {
        let mut position = self.position.lock().unwrap();
        let decision = match self.steps.get(*position) {
            Some(Some(step)) => GuideDecision::Step(step.clone()),
            _ => GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly },
        };
        *position += 1;
        ready(Ok(decision))
    }

    fn visible_path<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<Vec<GuideStep>>> {
        *self.position.lock().unwrap() = self.steps.len();
        ready(Ok(self.steps.iter().flatten().cloned().collect()))
    }
}

type Decide = dyn Fn(&GuideObservation, &GuideProgress) -> Option<GuideStep> + Send + Sync;

struct ObservationPlanner {
    decide: Box<Decide>,
}

impl ObservationPlanner {
    fn new(
        decide: impl Fn(&GuideObservation, &GuideProgress) -> Option<GuideStep> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self { decide: Box::new(decide) })
    }
}

impl GuidePlanner for ObservationPlanner {
    fn next_step<'a>(
        &'a self,
        _goal: &'a str,
        observation: &'a GuideObservation,
        progress: &'a GuideProgress,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<GuideDecision>> {
        let decision = match (self.decide)(observation, progress) {
            Some(step) => GuideDecision::Step(step),
            None => GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly },
        };
        ready(Ok(decision))
    }

    fn visible_path<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<Vec<GuideStep>>> {
        ready(Ok(Vec::new()))
    }
}

struct DecisionQueuePlanner {
    decisions: Vec<GuideDecision>,
    position: Mutex<usize>,
    contexts: Mutex<Vec<GuideContext>>,
}

impl DecisionQueuePlanner {
    fn new(decisions: Vec<GuideDecision>) -> Arc<Self> {
        Arc::new(Self { decisions, position: Mutex::new(0), contexts: Mutex::new(Vec::new()) })
    }

    fn contexts(&self) -> Vec<GuideContext> {
        self.contexts.lock().unwrap().clone()
    }
}

impl GuidePlanner for DecisionQueuePlanner {
    fn next_step<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _progress: &'a GuideProgress,
        context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<GuideDecision>> {
        self.contexts.lock().unwrap().push(context.clone());
        let mut position = self.position.lock().unwrap();
        let decision = self
            .decisions
            .get(*position)
            .cloned()
            .unwrap_or(GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly });
        *position += 1;
        ready(Ok(decision))
    }

    fn visible_path<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<Vec<GuideStep>>> {
        ready(Ok(Vec::new()))
    }
}

struct ScreenshotRecordingPlanner {
    path: Vec<GuideStep>,
    next: GuideStep,
    screenshots: Mutex<Vec<Option<Vec<u8>>>>,
}

impl GuidePlanner for ScreenshotRecordingPlanner {
    fn next_step<'a>(
        &'a self,
        _goal: &'a str,
        observation: &'a GuideObservation,
        _progress: &'a GuideProgress,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<GuideDecision>> {
        self.screenshots.lock().unwrap().push(observation.screenshot_data.clone());
        ready(Ok(GuideDecision::Step(self.next.clone())))
    }

    fn visible_path<'a>(
        &'a self,
        _goal: &'a str,
        _observation: &'a GuideObservation,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<Vec<GuideStep>>> {
        ready(Ok(self.path.clone()))
    }
}

fn button(id: &str, label: Option<&str>) -> AXElement {
    AXElement::new(id, Role::Button, label, AXElementFrame::new(10.0, 20.0, 90.0, 30.0), true)
}

fn labeled(id: &str, label: &str) -> AXElement {
    button(id, Some(label))
}

fn snapshot(elements: Vec<AXElement>) -> AXSnapshot {
    AXSnapshot::new("com.apple.finder", "Desktop", elements)
}

fn snapshot_in(elements: Vec<AXElement>, bundle_id: &str, title: &str) -> AXSnapshot {
    AXSnapshot::new(bundle_id, title, elements)
}

fn observation(elements: Vec<AXElement>) -> GuideObservation {
    observation_with(elements, "Desktop", Some(42), Some(7), Some(1))
}

fn observation_with(
    elements: Vec<AXElement>,
    title: &str,
    process_id: Option<i32>,
    window_id: Option<i64>,
    generation: Option<u64>,
) -> GuideObservation {
    GuideObservation::new(snapshot_in(elements, "com.apple.finder", title))
        .identified(process_id, window_id, generation)
}

fn click() -> Point {
    Point::new(55.0, 35.0)
}

fn explanation_only() -> GuideDecision {
    GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly }
}

fn engine(planner: Arc<dyn GuidePlanner>, observer: Arc<dyn GuideObserving>) -> GuideEngine {
    GuideEngine::new(planner, observer)
}

async fn start(engine: &GuideEngine, goal: &str) -> GuideResult<Option<GuideStep>> {
    engine.start(goal, None, GuideContext::empty()).await
}

fn planner_error<T: fmt::Debug>(result: GuideResult<T>) -> GuidePlannerError {
    match result {
        Err(GuideError::Planner(error)) => error,
        other => panic!("expected a planner error, got {other:?}"),
    }
}

fn postcondition_engine(before: GuideObservation, after: GuideObservation, opens_window: bool) -> GuideEngine {
    let step = GuideStep::new("open it", Target::ax("target"))
        .with_postcondition(Postcondition::exists("done"))
        .with_opens_window(opens_window);
    engine(QueueGuidePlanner::new(vec![step]), Arc::new(StubObserver::new(vec![before, after])))
}

fn assert_blocked_without_progress(result: &AdvanceResult, engine: &GuideEngine) {
    assert!(matches!(result, AdvanceResult::Blocked { .. }), "expected blocked, got {result:?}");
    assert!(engine.progress().completed_instructions().is_empty());
}

fn advanced(result: &AdvanceResult) -> (&GuideStep, isize) {
    match result {
        AdvanceResult::Advanced { to_step, step_index } => (to_step, *step_index),
        other => panic!("expected advance, got {other:?}"),
    }
}

#[tokio::test]
async fn test_second_step_is_planned_from_the_changed_ui() {
    let first = snapshot(vec![labeled("open", "Open")]);
    let changed = snapshot(vec![labeled("insert", "Insert Row")]);
    let observer = Arc::new(StubObserver::snapshots(vec![first, changed]));
    let planner = ObservationPlanner::new(|observation, _| {
        if observation.snapshot.element("open").is_some() {
            return Some(
                GuideStep::new("open it", Target::ax("open")).with_postcondition(Postcondition::absent("open")),
            );
        }
        if observation.snapshot.element("insert").is_some() {
            return Some(GuideStep::new("insert a row", Target::ax("insert")));
        }
        None
    });
    let engine = engine(planner, observer);

    let first_step = start(&engine, "add a row").await.unwrap();
    assert_eq!(first_step.map(|s| s.instruction).as_deref(), Some("open it"));

    let result = engine.accept_click(click()).await;
    let (next, index) = advanced(&result);
    assert_eq!(index, 1);
    assert_eq!(next.instruction, "insert a row");
}

#[tokio::test]
async fn test_wrong_click_does_not_advance() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]));
    let planner = QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]);
    let engine = engine(planner, observer.clone());
    start(&engine, "open the file").await.unwrap();

    let miss = engine.accept_click(Point::new(400.0, 400.0)).await;
    assert_eq!(miss, AdvanceResult::IgnoredClick { step_index: 0, hit_label: None });
    assert_eq!(observer.read_count(), 1, "a missed click must not consume an observation");
    assert_eq!(engine.phase(), Phase::Presenting { step_index: 0 });
}

#[tokio::test]
async fn test_any_click_on_a_verbal_step_counts_as_the_user_acting() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]));
    let planner = QueueGuidePlanner::new(vec![
        GuideStep::new("click the control yourself", Target::VerbalOnly),
        GuideStep::new("open it", Target::ax("target")),
    ]);
    let engine = engine(planner, observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(Point::new(400.0, 400.0)).await;
    let (next, index) = advanced(&result);
    assert_eq!(index, 1);
    assert_eq!(next.instruction, "open it");
}

#[tokio::test]
async fn test_click_on_a_different_visible_control_does_not_advance() {
    let initial = snapshot(vec![
        labeled("target", "Open"),
        AXElement::new("other", Role::Button, Some("Other"), AXElementFrame::new(200.0, 20.0, 90.0, 30.0), true),
    ]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial]));
    let planner = QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]);
    let engine = engine(planner, observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(Point::new(245.0, 35.0)).await;
    assert_eq!(result, AdvanceResult::IgnoredClick { step_index: 0, hit_label: Some("Other".into()) });
}

#[tokio::test]
async fn test_a_planned_step_rings_its_own_control_after_the_reads_indexes_shift() {
    fn row(id: &str, label: &str, y: f64) -> AXElement {
        AXElement::new(id, Role::Button, Some(label), AXElementFrame::new(10.0, y, 180.0, 24.0), true)
    }
    let first = snapshot(vec![row("s1:12", "Appearance", 200.0), row("s1:20", "Dark", 300.0)]);
    let second =
        snapshot(vec![row("s2:12", "Light", 300.0), row("s2:20", "Accent", 340.0), row("s2:25", "Dark", 320.0)]);
    let engine = engine(
        QueueGuidePlanner::new(vec![
            GuideStep::new("Click Appearance", Target::ax("s1:12")),
            GuideStep::new("Click Dark", Target::ax("s1:20")),
        ]),
        Arc::new(StubObserver::snapshots(vec![first, second])),
    );
    start(&engine, "dark mode").await.unwrap();

    let result = engine.accept_click(Point::new(100.0, 212.0)).await;
    let (next, _) = advanced(&result);
    assert_eq!(next.instruction, "Click Dark");
    let presentation = engine.current_presentation();
    let target = presentation.and_then(|p| p.target);
    assert_eq!(target.as_ref().map(|t| t.stable_id.as_str()), Some("s2:25"));
    assert_eq!(target.as_ref().and_then(|t| t.label.as_deref()), Some("Dark"));
}

#[tokio::test]
async fn test_a_menu_item_click_advances_when_its_proof_close_with_the_menu() {
    let item = AXElement::new(
        "s1:245",
        Role::MenuItem,
        Some("Show Path Bar"),
        AXElementFrame::new(10.0, 20.0, 90.0, 30.0),
        true,
    );
    let engine = engine(
        QueueGuidePlanner::new(vec![
            GuideStep::new("Click Show Path Bar", Target::ax("s1:245"))
                .with_postcondition(Postcondition::label_equals("s1:245", "Hide Path Bar")),
        ]),
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![item]), snapshot(vec![labeled("s2:3", "Back")])])),
    );
    start(&engine, "show the path bar").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(engine.progress().user_confirmed_instructions(), ["Click Show Path Bar"]);
}

#[tokio::test]
async fn test_a_proof_that_was_true_before_the_click_does_not_verify_the_step() {
    let view =
        AXElement::new("menubar:View", Role::Menu, Some("View"), AXElementFrame::new(10.0, 20.0, 90.0, 30.0), true);
    let engine = engine(
        QueueGuidePlanner::new(vec![
            GuideStep::new("Click View", Target::ax("menubar:View"))
                .with_postcondition(Postcondition::exists("menubar:View")),
        ]),
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![view])])),
    );
    start(&engine, "show the path bar").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    let progress = engine.progress();
    assert_eq!(progress.user_confirmed_instructions(), ["Click View"]);
    assert!(progress.completed_instructions().is_empty());
}

#[tokio::test]
async fn test_a_click_that_changes_the_screen_advances_when_its_proof_cannot_be_seen() {
    let item = AXElement::new(
        "menu:View/Show Path Bar",
        Role::MenuItem,
        Some("Show Path Bar"),
        AXElementFrame::new(10.0, 20.0, 90.0, 30.0),
        true,
    );
    let engine = engine(
        QueueGuidePlanner::new(vec![
            GuideStep::new("Click Show Path Bar", Target::ax("menu:View/Show Path Bar"))
                .with_postcondition(Postcondition::exists("menu:View/Hide Path Bar")),
        ]),
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![item]), snapshot(vec![labeled("s2:3", "Back")])])),
    );
    start(&engine, "show the path bar").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(engine.progress().user_confirmed_instructions(), ["Click Show Path Bar"]);
}

#[tokio::test]
async fn test_opening_a_menu_counts_as_the_click_taking_effect() {
    let view =
        AXElement::new("menubar:View", Role::Menu, Some("View"), AXElementFrame::new(10.0, 20.0, 90.0, 30.0), true);
    let row = labeled("s1:47", "draft-a.txt");
    let item = AXElement::new(
        "menu:View/Show Path Bar",
        Role::MenuItem,
        Some("Show Path Bar"),
        AXElementFrame::new(10.0, 60.0, 200.0, 22.0),
        true,
    );
    let engine = engine(
        QueueGuidePlanner::new(vec![
            GuideStep::new("Click View", Target::ax("menubar:View")).with_postcondition(Postcondition::absent("s1:47")),
        ]),
        Arc::new(StubObserver::snapshots(vec![
            snapshot(vec![view.clone(), row.clone()]),
            snapshot(vec![item, view, row]),
        ])),
    );
    start(&engine, "show the path bar").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(engine.progress().user_confirmed_instructions(), ["Click View"]);
}

#[tokio::test]
async fn test_done_advances_a_step_whose_proof_never_appears() {
    let engine = engine(
        QueueGuidePlanner::new(vec![
            GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("never")),
        ]),
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])])),
    );
    start(&engine, "g").await.unwrap();

    let result = engine.user_acted().await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    let progress = engine.progress();
    assert_eq!(progress.user_confirmed_instructions(), ["open it"]);
    assert!(progress.completed_instructions().is_empty());
}

#[tokio::test]
async fn test_a_click_on_a_step_without_proof_counts_as_the_user_doing_it() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]));
    let planner = QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]);
    let engine = engine(planner, observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    let progress = engine.progress();
    assert_eq!(progress.user_confirmed_instructions(), ["open it"]);
    assert!(progress.completed_instructions().is_empty());
}

#[tokio::test]
async fn test_unrelated_change_without_postcondition_cannot_verify_step() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let changed = snapshot_in(
        vec![labeled("target", "Open"), labeled("unrelated", "Notification")],
        "com.apple.finder",
        "Other title",
    );
    let engine = engine(
        QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]),
        Arc::new(StubObserver::snapshots(vec![initial, changed])),
    );
    start(&engine, "g").await.unwrap();
    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert!(engine.progress().completed_instructions().is_empty());
}

#[tokio::test]
async fn test_explicit_confirmation_can_advance_without_observable_change() {
    let engine = engine(
        QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]),
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])])),
    );
    start(&engine, "g").await.unwrap();
    let result = engine.user_acted().await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    let progress = engine.progress();
    assert!(progress.completed_instructions().is_empty());
    assert_eq!(progress.user_confirmed_instructions(), ["open it"]);
    assert_eq!(progress.completed_target_ids(), ["target"]);
}

#[test]
fn test_user_confirmed_history_is_bounded_and_never_becomes_verified() {
    let mut progress = GuideProgress::default();
    for index in 0..20 {
        progress.record_user_confirmed(&GuideStep::new(format!("step {index}"), Target::VerbalOnly));
    }
    assert!(progress.completed_instructions().is_empty());
    assert_eq!(progress.user_confirmed_instructions().len(), GuideProgress::HISTORY_LIMIT);
    assert_eq!(progress.user_confirmed_instructions().first().map(String::as_str), Some("step 12"));
}

#[tokio::test]
async fn test_capture_failure_blocks_instead_of_pretending_the_step_was_unchanged() {
    let observer =
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]).failure_at_probe(0));
    let planner = QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]);
    let engine = engine(planner, observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    let AdvanceResult::Blocked { reason } = &result else {
        panic!("expected blocked, got {result:?}");
    };
    assert!(reason.contains("couldn’t confirm"));
    assert_eq!(engine.phase(), Phase::WaitingForUser { step_index: 0 });
}

#[tokio::test]
async fn test_postconditionless_click_probes_identity_instead_of_reading_tree() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]));
    let engine =
        engine(QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]), observer.clone());
    start(&engine, "g").await.unwrap();

    let result = engine.accept_click(click()).await;

    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(observer.probe_read_count(), 1);
    assert_eq!(observer.element_read_count(), 0);
    assert_eq!(observer.read_count(), 2);
}

#[tokio::test]
async fn test_probe_failure_blocks_postconditionless_click() {
    let observer =
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]).failure_at_probe(0));
    let engine = engine(QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]), observer);
    start(&engine, "g").await.unwrap();

    let result = engine.accept_click(click()).await;

    let AdvanceResult::Blocked { reason } = &result else {
        panic!("expected blocked, got {result:?}");
    };
    assert!(reason.contains("couldn’t confirm"));
    assert_eq!(engine.phase(), Phase::WaitingForUser { step_index: 0 });
}

#[tokio::test]
async fn test_click_can_advance_on_typed_postcondition_without_visual_change() {
    let initial = snapshot(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial]));
    let planner = QueueGuidePlanner::new(vec![
        GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done")),
    ]);
    let engine = engine(planner, observer);
    start(&engine, "open the file").await.unwrap();

    assert_eq!(engine.accept_click(click()).await, AdvanceResult::ExplanationEnded);
}

#[tokio::test]
async fn test_unrelated_element_change_cannot_satisfy_declared_postcondition() {
    let status = |label: &str| {
        AXElement::new("status", Role::StaticText, Some(label), AXElementFrame::new(10.0, 60.0, 90.0, 20.0), false)
    };
    let initial = snapshot(vec![labeled("target", "Open"), status("Waiting")]);
    let changed = snapshot(vec![labeled("target", "Open"), status("Changed")]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial, changed]));
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::StillWaiting { step_index: 0 });
    assert!(engine.progress().completed_instructions().is_empty());
    assert_eq!(engine.phase(), Phase::WaitingForUser { step_index: 0 });
}

#[tokio::test]
async fn test_unrelated_title_change_cannot_satisfy_declared_postcondition() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let retitled = snapshot_in(vec![labeled("target", "Open")], "com.apple.finder", "Other");
    let observer = Arc::new(StubObserver::snapshots(vec![initial, retitled]));
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), observer);
    start(&engine, "open the file").await.unwrap();

    engine.user_acted().await;
    let progress = engine.progress();
    assert!(progress.completed_instructions().is_empty());
    assert_eq!(progress.user_confirmed_instructions(), ["open it"]);
}

#[tokio::test]
async fn test_different_application_cannot_satisfy_declared_postcondition() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let other_app =
        snapshot_in(vec![labeled("target", "Open"), labeled("done", "Done")], "com.apple.TextEdit", "Desktop");
    let observer = Arc::new(StubObserver::snapshots(vec![initial, other_app]));
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.user_acted().await;
    assert!(matches!(result, AdvanceResult::Blocked { .. }), "expected blocked, got {result:?}");
    assert!(engine.progress().completed_instructions().is_empty());
    assert_eq!(engine.phase(), Phase::WaitingForUser { step_index: 0 });
}

#[tokio::test]
async fn test_declared_postcondition_advances_when_satisfied() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let done = snapshot(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial, done]));
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step.clone()]), observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(engine.progress().completed_instructions(), [step.instruction]);
}

#[tokio::test]
async fn test_signal_between_reads_drives_reverification() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let mid = snapshot(vec![labeled("target", "Open")]);
    let done = snapshot(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial, mid, done]).signals(&[false, true]));
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), observer.clone());
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(observer.read_count(), 4);
    assert_eq!(observer.element_read_count(), 2);
}

#[tokio::test]
async fn test_no_signal_verifies_once_then_waits() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial.clone(), initial]));
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), observer.clone());
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::StillWaiting { step_index: 0 });
    assert_eq!(observer.element_read_count(), 1);
}

#[tokio::test]
async fn test_signal_storm_is_bounded() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial]).signals(&[false, true, true, true, true, true]));
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), observer.clone());
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::StillWaiting { step_index: 0 });
    assert_eq!(observer.element_read_count(), 4);
}

#[tokio::test]
async fn test_stale_verification_cannot_advance_past_stop() {
    let initial = snapshot(vec![labeled("target", "Open")]);
    let done = snapshot(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial, done]).hold_signals());
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), observer.clone());
    start(&engine, "open the file").await.unwrap();

    let (result, ()) = tokio::join!(engine.accept_click(click()), async {
        observer.until_waiting().await;
        engine.stop();
        observer.emit(true);
    });
    assert_eq!(result, AdvanceResult::NotPresenting);
    assert_eq!(engine.phase(), Phase::Idle);
}

struct FallbackObserver {
    first: GuideObservation,
}

impl GuideObserving for FallbackObserver {
    fn observe(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        ready(Ok(self.first.clone()))
    }
}

#[tokio::test]
async fn test_default_observer_fallback_still_verifies() {
    let initial = observation(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let step = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let engine = engine(QueueGuidePlanner::new(vec![step]), Arc::new(FallbackObserver { first: initial }));
    start(&engine, "open the file").await.unwrap();

    assert_eq!(engine.accept_click(click()).await, AdvanceResult::ExplanationEnded);
}

#[tokio::test]
async fn test_verification_blocks_when_process_changes() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(
            vec![labeled("target", "Open"), labeled("done", "Done")],
            "Desktop",
            Some(43),
            Some(7),
            Some(1),
        ),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_blocked_without_progress(&result, &engine);
}

#[tokio::test]
async fn test_verification_blocks_when_window_changes() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(
            vec![labeled("target", "Open"), labeled("done", "Done")],
            "Desktop",
            Some(42),
            Some(8),
            Some(1),
        ),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.user_acted().await;
    assert_blocked_without_progress(&result, &engine);
}

#[tokio::test]
async fn test_predicted_window_change_advances() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(vec![labeled("done", "Done")], "Preferences", Some(42), Some(8), Some(1)),
        true,
    );
    start(&engine, "open preferences").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(engine.progress().completed_instructions(), ["open it"]);
}

#[tokio::test]
async fn test_opens_window_does_not_excuse_process_change() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(
            vec![labeled("target", "Open"), labeled("done", "Done")],
            "Desktop",
            Some(43),
            Some(8),
            Some(1),
        ),
        true,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_blocked_without_progress(&result, &engine);
}

#[tokio::test]
async fn test_opens_window_still_requires_window_identity() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(vec![labeled("done", "Done")], "Desktop", Some(42), None, Some(1)),
        true,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_blocked_without_progress(&result, &engine);
}

#[tokio::test]
async fn test_planned_steps_advance_without_replanning() {
    let step_a = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let step_b = GuideStep::new("confirm", Target::ax("done"));
    let before = observation(vec![labeled("target", "Open")]);
    let after = observation(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let observer = Arc::new(StubObserver::new(vec![before, after.clone(), after]));
    let planner = CountingPlanner::new(vec![step_a, step_b], Vec::new());
    let engine = engine(planner.clone(), observer);

    start(&engine, "open the file").await.unwrap();
    assert_eq!(planner.next_step_calls(), 0);
    assert_eq!(planner.visible_path_calls(), 1);

    let result = engine.accept_click(click()).await;
    let (step, _) = advanced(&result);
    assert_eq!(step.instruction, "confirm");
    assert_eq!(planner.next_step_calls(), 0);
}

#[tokio::test]
async fn test_deviation_from_the_plan_triggers_one_replan() {
    let step_a = GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done"));
    let step_b = GuideStep::new("confirm", Target::ax("gone"));
    let before = observation(vec![labeled("target", "Open")]);
    let after = observation(vec![labeled("done", "Done")]);
    let observer = Arc::new(StubObserver::new(vec![before, after.clone(), after]));
    let planner = CountingPlanner::new(
        vec![step_a, step_b],
        vec![GuideDecision::Step(GuideStep::new("replanned", Target::ax("done")))],
    );
    let engine = engine(planner.clone(), observer);

    start(&engine, "open the file").await.unwrap();
    let result = engine.accept_click(click()).await;
    let (step, _) = advanced(&result);
    assert_eq!(step.instruction, "replanned");
    assert_eq!(planner.next_step_calls(), 1);
}

#[tokio::test]
async fn test_a_replan_after_a_deviation_sees_a_screenshot() {
    fn read(elements: Vec<AXElement>, shot: Option<Vec<u8>>) -> GuideObservation {
        let observation = GuideObservation::new(snapshot(elements)).identified(Some(42), Some(7), Some(1));
        match shot {
            Some(data) => observation.with_screenshot(data, "image/jpeg"),
            None => observation,
        }
    }
    let open = labeled("target", "Open");
    let done = labeled("done", "Done");
    let observer = Arc::new(StubObserver::new(vec![
        read(vec![open], Some(vec![1])),
        read(vec![done.clone()], None),
        read(vec![done], Some(vec![2])),
    ]));
    let planner = Arc::new(ScreenshotRecordingPlanner {
        path: vec![
            GuideStep::new("open it", Target::ax("target")).with_postcondition(Postcondition::exists("done")),
            GuideStep::new("confirm", Target::ax("target")),
        ],
        next: GuideStep::new("replanned", Target::ax("done")),
        screenshots: Mutex::new(Vec::new()),
    });
    let engine = engine(planner.clone(), observer);
    start(&engine, "g").await.unwrap();

    let result = engine.accept_click(click()).await;
    let (step, _) = advanced(&result);
    assert_eq!(step.instruction, "replanned");
    assert_eq!(*planner.screenshots.lock().unwrap(), vec![Some(vec![2u8])]);
}

#[tokio::test]
async fn test_skip_discards_the_seeded_plan() {
    let step_a = GuideStep::new("open it", Target::ax("target"));
    let step_b = GuideStep::new("confirm", Target::ax("done"));
    let snap = observation(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let observer = Arc::new(StubObserver::new(vec![snap.clone(), snap]));
    let planner = CountingPlanner::new(vec![step_a, step_b], vec![explanation_only()]);
    let engine = engine(planner.clone(), observer);

    start(&engine, "open the file").await.unwrap();
    engine.skip().await;
    assert_eq!(planner.next_step_calls(), 1);
}

#[tokio::test]
async fn test_skip_still_blocks_across_changed_window_for_opens_window_step() {
    let other_window = observation_with(vec![labeled("a", "A")], "Desktop", Some(42), Some(8), Some(1));
    let observer = Arc::new(StubObserver::new(vec![observation(vec![labeled("target", "Open")]), other_window]));
    let planner = QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target")).with_opens_window(true)]);
    let engine = engine(planner, observer);
    start(&engine, "open the file").await.unwrap();

    let result = engine.skip().await;
    assert!(matches!(result, AdvanceResult::Blocked { .. }), "expected blocked, got {result:?}");
}

#[tokio::test]
async fn test_verification_tolerates_generation_bump_on_same_window() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(
            vec![labeled("target", "Open"), labeled("done", "Done")],
            "Desktop",
            Some(42),
            Some(7),
            Some(2),
        ),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    assert_eq!(engine.accept_click(click()).await, AdvanceResult::ExplanationEnded);
}

#[tokio::test]
async fn test_verification_blocks_when_respawned_driver_reports_different_window() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(
            vec![labeled("target", "Open"), labeled("done", "Done")],
            "Desktop",
            Some(42),
            Some(99),
            Some(2),
        ),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_blocked_without_progress(&result, &engine);
}

#[tokio::test]
async fn test_verification_blocks_when_identity_metadata_is_lost() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(vec![labeled("target", "Open"), labeled("done", "Done")], "Desktop", None, None, None),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_blocked_without_progress(&result, &engine);
}

#[tokio::test]
async fn test_verification_blocks_when_baseline_identity_is_unavailable() {
    let engine = postcondition_engine(
        observation_with(vec![labeled("target", "Open")], "Desktop", None, None, None),
        observation_with(vec![labeled("target", "Open"), labeled("done", "Done")], "Desktop", None, None, None),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.user_acted().await;
    assert_blocked_without_progress(&result, &engine);
}

#[tokio::test]
async fn test_matching_identity_with_satisfied_postcondition_advances() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation(vec![labeled("target", "Open"), labeled("done", "Done")]),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(engine.progress().completed_instructions(), ["open it"]);
}

fn presented_target(engine: &GuideEngine) -> Option<AXElement> {
    engine.current_presentation().and_then(|p| p.target)
}

#[tokio::test]
async fn test_refresh_rejects_changed_window_identity() {
    let initial = observation(vec![labeled("target", "Open")]);
    let other_window = observation_with(
        vec![AXElement::new("target", Role::Button, Some("Open"), AXElementFrame::new(200.0, 20.0, 90.0, 30.0), true)],
        "Desktop",
        Some(42),
        Some(8),
        Some(1),
    );
    let observer = Arc::new(StubObserver::new(vec![initial, other_window]));
    let engine = engine(QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]), observer);
    start(&engine, "open the file").await.unwrap();

    let error = planner_error(engine.refresh_presentation(false).await);
    assert!(matches!(error, GuidePlannerError::Blocked(_)), "expected blocked, got {error:?}");

    let target = presented_target(&engine).unwrap();
    assert_eq!(target.stable_id, "target");
    assert_eq!(target.frame.x, 10.0);
}

#[tokio::test]
async fn test_skip_blocks_across_changed_identity() {
    let initial = observation(vec![labeled("a", "A")]);
    let other_window =
        observation_with(vec![labeled("a", "A"), labeled("b", "B")], "Desktop", Some(42), Some(8), Some(1));
    let observer = Arc::new(StubObserver::new(vec![initial, other_window]));
    let planner = QueueGuidePlanner::new(vec![
        GuideStep::new("first", Target::ax("a")),
        GuideStep::new("second", Target::ax("b")),
    ]);
    let engine = engine(planner, observer);
    start(&engine, "g").await.unwrap();

    let result = engine.skip().await;
    assert!(matches!(result, AdvanceResult::Blocked { .. }), "expected blocked, got {result:?}");
    assert_eq!(engine.progress().presented_count(), 1, "no new step may be presented after a blocked skip");
}

#[tokio::test]
async fn test_refresh_rejects_missing_target_and_keeps_original_presentation() {
    let initial = observation(vec![labeled("target", "Open")]);
    let missing_target = observation(vec![labeled("other", "Other")]);
    let observer = Arc::new(StubObserver::new(vec![initial, missing_target]));
    let engine = engine(QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]), observer);
    start(&engine, "open the file").await.unwrap();

    let error = planner_error(engine.refresh_presentation(false).await);
    assert!(matches!(error, GuidePlannerError::InvalidTarget(_)), "expected invalidTarget, got {error:?}");

    let target = presented_target(&engine).unwrap();
    assert_eq!(target.stable_id, "target");
    assert_eq!(target.frame.x, 10.0);
}

#[tokio::test]
async fn test_invented_element_id_is_rejected_at_start() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![button("real", None)])]));
    let planner = QueueGuidePlanner::new(vec![GuideStep::new("ghost", Target::ax("invented"))]);
    let engine = engine(planner, observer);

    match planner_error(start(&engine, "g").await) {
        GuidePlannerError::InvalidTarget(detail) => assert!(detail.contains("invented")),
        other => panic!("expected invalidTarget, got {other:?}"),
    }
}

#[tokio::test]
async fn test_invented_target_on_replan_blocks_honestly() {
    let first = snapshot(vec![labeled("a", "A")]);
    let changed = snapshot(vec![labeled("b", "B")]);
    let observer = Arc::new(StubObserver::snapshots(vec![first, changed]));
    let planner = CountingPlanner::new(
        vec![
            GuideStep::new("click a", Target::ax("a")).with_postcondition(Postcondition::absent("a")),
            GuideStep::new("stale", Target::ax("a")),
        ],
        vec![GuideDecision::Step(GuideStep::new("ghost", Target::ax("invented")))],
    );
    let engine = engine(planner.clone(), observer);
    start(&engine, "g").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert!(matches!(result, AdvanceResult::Blocked { .. }), "expected blocked, got {result:?}");
    assert_eq!(planner.next_step_calls(), 1);
}

#[tokio::test]
async fn test_out_of_window_point_is_rejected() {
    let observation = GuideObservation::new(snapshot(vec![button("a", None)]))
        .with_window_bounds(AXElementFrame::new(0.0, 0.0, 400.0, 300.0));
    let observer = Arc::new(StubObserver::new(vec![observation]));
    let planner =
        QueueGuidePlanner::new(vec![GuideStep::new("outside", Target::ScreenPoint(Point::new(500.0, 500.0)))]);
    let engine = engine(planner, observer);

    let error = planner_error(start(&engine, "g").await);
    assert!(matches!(error, GuidePlannerError::InvalidTarget(_)), "expected invalidTarget, got {error:?}");
}

#[tokio::test]
async fn test_start_rejects_unavailable_selected_step() {
    let selected = observation(vec![button("a", None)]);
    let steps = [GuideStep::new("one", Target::ax("a")).with_postcondition(Postcondition::absent("a"))];
    let engine = engine(QueueGuidePlanner::new(Vec::new()), Arc::new(StubObserver::new(vec![selected.clone()])));

    let result = engine.start_at("g", selected, &steps, 5, None, GuideContext::empty());
    assert!(
        matches!(result, Err(GuidePlannerError::MalformedResponse(_))),
        "expected malformedResponse, got {result:?}"
    );
}

#[tokio::test]
async fn test_protected_window_refuses_to_guide() {
    let protected = snapshot_in(vec![button("unlock", None)], "com.agilebits.onepassword-osx", "Vault");
    let observer = Arc::new(StubObserver::snapshots(vec![protected]));
    let planner = QueueGuidePlanner::new(vec![GuideStep::new("never", Target::ax("unlock"))]);
    let engine = engine(planner, observer);

    let error = planner_error(start(&engine, "unlock it").await);
    assert_eq!(error, GuidePlannerError::ProtectedWindow);
}

async fn fallback_decision(goal: &str, observation: &GuideObservation, progress: &GuideProgress) -> GuideDecision {
    AXGuidePlanner.next_step(goal, observation, progress, &GuideContext::empty()).await.unwrap()
}

#[tokio::test]
async fn test_fallback_planner_names_a_matching_control() {
    let observation =
        GuideObservation::new(snapshot(vec![labeled("b1", "Share"), labeled("b2", "Tags"), labeled("b3", "Preview")]));
    let decision = fallback_decision("tag a file", &observation, &GuideProgress::default()).await;
    let GuideDecision::Step(step) = decision else {
        panic!("expected step, got {decision:?}");
    };
    assert!(step.instruction.contains("Tags"));
}

#[tokio::test]
async fn test_fallback_planner_admits_it_cannot_derive_an_unmatched_goal() {
    let observation = GuideObservation::new(snapshot(vec![labeled("b1", "Share")]));
    let decision = fallback_decision("compose a symphony", &observation, &GuideProgress::default()).await;
    let GuideDecision::Step(step) = decision else {
        panic!("expected step, got {decision:?}");
    };
    assert!(step.target.is_verbal());
    assert!(step.wait_for_user_action);
    assert!(step.instruction.contains("compose a symphony"));
}

#[tokio::test]
async fn test_fallback_planner_points_at_top_control_for_generic_walkthrough() {
    let observation = GuideObservation::new(snapshot(vec![labeled("b1", "Share")]));
    let decision = fallback_decision("walk me through this window", &observation, &GuideProgress::default()).await;
    let GuideDecision::Step(step) = decision else {
        panic!("expected step, got {decision:?}");
    };
    assert!(!step.target.is_verbal());
}

#[tokio::test]
async fn test_fallback_planner_never_repeats_a_completed_target() {
    let observation = GuideObservation::new(snapshot(vec![labeled("b1", "Tags"), labeled("b2", "Tag Editor")]));
    let mut progress = GuideProgress::default();
    progress.record_completed(&GuideStep::new("x", Target::ax("b1")));

    let decision = fallback_decision("tag a file", &observation, &progress).await;
    let GuideDecision::Step(GuideStep { target: Target::AxElement { stable_id }, .. }) = decision else {
        panic!("expected the second tag control");
    };
    assert_eq!(stable_id, "b2");
}

#[tokio::test]
async fn test_fallback_planner_blocks_when_nothing_matches_anymore() {
    let observation = GuideObservation::new(snapshot(vec![labeled("b1", "Unrelated")]));
    let mut progress = GuideProgress::default();
    progress.record_presented();
    progress.record_completed(&GuideStep::new("x", Target::ax("b0")));

    let decision = fallback_decision("compose a symphony", &observation, &progress).await;
    let GuideDecision::Blocked { reason } = decision else {
        panic!("expected blocked, got {decision:?}");
    };
    assert!(reason.contains("couldn’t find the control"));
}

#[tokio::test]
async fn test_start_throws_explanation_ended_for_unverified_completion() {
    let engine = engine(
        DecisionQueuePlanner::new(vec![explanation_only()]),
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![button("a", None)])])),
    );

    assert_eq!(planner_error(start(&engine, "g").await), GuidePlannerError::ExplanationEnded);
    assert_eq!(engine.phase(), Phase::Idle);
}

#[tokio::test]
async fn test_explanation_ended_after_last_step_is_not_verified_finish() {
    let first = snapshot(vec![labeled("a", "A")]);
    let changed = snapshot(vec![labeled("b", "B")]);
    let engine = engine(
        DecisionQueuePlanner::new(vec![GuideDecision::Step(
            GuideStep::new("one", Target::ax("a")).with_postcondition(Postcondition::absent("a")),
        )]),
        Arc::new(StubObserver::snapshots(vec![first, changed])),
    );
    start(&engine, "g").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(result, AdvanceResult::ExplanationEnded);
    assert_eq!(engine.progress().completed_instructions(), ["one"]);
}

#[tokio::test]
async fn test_observed_goal_completion_requires_matching_app_owned_criterion() {
    let satisfied = observation(vec![labeled("done", "Done")]);
    let decision =
        GuideDecision::Complete { evidence: GuideCompletionEvidence::ObservedGoal(Postcondition::exists("done")) };
    let owned = GuideContext { goal_postcondition: Some(Postcondition::exists("done")), ..GuideContext::default() };

    let accepted =
        engine(DecisionQueuePlanner::new(vec![decision.clone()]), Arc::new(StubObserver::new(vec![satisfied.clone()])));
    let first = accepted.start("g", None, owned.clone()).await.unwrap();
    assert!(first.is_none());
    assert_eq!(accepted.phase(), Phase::Finished);

    let unowned =
        engine(DecisionQueuePlanner::new(vec![decision.clone()]), Arc::new(StubObserver::new(vec![satisfied])));
    let error = planner_error(unowned.start("g", None, GuideContext::empty()).await);
    assert!(matches!(error, GuidePlannerError::Blocked(_)), "expected blocked, got {error:?}");

    let unmet = engine(
        DecisionQueuePlanner::new(vec![decision]),
        Arc::new(StubObserver::new(vec![observation(vec![labeled("a", "A")])])),
    );
    let error = planner_error(unmet.start("g", None, owned).await);
    assert!(matches!(error, GuidePlannerError::Blocked(_)), "expected blocked, got {error:?}");
}

#[tokio::test]
async fn test_needs_input_from_start_throws_typed_error() {
    let engine = engine(
        DecisionQueuePlanner::new(vec![GuideDecision::NeedsInput {
            prompt: "Which file?".into(),
            choices: vec!["a.txt".into(), "b.txt".into()],
        }]),
        Arc::new(StubObserver::snapshots(vec![snapshot(vec![button("a", None)])])),
    );

    match planner_error(start(&engine, "g").await) {
        GuidePlannerError::NeedsInput { prompt, choices } => {
            assert_eq!(prompt, "Which file?");
            assert_eq!(choices, ["a.txt", "b.txt"]);
        }
        other => panic!("expected needsInput, got {other:?}"),
    }
}

#[tokio::test]
async fn test_needs_input_during_advance_returns_typed_result() {
    let first = snapshot(vec![labeled("a", "A")]);
    let changed = snapshot(vec![labeled("b", "B")]);
    let engine = engine(
        DecisionQueuePlanner::new(vec![
            GuideDecision::Step(GuideStep::new("one", Target::ax("a")).with_postcondition(Postcondition::absent("a"))),
            GuideDecision::NeedsInput { prompt: "Which file?".into(), choices: vec!["a.txt".into(), "b.txt".into()] },
        ]),
        Arc::new(StubObserver::snapshots(vec![first, changed])),
    );
    start(&engine, "g").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_eq!(
        result,
        AdvanceResult::NeedsInput { prompt: "Which file?".into(), choices: vec!["a.txt".into(), "b.txt".into()] }
    );
    assert_eq!(engine.phase(), Phase::WaitingForUser { step_index: 0 });
}

#[tokio::test]
async fn test_visible_path_only_paints_grounded_controls() {
    let observation = GuideObservation::new(snapshot(vec![labeled("b1", "Tags"), labeled("b2", "Share")]));
    let steps = AXGuidePlanner.visible_path("tag a file", &observation, &GuideContext::empty()).await.unwrap();
    assert!(!steps.is_empty());
    for step in &steps {
        let Target::AxElement { stable_id } = &step.target else {
            panic!("visible path must only contain grounded targets");
        };
        assert!(observation.snapshot.element(stable_id).is_some());
    }
}

#[tokio::test]
async fn test_skip_replans_from_a_fresh_observation() {
    let first = snapshot(vec![labeled("a", "A")]);
    let later = snapshot(vec![labeled("a", "A"), labeled("b", "B")]);
    let observer = Arc::new(StubObserver::snapshots(vec![first, later]));
    let planner = ObservationPlanner::new(|observation, progress| {
        if progress.presented_count() == 0 {
            return Some(GuideStep::new("first", Target::ax("a")));
        }
        observation.snapshot.element("b").map(|_| GuideStep::new("second", Target::ax("b")))
    });
    let engine = engine(planner, observer);
    start(&engine, "g").await.unwrap();

    let result = engine.skip().await;
    let (step, index) = advanced(&result);
    assert_eq!(step.instruction, "second");
    assert_eq!(index, 1);
}

#[tokio::test]
async fn test_maximum_steps_bounds_the_whole_session() {
    let first = snapshot(vec![labeled("a", "A")]);
    let changed = snapshot(vec![labeled("b", "B")]);
    let observer = Arc::new(StubObserver::snapshots(vec![first, changed]));
    let planner = ObservationPlanner::new(|observation, _| {
        if observation.snapshot.element("a").is_some() {
            return Some(GuideStep::new("one", Target::ax("a")).with_postcondition(Postcondition::absent("a")));
        }
        Some(GuideStep::new("again", Target::ax("b")))
    });
    let engine = engine(planner, observer);
    engine.start("g", Some(1), GuideContext::empty()).await.unwrap();

    let result = engine.accept_click(click()).await;
    let AdvanceResult::Blocked { reason } = &result else {
        panic!("expected blocked, got {result:?}");
    };
    assert!(reason.contains("step limit"));
}

#[tokio::test]
async fn test_timeout_repoints_only_once() {
    let initial = snapshot(vec![button("target", None)]);
    let repointed = snapshot(vec![AXElement::new(
        "target",
        Role::Button,
        Some("Moved"),
        AXElementFrame::new(200.0, 20.0, 90.0, 30.0),
        true,
    )]);
    let observer = Arc::new(StubObserver::snapshots(vec![initial.clone(), repointed, initial]));
    let engine =
        engine(QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]), observer.clone());
    start(&engine, "open the file").await.unwrap();

    let first = engine.refresh_presentation(false).await.unwrap();
    let second = engine.refresh_presentation(false).await.unwrap();

    assert_eq!(first.and_then(|p| p.target).map(|t| t.frame.x), Some(200.0));
    assert_eq!(second.and_then(|p| p.target).map(|t| t.frame.x), Some(200.0));
    assert_eq!(observer.read_count(), 2);
}

#[tokio::test]
async fn test_repoint_capture_failure_throws_and_consumes_the_single_retry() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![button("target", None)])]).failure_at_read(1));
    let engine =
        engine(QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]), observer.clone());
    start(&engine, "open the file").await.unwrap();

    match engine.refresh_presentation(false).await {
        Err(GuideError::Other(error)) if error.is::<CaptureUnavailable>() => {}
        other => panic!("unexpected error: {other:?}"),
    }

    let fallback = engine.refresh_presentation(false).await.unwrap();
    assert_eq!(fallback.and_then(|p| p.target).map(|t| t.stable_id).as_deref(), Some("target"));
    assert_eq!(observer.read_count(), 2);
}

#[tokio::test]
async fn test_current_presentation_carries_the_live_target() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]));
    let engine = engine(QueueGuidePlanner::new(vec![GuideStep::new("open it", Target::ax("target"))]), observer);
    start(&engine, "open the file").await.unwrap();

    let presentation = engine.current_presentation().unwrap();
    assert_eq!(presentation.target.map(|t| t.stable_id).as_deref(), Some("target"));
    assert_eq!(presentation.step.instruction, "open it");
}

#[test]
fn test_progress_history_is_bounded() {
    let mut progress = GuideProgress::default();
    for index in 0..20 {
        progress.record_completed(&GuideStep::new(format!("step {index}"), Target::ax(format!("t{index}"))));
    }
    assert_eq!(progress.completed_instructions().len(), GuideProgress::HISTORY_LIMIT);
    assert_eq!(progress.completed_target_ids().len(), GuideProgress::HISTORY_LIMIT);
    assert_eq!(progress.completed_instructions().first().map(String::as_str), Some("step 12"));
}

#[tokio::test]
async fn test_needs_input_during_start_pauses_and_resume_feeds_answer() {
    let planner = DecisionQueuePlanner::new(vec![
        GuideDecision::NeedsInput { prompt: "Which account?".into(), choices: vec!["Work".into(), "Personal".into()] },
        GuideDecision::Step(GuideStep::new("click Save", Target::ax("target"))),
    ]);
    let engine =
        engine(planner.clone(), Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Save")])])));

    match planner_error(start(&engine, "save the file").await) {
        GuidePlannerError::NeedsInput { prompt, choices } => {
            assert_eq!(prompt, "Which account?");
            assert_eq!(choices, ["Work", "Personal"]);
        }
        other => panic!("expected needsInput, got {other:?}"),
    }

    let result = engine.resume_with_answer("Work").await;
    let (step, _) = advanced(&result);
    assert_eq!(step.instruction, "click Save");
    let contexts = planner.contexts();
    assert_eq!(contexts[0].input_answer, None);
    assert_eq!(contexts[1].input_answer.as_deref(), Some("Work"));
}

#[tokio::test]
async fn test_consumed_answer_does_not_leak_into_unrelated_question() {
    let yes_no = || vec!["Yes".to_string(), "No".to_string()];
    let planner = DecisionQueuePlanner::new(vec![
        GuideDecision::Step(GuideStep::new("open it", Target::ax("target"))),
        GuideDecision::NeedsInput { prompt: "Keep going?".into(), choices: yes_no() },
        GuideDecision::Step(GuideStep::new("click Done", Target::ax("done"))),
        GuideDecision::NeedsInput { prompt: "Really?".into(), choices: yes_no() },
    ]);
    let initial = snapshot(vec![labeled("target", "Open"), labeled("done", "Done")]);
    let engine = engine(planner.clone(), Arc::new(StubObserver::snapshots(vec![initial])));
    start(&engine, "open the file").await.unwrap();

    let question = engine.skip().await;
    let AdvanceResult::NeedsInput { prompt, choices } = &question else {
        panic!("expected needsInput, got {question:?}");
    };
    assert_eq!(prompt, "Keep going?");
    assert_eq!(choices, &yes_no());

    let advanced_result = engine.resume_with_answer("Yes").await;
    assert!(matches!(advanced_result, AdvanceResult::Advanced { .. }), "expected advance, got {advanced_result:?}");
    assert_eq!(planner.contexts()[2].input_answer.as_deref(), Some("Yes"));

    let unrelated = engine.skip().await;
    let AdvanceResult::NeedsInput { prompt: second_prompt, .. } = &unrelated else {
        panic!("expected the unrelated question, got {unrelated:?}");
    };
    assert_eq!(second_prompt, "Really?");
    assert_eq!(planner.contexts()[3].input_answer, None, "consumed answer must not leak into a new question");
}

#[tokio::test]
async fn test_resume_without_session_does_nothing() {
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![button("target", None)])]));
    let engine = engine(DecisionQueuePlanner::new(Vec::new()), observer.clone());
    assert_eq!(engine.resume_with_answer("Yes").await, AdvanceResult::NotPresenting);
    assert_eq!(observer.read_count(), 0);
}

#[tokio::test]
async fn test_resume_while_presenting_does_nothing() {
    let planner = DecisionQueuePlanner::new(vec![GuideDecision::Step(GuideStep::new("open it", Target::ax("target")))]);
    let observer = Arc::new(StubObserver::snapshots(vec![snapshot(vec![labeled("target", "Open")])]));
    let engine = engine(planner, observer.clone());
    start(&engine, "open the file").await.unwrap();

    assert_eq!(engine.resume_with_answer("Yes").await, AdvanceResult::NotPresenting);
    assert_eq!(observer.read_count(), 1);
}

#[tokio::test]
async fn test_back_re_presents_previous_step() {
    let before = snapshot(vec![labeled("a", "First")]);
    let after = snapshot(vec![labeled("a", "First"), labeled("b", "Second")]);
    let observer = Arc::new(StubObserver::snapshots(vec![before, after]));
    let step_a = GuideStep::new("do first", Target::ax("a")).with_postcondition(Postcondition::exists("b"));
    let step_b = GuideStep::new("do second", Target::ax("b"));
    let engine = engine(CountingPlanner::new(vec![step_a, step_b], Vec::new()), observer);

    start(&engine, "two steps").await.unwrap();
    assert!(!engine.can_go_back());
    assert_eq!(engine.back().await, AdvanceResult::NotPresenting);

    engine.accept_click(click()).await;
    assert!(engine.can_go_back());
    assert_eq!(engine.progress().presented_count(), 2);

    let result = engine.back().await;
    let AdvanceResult::WentBack { to_step, step_index } = &result else {
        panic!("expected wentBack, got {result:?}");
    };
    assert_eq!(to_step.instruction, "do first");
    assert_eq!(*step_index, 0);
    assert_eq!(engine.phase(), Phase::Presenting { step_index: 0 });
    assert_eq!(engine.progress().presented_count(), 1);
    assert!(!engine.can_go_back());
}

#[tokio::test]
async fn test_back_to_vanished_target_blocks_without_losing_current_step() {
    let before = snapshot(vec![labeled("a", "First")]);
    let after = snapshot(vec![labeled("a", "First"), labeled("b", "Second")]);
    let gone = snapshot(vec![labeled("b", "Second")]);
    let observer = Arc::new(StubObserver::snapshots(vec![before, after, gone]));
    let step_a = GuideStep::new("do first", Target::ax("a")).with_postcondition(Postcondition::exists("b"));
    let step_b = GuideStep::new("do second", Target::ax("b"));
    let engine = engine(CountingPlanner::new(vec![step_a, step_b], Vec::new()), observer);

    start(&engine, "two steps").await.unwrap();
    engine.accept_click(click()).await;

    let result = engine.back().await;
    assert!(matches!(result, AdvanceResult::Blocked { .. }), "expected blocked, got {result:?}");
    assert_eq!(engine.phase(), Phase::WaitingForUser { step_index: 1 });
    assert_eq!(engine.progress().presented_count(), 2);
    assert!(engine.can_go_back());
}

#[tokio::test]
async fn verification_read_of_a_window_that_turned_protected_blocks() {
    let engine = postcondition_engine(
        observation(vec![labeled("target", "Open")]),
        observation_with(
            vec![labeled("target", "Open"), labeled("done", "Done")],
            "Enter your password",
            Some(42),
            Some(7),
            Some(1),
        ),
        false,
    );
    start(&engine, "open the file").await.unwrap();

    let result = engine.accept_click(click()).await;
    assert_blocked_without_progress(&result, &engine);
}

#[test]
fn default_click_tolerance_accepts_a_near_miss_of_eight_points() {
    let element = AXElement::new("t", Role::Button, Some("T"), AXElementFrame::new(100.0, 100.0, 40.0, 40.0), true);
    let target = Target::ax("t");
    let matcher = ClickAdvanceMatcher::default();
    let hit = ClickOutcome::Hit { stable_id: "t".into() };
    assert_eq!(matcher.outcome(Point::new(146.0, 120.0), Some(&target), std::slice::from_ref(&element)), hit);
    assert_eq!(matcher.outcome(Point::new(120.0, 94.0), Some(&target), std::slice::from_ref(&element)), hit);
    assert_eq!(
        matcher.outcome(Point::new(149.0, 120.0), Some(&target), std::slice::from_ref(&element)),
        ClickOutcome::Miss
    );
}

#[test]
fn a_thin_control_gets_the_minimum_hit_side_on_its_short_axis() {
    let element = AXElement::new("t", Role::Button, Some("T"), AXElementFrame::new(100.0, 100.0, 30.0, 4.0), true);
    let target = Target::ax("t");
    let matcher = ClickAdvanceMatcher::default();
    assert_eq!(
        matcher.outcome(Point::new(115.0, 113.0), Some(&target), std::slice::from_ref(&element)),
        ClickOutcome::Hit { stable_id: "t".into() }
    );
    assert_eq!(
        matcher.outcome(Point::new(95.0, 102.0), Some(&target), std::slice::from_ref(&element)),
        ClickOutcome::Miss
    );
}

#[test]
fn a_value_change_on_the_clicked_control_counts_as_a_change() {
    let step = GuideStep::new("toggle", Target::ax("t"));
    let control = |value: &str| {
        let mut element = labeled("t", "Wi-Fi");
        element.value = Some(value.into());
        element
    };
    let before = snapshot(vec![control("0")]);
    let after = snapshot(vec![control("1")]);
    assert!(GuideEngine::clicked_control_changed(&step, &before, &after));
    assert!(!GuideEngine::clicked_control_changed(&step, &before, &before));
}
