mod home_support;

use std::rc::Rc;
use std::sync::Arc;

use home_support::{FixtureProvider, TempDir, coordinator, last_user_text, main_actor, source, store};
use perry_brain::perrys::perry_store::{Calendar, PerryStore, RoutineSchedule, ScheduleKind};
use perry_core::date::Date;
use perry_engine::home::scheduler::PerrySchedulerController;
use perry_platform::testing::session_monitor::ScriptedSessionMonitor;

fn make_scheduler(
    directory: &TempDir,
    provider: &Arc<FixtureProvider>,
    busy: bool,
) -> (PerrySchedulerController, Arc<PerryStore>) {
    let perrys = Arc::new(PerryStore::new(directory.path().join("perrys")));
    let coordinator = coordinator(source(provider.clone()), &store(&directory.path().join("threads")));
    let scheduler = PerrySchedulerController::new(
        perrys.clone(),
        coordinator,
        Rc::new(move || busy),
        Arc::new(ScriptedSessionMonitor::default()),
        Rc::new(Date::now),
        Calendar::Local,
    );
    (scheduler, perrys)
}

fn every_second() -> Option<RoutineSchedule> {
    Some(RoutineSchedule::new(ScheduleKind::Interval(1.0)))
}

#[test]
fn test_tick_runs_due_perry_on_its_thread_and_records_success() {
    main_actor(async {
        let directory = TempDir::new();
        let provider = FixtureProvider::new("Done.");
        let (scheduler, store) = make_scheduler(&directory, &provider, false);
        scheduler.start();
        scheduler.join_all().await;

        let perry = store.create("tidy the fixture", None, None, every_second()).unwrap();
        scheduler.tick(Date::now(), true, true).await;
        scheduler.join_all().await;

        assert_eq!(provider.requests().len(), 1);
        assert_eq!(provider.requests().first().and_then(last_user_text), Some("tidy the fixture".to_owned()));

        let updated =
            store.list().into_iter().find(|candidate| candidate.id == perry.id).and_then(|perry| perry.schedule);
        assert!(updated.as_ref().and_then(|schedule| schedule.last_run).is_some());
        assert_eq!(updated.as_ref().map(|schedule| schedule.consecutive_failures), Some(0));
        assert!(!updated.map(|schedule| schedule.paused).unwrap_or(true));
        scheduler.stop();
    });
}

#[test]
fn test_tick_skips_when_asleep_offline_or_busy() {
    main_actor(async {
        let directory = TempDir::new();
        let provider = FixtureProvider::new("Done.");
        let (scheduler, store) = make_scheduler(&directory, &provider, false);
        scheduler.start();
        scheduler.join_all().await;
        store.create("never runs", None, None, every_second()).unwrap();

        scheduler.tick(Date::now(), false, true).await;
        scheduler.tick(Date::now(), true, false).await;
        scheduler.join_all().await;
        assert!(provider.requests().is_empty());
        scheduler.stop();
    });
}

#[test]
fn test_tick_skips_while_foreground_run_is_busy() {
    main_actor(async {
        let directory = TempDir::new();
        let provider = FixtureProvider::new("Done.");
        let (scheduler, store) = make_scheduler(&directory, &provider, true);
        scheduler.start();
        scheduler.join_all().await;
        store.create("never runs", None, None, every_second()).unwrap();

        scheduler.tick(Date::now(), true, true).await;
        scheduler.join_all().await;
        assert!(provider.requests().is_empty());
        scheduler.stop();
    });
}

#[test]
fn test_failed_run_increments_consecutive_failures() {
    main_actor(async {
        let directory = TempDir::new();
        let provider = FixtureProvider::throwing();
        let (scheduler, store) = make_scheduler(&directory, &provider, false);
        scheduler.start();
        scheduler.join_all().await;

        let perry = store.create("fails", None, None, every_second()).unwrap();
        scheduler.tick(Date::now(), true, true).await;
        scheduler.join_all().await;

        let updated =
            store.list().into_iter().find(|candidate| candidate.id == perry.id).and_then(|perry| perry.schedule);
        assert_eq!(updated.as_ref().map(|schedule| schedule.consecutive_failures), Some(1));
        assert!(!updated.map(|schedule| schedule.paused).unwrap_or(true));
        scheduler.stop();
    });
}
