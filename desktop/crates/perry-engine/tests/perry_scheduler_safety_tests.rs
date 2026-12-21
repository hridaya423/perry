mod home_support;
#[path = "agent_support/recording_tool.rs"]
mod recording_tool;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use futures::stream::StreamExt;
use home_support::{FixtureProvider, TempDir, main_actor, poll_until, source, store};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelRequest, ModelStopReason, ProviderId, ToolCall,
};
use perry_brain::perrys::perry_store::{Calendar, Perry, PerryStore, RoutineSchedule, ScheduleKind};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_core::TrustTier;
use perry_core::date::Date;
use perry_engine::agent::approval::Approver;
use perry_engine::agent::coordinator::AgentCoordinator;
use perry_engine::home::scheduler::PerrySchedulerController;
use perry_platform::testing::session_monitor::ScriptedSessionMonitor;
use recording_tool::RecordingTool;
use tokio::sync::Notify;

const JAN_1_2026: f64 = 1_767_225_600.0;
const HOUR: f64 = 3_600.0;
const DAY: f64 = 86_400.0;

struct GatedProvider {
    gate: Arc<Notify>,
    calls: AtomicUsize,
}

impl GatedProvider {
    fn new() -> Arc<Self> {
        Arc::new(Self { gate: Arc::new(Notify::new()), calls: AtomicUsize::new(0) })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ModelProvider for GatedProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("fixture.gated")
    }
    fn display_name(&self) -> String {
        "Gated".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING | ModelCapabilities::TOOLS
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let gate = self.gate.clone();
        Box::pin(futures::stream::once(async move { gate.notified().await }).flat_map(|()| {
            futures::stream::iter([
                Ok(ModelEvent::TextDelta("Done.".into())),
                Ok(ModelEvent::Done(ModelStopReason::EndTurn)),
            ])
        }))
    }
    async fn warm(&self) {}
}

struct ToolCallingProvider {
    calls: AtomicUsize,
}

#[async_trait]
impl ModelProvider for ToolCallingProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("fixture.tool-calling")
    }
    fn display_name(&self) -> String {
        "Tool calling".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING | ModelCapabilities::TOOLS
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        let events = if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            vec![
                Ok(ModelEvent::ToolCall(ToolCall::new("call-1", "fixture.write", JsonValue::empty_object()))),
                Ok(ModelEvent::Done(ModelStopReason::ToolUse)),
            ]
        } else {
            vec![Ok(ModelEvent::TextDelta("Done.".into())), Ok(ModelEvent::Done(ModelStopReason::EndTurn))]
        };
        Box::pin(futures::stream::iter(events))
    }
    async fn warm(&self) {}
}

struct Fixture {
    directory: TempDir,
    perrys: Arc<PerryStore>,
    clock: Rc<Cell<f64>>,
}

impl Fixture {
    fn new() -> Self {
        let directory = TempDir::new();
        let perrys = Arc::new(PerryStore::new(directory.path().join("perrys")));
        Self { directory, perrys, clock: Rc::new(Cell::new(JAN_1_2026)) }
    }

    fn coordinator(&self, provider: Arc<dyn ModelProvider>) -> AgentCoordinator {
        home_support::coordinator(source(provider), &store(&self.directory.path().join("threads")))
    }

    fn scheduler(&self, coordinator: AgentCoordinator, calendar: Calendar) -> PerrySchedulerController {
        let clock = self.clock.clone();
        let scheduler = PerrySchedulerController::new(
            self.perrys.clone(),
            coordinator,
            Rc::new(|| false),
            Arc::new(ScriptedSessionMonitor::default()),
            Rc::new(move || Date::from_unix(clock.get())),
            calendar,
        );
        scheduler.start();
        scheduler
    }

    async fn tick_at(&self, scheduler: &PerrySchedulerController, unix: f64) {
        self.clock.set(unix);
        scheduler.tick(Date::from_unix(unix), true, true).await;
        scheduler.join_all().await;
    }

    fn helper(&self, kind: ScheduleKind) -> Perry {
        self.perrys.create("tidy the fixture", None, None, Some(RoutineSchedule::new(kind))).unwrap()
    }

    fn schedule(&self, perry: &Perry) -> Option<RoutineSchedule> {
        self.perrys.list().into_iter().find(|candidate| candidate.id == perry.id).and_then(|perry| perry.schedule)
    }
}

fn nine_am() -> ScheduleKind {
    ScheduleKind::Daily { hour: 9, minute: 0 }
}

#[test]
fn test_daily_helper_runs_once_per_due_time_across_a_day_boundary() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = FixtureProvider::new("Done.");
        let scheduler = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        fixture.helper(nine_am());

        fixture.tick_at(&scheduler, JAN_1_2026 + 8.0 * HOUR + 59.0 * 60.0).await;
        assert_eq!(provider.requests().len(), 0);
        for minute in [0.5, 1.0, 5.0, 60.0, 14.0 * 60.0 + 59.0] {
            fixture.tick_at(&scheduler, JAN_1_2026 + 9.0 * HOUR + minute * 60.0).await;
        }
        assert_eq!(provider.requests().len(), 1);
        fixture.tick_at(&scheduler, JAN_1_2026 + DAY + 30.0).await;
        fixture.tick_at(&scheduler, JAN_1_2026 + DAY + 8.0 * HOUR + 59.0 * 60.0).await;
        assert_eq!(provider.requests().len(), 1);
        fixture.tick_at(&scheduler, JAN_1_2026 + DAY + 9.0 * HOUR + 10.0).await;
        fixture.tick_at(&scheduler, JAN_1_2026 + DAY + 9.0 * HOUR + 70.0).await;
        assert_eq!(provider.requests().len(), 2);
        scheduler.stop();
    });
}

#[test]
fn test_daily_helper_runs_once_a_day_when_the_zone_offset_changes() {
    main_actor(async {
        for (before, after) in [(HOUR as i32, 0), (0, HOUR as i32)] {
            let fixture = Fixture::new();
            let provider = FixtureProvider::new("Done.");
            fixture.helper(nine_am());
            let summer = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(before));
            summer.join_all().await;
            let first = JAN_1_2026 + 9.0 * HOUR - f64::from(before) + 30.0;
            fixture.tick_at(&summer, first).await;
            fixture.tick_at(&summer, first + 60.0).await;
            assert_eq!(provider.requests().len(), 1);
            summer.stop();

            let winter = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(after));
            winter.join_all().await;
            let next = JAN_1_2026 + DAY + 9.0 * HOUR - f64::from(after);
            for half_hour in 0..18 {
                fixture.tick_at(&winter, JAN_1_2026 + DAY - f64::from(after) + f64::from(half_hour) * 1_800.0).await;
            }
            assert_eq!(provider.requests().len(), 1, "before the next local 9:00, offset {before} → {after}");
            fixture.tick_at(&winter, next - 60.0).await;
            assert_eq!(provider.requests().len(), 1);
            for minute in 0..120 {
                fixture.tick_at(&winter, next + 30.0 + f64::from(minute) * 60.0).await;
            }
            assert_eq!(provider.requests().len(), 2, "next local day, offset {before} → {after}");
            winter.stop();
        }
    });
}

#[test]
fn test_sleep_wake_gap_runs_a_missed_interval_once() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = FixtureProvider::new("Done.");
        let scheduler = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        fixture.helper(ScheduleKind::Interval(HOUR));

        fixture.tick_at(&scheduler, JAN_1_2026).await;
        assert_eq!(provider.requests().len(), 1);
        fixture.clock.set(JAN_1_2026 + 2.0 * HOUR);
        scheduler.tick(Date::from_unix(JAN_1_2026 + 2.0 * HOUR), false, true).await;
        scheduler.join_all().await;
        assert_eq!(provider.requests().len(), 1);
        let woke = JAN_1_2026 + 9.0 * HOUR;
        fixture.tick_at(&scheduler, woke).await;
        fixture.tick_at(&scheduler, woke + 60.0).await;
        fixture.tick_at(&scheduler, woke + 120.0).await;
        assert_eq!(provider.requests().len(), 2);
        fixture.tick_at(&scheduler, woke + HOUR).await;
        assert_eq!(provider.requests().len(), 3);
        scheduler.stop();
    });
}

#[test]
fn test_clock_set_backwards_never_reruns_a_recorded_due_time() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = FixtureProvider::new("Done.");
        let scheduler = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        let daily = fixture.helper(nine_am());
        let ran_at = JAN_1_2026 + DAY + 9.0 * HOUR + 30.0;
        fixture.tick_at(&scheduler, ran_at).await;
        assert_eq!(provider.requests().len(), 1);

        for back in [ran_at - 60.0, JAN_1_2026 + 9.0 * HOUR + 30.0, JAN_1_2026 + 23.0 * HOUR] {
            fixture.tick_at(&scheduler, back).await;
        }
        fixture.tick_at(&scheduler, ran_at + 600.0).await;
        assert_eq!(provider.requests().len(), 1);
        assert_eq!(fixture.schedule(&daily).and_then(|schedule| schedule.last_run).map(Date::unix), Some(ran_at));
        fixture.tick_at(&scheduler, JAN_1_2026 + 2.0 * DAY + 9.0 * HOUR + 30.0).await;
        assert_eq!(provider.requests().len(), 2);
        scheduler.stop();
    });
}

#[test]
fn test_paused_or_stopped_scheduler_never_runs_a_helper() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = FixtureProvider::new("Done.");
        let coordinator = fixture.coordinator(provider.clone());
        let mut paused = RoutineSchedule::new(ScheduleKind::Interval(1.0));
        paused.paused = true;
        fixture.perrys.create("paused", None, None, Some(paused)).unwrap();
        let scheduler = fixture.scheduler(coordinator.clone(), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        fixture.tick_at(&scheduler, JAN_1_2026 + DAY).await;
        assert!(provider.requests().is_empty());

        scheduler.stop();
        fixture.helper(ScheduleKind::Interval(1.0));
        fixture.tick_at(&scheduler, JAN_1_2026 + 2.0 * DAY).await;
        assert!(provider.requests().is_empty());

        let never_started = PerrySchedulerController::new(
            fixture.perrys.clone(),
            coordinator,
            Rc::new(|| false),
            Arc::new(ScriptedSessionMonitor::default()),
            Rc::new(Date::now),
            Calendar::FixedOffset(0),
        );
        never_started.tick(Date::from_unix(JAN_1_2026 + 3.0 * DAY), true, true).await;
        never_started.join_all().await;
        assert!(provider.requests().is_empty());
    });
}

#[test]
fn test_a_running_helper_is_not_started_twice() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = GatedProvider::new();
        let scheduler = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        let helper = fixture.helper(ScheduleKind::Interval(1.0));
        let before = fixture.schedule(&helper);
        fixture.clock.set(JAN_1_2026);
        scheduler.tick(Date::from_unix(JAN_1_2026), true, true).await;
        assert!(poll_until(|| provider.calls() == 1).await);
        for second in 1..5 {
            scheduler.tick(Date::from_unix(JAN_1_2026 + f64::from(second) * 60.0), true, true).await;
        }
        home_support::sleep_ms(50).await;
        assert_eq!(provider.calls(), 1);
        assert_eq!(fixture.schedule(&helper), before, "nothing is recorded while the first run is going");
        provider.gate.notify_one();
        scheduler.join_all().await;
        scheduler.stop();
    });
}

#[test]
fn test_a_pause_made_during_a_run_is_kept() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = GatedProvider::new();
        let scheduler = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        let mut helper = fixture.helper(ScheduleKind::Interval(1.0));
        fixture.clock.set(JAN_1_2026);
        scheduler.tick(Date::from_unix(JAN_1_2026), true, true).await;
        assert!(poll_until(|| provider.calls() == 1).await);
        let mut paused = helper.schedule.clone().unwrap();
        paused.paused = true;
        helper.schedule = Some(paused);
        fixture.perrys.update(&helper).unwrap();
        provider.gate.notify_one();
        scheduler.join_all().await;

        let recorded = fixture.schedule(&helper).unwrap();
        assert!(recorded.paused, "the run's record must keep the person's pause");
        assert_eq!(recorded.last_run.map(Date::unix), Some(JAN_1_2026));
        fixture.tick_at(&scheduler, JAN_1_2026 + DAY).await;
        assert_eq!(provider.calls(), 1);
        scheduler.stop();
    });
}

#[test]
fn test_a_helper_removed_during_its_run_stays_removed() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = GatedProvider::new();
        let scheduler = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        let helper = fixture.helper(ScheduleKind::Interval(1.0));
        fixture.clock.set(JAN_1_2026);
        scheduler.tick(Date::from_unix(JAN_1_2026), true, true).await;
        assert!(poll_until(|| provider.calls() == 1).await);
        fixture.perrys.remove(helper.id).unwrap();
        provider.gate.notify_one();
        scheduler.join_all().await;
        assert!(fixture.perrys.list().is_empty());
        scheduler.stop();
    });
}

#[test]
fn test_a_record_that_could_not_be_saved_does_not_rerun_the_due_time() {
    main_actor(async {
        let fixture = Fixture::new();
        let provider = GatedProvider::new();
        let scheduler = fixture.scheduler(fixture.coordinator(provider.clone()), Calendar::FixedOffset(0));
        scheduler.join_all().await;
        let helper = fixture.helper(nine_am());
        let ran_at = JAN_1_2026 + 9.0 * HOUR + 30.0;
        fixture.clock.set(ran_at);
        scheduler.tick(Date::from_unix(ran_at), true, true).await;
        assert!(poll_until(|| provider.calls() == 1).await);
        let temporary =
            fixture.directory.path().join("perrys").join(format!(".{}.tmp", perry_core::uuid_string(helper.id)));
        std::fs::create_dir_all(&temporary).unwrap();
        provider.gate.notify_one();
        scheduler.join_all().await;
        assert!(fixture.schedule(&helper).and_then(|schedule| schedule.last_run).is_none());

        for minute in 1..5 {
            fixture.tick_at(&scheduler, ran_at + f64::from(minute) * 60.0).await;
        }
        home_support::sleep_ms(50).await;
        assert_eq!(provider.calls(), 1, "an unsaved record must still count as this due time's run");
        std::fs::remove_dir_all(&temporary).unwrap();
        scheduler.stop();
    });
}

#[test]
fn test_a_scheduled_run_asks_the_approval_gate_as_unattended() {
    main_actor(async {
        let fixture = Fixture::new();
        let tool = RecordingTool::new("fixture.write", TrustTier::Orange);
        let (approver, mut requests) = Approver::channel();
        let coordinator = AgentCoordinator::builder(
            source(Arc::new(ToolCallingProvider { calls: AtomicUsize::new(0) })),
            Arc::new(PerryToolHost::new(vec![tool.clone()])),
            store(&fixture.directory.path().join("threads")),
            Arc::new(ToolConsentStore::new(None)),
        )
        .approver(approver)
        .build();
        let scheduler = fixture.scheduler(coordinator, Calendar::FixedOffset(0));
        scheduler.join_all().await;
        fixture.helper(ScheduleKind::Interval(1.0));
        fixture.clock.set(JAN_1_2026);
        scheduler.tick(Date::from_unix(JAN_1_2026), true, true).await;
        let request = tokio::time::timeout(std::time::Duration::from_secs(5), requests.recv())
            .await
            .expect("the scheduled run's tool call reaches the approval gate")
            .unwrap();
        assert!(request.ask.unattended);
        assert_eq!(request.ask.call.name, "fixture.write");
        drop(request);
        scheduler.join_all().await;
        assert_eq!(tool.calls(), 0, "a denied unattended call must not run");
        scheduler.stop();
    });
}
