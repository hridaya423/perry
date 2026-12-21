use chrono::TimeZone;
use perry_brain::perrys::perry_store::{Calendar, RoutineDecisions, RoutineSchedule, ScheduleKind};
use perry_core::Date;

/// Today at `hour:minute` in the local time zone, as `Calendar.current` builds it.
fn day(hour: u32, minute: u32) -> Date {
    let today = chrono::Local::now().date_naive();
    let local = chrono::Local.from_local_datetime(&today.and_hms_opt(hour, minute, 0).unwrap()).earliest().unwrap();
    Date::from_unix(local.timestamp() as f64)
}

fn should_run(schedule: &RoutineSchedule, now: Date, is_awake: bool, has_network: bool) -> bool {
    RoutineDecisions::should_run(schedule, now, is_awake, has_network, Calendar::Local)
}

#[test]
fn test_daily_fires_at_slot() {
    let schedule = RoutineSchedule::new(ScheduleKind::Daily { hour: 9, minute: 0 });
    assert!(should_run(&schedule, day(9, 30), true, true));
    assert!(!should_run(&schedule, day(8, 0), true, true));
}

#[test]
fn test_no_run_when_asleep_or_offline() {
    let schedule = RoutineSchedule::new(ScheduleKind::Daily { hour: 9, minute: 0 });
    assert!(!should_run(&schedule, day(10, 0), false, true));
    assert!(!should_run(&schedule, day(10, 0), true, false));
}

#[test]
fn test_three_failures_pause() {
    let mut schedule = RoutineSchedule::new(ScheduleKind::Interval(60.0));
    for _ in 0..2 {
        schedule = RoutineDecisions::record(&schedule, false, Date::now());
    }
    assert!(!schedule.paused);
    schedule = RoutineDecisions::record(&schedule, false, Date::now());
    assert!(schedule.paused);
}

#[test]
fn test_success_resets_failures() {
    let mut schedule = RoutineSchedule::new(ScheduleKind::Interval(60.0));
    schedule = RoutineDecisions::record(&schedule, false, Date::now());
    schedule = RoutineDecisions::record(&schedule, true, Date::now());
    assert_eq!(schedule.consecutive_failures, 0);
}

#[test]
fn test_once_runs_once() {
    let schedule = RoutineSchedule::new(ScheduleKind::Once(Date::now().adding(-60.0)));
    assert!(should_run(&schedule, Date::now(), true, true));
    let ran = RoutineDecisions::record(&schedule, true, Date::now());
    assert!(!should_run(&ran, Date::now(), true, true));
}

#[test]
fn test_interval_drift() {
    let mut schedule = RoutineSchedule::new(ScheduleKind::Interval(3600.0));
    assert!(should_run(&schedule, Date::now(), true, true));
    schedule = RoutineDecisions::record(&schedule, true, Date::now());
    assert!(!should_run(&schedule, Date::now(), true, true));
    assert!(should_run(&schedule, Date::now().adding(3700.0), true, true));
}
