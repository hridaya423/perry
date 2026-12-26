use std::sync::Arc;

use perry_brain::json_value::JsonValue;
use perry_brain::tools::integration_tools::IntegrationOperation;
use perry_engine::integrations::system_calendar::{SERVICE_ID, SystemCalendar, SystemCalendarError};
use perry_platform::calendar::{Calendar, CalendarAccess, CalendarEvent};
use perry_platform::testing::calendar::FixedCalendar;

const NOW: f64 = 1_792_972_800.0;

fn event(title: &str, start: f64, end: f64, all_day: bool, calendar: &str, location: Option<&str>) -> CalendarEvent {
    CalendarEvent {
        id: title.into(),
        title: title.into(),
        start,
        end,
        all_day,
        location: location.map(str::to_owned),
        calendar: calendar.into(),
    }
}

fn source(access: CalendarAccess, grants: bool, events: Vec<CalendarEvent>) -> Arc<FixedCalendar> {
    Arc::new(FixedCalendar::new(access, grants, Some(events)))
}

#[tokio::test]
async fn test_connect_asks_the_system_once_and_reports_the_answer() {
    let granted = SystemCalendar::new(source(CalendarAccess::NotAsked, true, Vec::new()));
    let refused = SystemCalendar::new(source(CalendarAccess::NotAsked, false, Vec::new()));

    let first = granted.connect().await.unwrap();
    let second = refused.connect().await.unwrap();

    assert!(first);
    assert!(!second);
    assert_eq!(granted.state(), CalendarAccess::Granted);
    assert_eq!(refused.state(), CalendarAccess::Denied);
}

#[tokio::test]
async fn test_connect_does_not_prompt_again_after_a_denial() {
    let fixed = source(CalendarAccess::Denied, true, Vec::new());
    let calendar = SystemCalendar::new(fixed.clone());

    let connected = calendar.connect().await.unwrap();

    assert!(!connected);
    assert_eq!(fixed.access(), CalendarAccess::Denied);
    assert_eq!(*fixed.requests.lock().unwrap(), 0);
}

#[tokio::test]
async fn test_upcoming_lists_titles_times_and_calendars_in_the_requested_window() {
    let start = NOW + 3_600.0;
    let fixed = source(
        CalendarAccess::Granted,
        true,
        vec![
            event("Standup", start, start + 1_800.0, false, "Work", Some("Room 4")),
            event("Holiday", start + 86_400.0, start + 172_800.0, true, "Home", None),
        ],
    );
    let calendar = SystemCalendar::new(fixed.clone());

    let text = calendar.upcoming(3, NOW, &chrono::Utc).await.unwrap();

    assert!(text.contains("2026-10-26 01:00 to 01:30 · Standup · Work · Room 4"), "{text}");
    assert!(text.contains("2026-10-27 all day · Holiday · Home"), "{text}");
    assert_eq!(fixed.requested_window.lock().unwrap().map(|window| window.0), Some(NOW));
    assert_eq!(fixed.requested_window.lock().unwrap().map(|window| window.1), Some(NOW + 3.0 * 86_400.0));
}

#[tokio::test]
async fn test_upcoming_clamps_the_window_and_caps_the_list() {
    let many = (0..60)
        .map(|index| {
            let start = NOW + f64::from(index) * 60.0;
            event(&format!("E{index}"), start, start + 30.0, false, "Work", None)
        })
        .collect();
    let fixed = source(CalendarAccess::Granted, true, many);
    let calendar = SystemCalendar::new(fixed.clone());

    let text = calendar.upcoming(500, NOW, &chrono::Utc).await.unwrap();

    assert_eq!(fixed.requested_window.lock().unwrap().map(|window| window.1), Some(NOW + 14.0 * 86_400.0));
    assert_eq!(text.split('\n').filter(|line| line.starts_with("- ")).count(), 25);
    assert!(text.contains("35 more"), "{text}");
}

#[tokio::test]
async fn test_upcoming_refuses_without_access() {
    let calendar = SystemCalendar::new(source(CalendarAccess::NotAsked, true, Vec::new()));

    let result = calendar.upcoming(7, NOW, &chrono::Utc).await;

    assert_eq!(result, Err(SystemCalendarError::AccessNotGranted));
}

#[tokio::test]
async fn test_backend_offers_calendar_as_a_read_only_service() {
    let calendar = SystemCalendar::new(source(CalendarAccess::Granted, true, Vec::new()));

    let service = calendar.service();

    assert_eq!(service.id, SERVICE_ID);
    assert!(service.connected);
    assert!(!service.write_enabled);
    assert_eq!(service.operations, vec![IntegrationOperation::new("upcoming", "Read upcoming events", false)]);
}

#[tokio::test]
async fn test_backend_says_how_to_connect_when_calendar_is_off() {
    for access in [CalendarAccess::NotAsked, CalendarAccess::Denied, CalendarAccess::Unavailable] {
        let calendar = SystemCalendar::new(source(access, true, Vec::new()));

        assert!(calendar.service().connected, "an agent refuses an unconnected service before asking it");
        let result = calendar.perform("upcoming", &JsonValue::empty_object()).await;

        let error = result.expect_err("expected a refusal");
        let can_turn_on = access != CalendarAccess::Unavailable;
        assert_eq!(error.to_string().contains("Settings, choose Privacy"), can_turn_on, "{error}");
    }
}
