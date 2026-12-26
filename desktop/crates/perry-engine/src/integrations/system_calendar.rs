//! `SystemCalendar.swift` over `perry_platform::calendar::Calendar`, plus the calendar part of
//! `AppIntegrationBackend` (`Tools/IntegrationBackendAdapter.swift:38-57`).
//!
//! Windows has no system calendar (plan section 8, decision 7, still open for the owner): its
//! calendar reports `CalendarAccess::Unavailable` and every read says so.

use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, TimeZone};
use perry_brain::error::BrainError;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::tools::integration_tools::{IntegrationOperation, IntegrationService};
use perry_platform::calendar::{Calendar, CalendarAccess, CalendarEvent};
use perry_platform::service::ServiceError;

pub const MAX_DAYS: i64 = 14;
pub const MAX_LISTED: usize = 25;
pub const SERVICE_ID: &str = "apple-calendar";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemCalendarError {
    AccessNotGranted,
    Unavailable,
    ReadFailed,
}

impl fmt::Display for SystemCalendarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AccessNotGranted => {
                "Calendar access is off. Open Perry’s Settings, choose Privacy, then Turn on next to Calendar."
            }
            Self::Unavailable if cfg!(windows) => "Windows isn’t sharing a calendar with Perry on this PC.",
            Self::Unavailable => "Perry reads GNOME Calendar and Evolution, and neither is running.",
            Self::ReadFailed => "Perry couldn’t read your calendar. Try again.",
        })
    }
}

impl std::error::Error for SystemCalendarError {}

#[derive(Clone)]
pub struct SystemCalendar {
    source: Arc<dyn Calendar>,
}

impl SystemCalendar {
    pub fn new(source: Arc<dyn Calendar>) -> Self {
        Self { source }
    }

    pub fn state(&self) -> CalendarAccess {
        self.source.access()
    }

    /// Asks the system once; never again after a refusal.
    pub async fn connect(&self) -> Result<bool, ServiceError> {
        match self.source.access() {
            CalendarAccess::Granted => Ok(true),
            CalendarAccess::Denied | CalendarAccess::Unavailable => Ok(false),
            CalendarAccess::NotAsked => self.source.request_access().await,
        }
    }

    /// The next `days` days of events (1 to 14), at most 25 listed, times in `zone`.
    pub async fn upcoming<Tz: TimeZone>(&self, days: i64, now: f64, zone: &Tz) -> Result<String, SystemCalendarError>
    where
        Tz::Offset: fmt::Display,
    {
        match self.source.access() {
            CalendarAccess::Granted => {}
            CalendarAccess::Unavailable => return Err(SystemCalendarError::Unavailable),
            CalendarAccess::NotAsked | CalendarAccess::Denied => return Err(SystemCalendarError::AccessNotGranted),
        }
        let span = days.clamp(1, MAX_DAYS);
        let mut events = self
            .source
            .events(now, now + span as f64 * 86_400.0)
            .await
            .map_err(|error| match error {
                ServiceError::Denied(_) => SystemCalendarError::AccessNotGranted,
                ServiceError::NotAvailable(_) => SystemCalendarError::Unavailable,
                ServiceError::Failed(_) => SystemCalendarError::ReadFailed,
            })?;
        if events.is_empty() {
            return Ok(format!("No events in the next {span} days."));
        }
        events.sort_by(|left, right| left.start.total_cmp(&right.start));
        let mut lines: Vec<String> = events.iter().take(MAX_LISTED).map(|event| Self::line(event, zone)).collect();
        if events.len() > MAX_LISTED {
            lines.push(format!("…and {} more.", events.len() - MAX_LISTED));
        }
        Ok(format!("Events in the next {span} days:\n{}", lines.join("\n")))
    }

    fn line<Tz: TimeZone>(event: &CalendarEvent, zone: &Tz) -> String
    where
        Tz::Offset: fmt::Display,
    {
        let local =
            |seconds: f64| DateTime::from_timestamp(seconds.floor() as i64, 0).unwrap_or_default().with_timezone(zone);
        let start = local(event.start);
        let when = if event.all_day {
            format!("{} all day", start.format("%Y-%m-%d"))
        } else {
            format!("{} {} to {}", start.format("%Y-%m-%d"), start.format("%H:%M"), local(event.end).format("%H:%M"))
        };
        let mut parts = vec![when, event.title.clone(), event.calendar.clone()];
        parts.extend(event.location.clone());
        format!("- {}", parts.join(" · "))
    }

    /// The calendar as an agent integration service.
    pub fn service(&self) -> IntegrationService {
        IntegrationService {
            id: SERVICE_ID.into(),
            name: format!("Calendar (this {})", perry_core::machine::COMPUTER),
            // Offered before access too, as on the Mac, so a refusal can say how to turn it on.
            connected: true,
            write_enabled: false,
            operations: vec![IntegrationOperation::new("upcoming", "Read upcoming events", false)],
        }
    }

    /// `perform(service: "apple-calendar", ...)`.
    pub async fn perform(&self, operation: &str, arguments: &JsonValue) -> Result<JsonValue, BrainError> {
        if operation != "upcoming" {
            return Err(BrainError::other(format!("integrations: {SERVICE_ID} has no operation \"{operation}\"")));
        }
        let days = arguments.get("days").num().map(|days| days.clamp(1.0, MAX_DAYS as f64) as i64).unwrap_or(7);
        let summary = self
            .upcoming(days, perry_core::date::Date::now().unix(), &chrono::Local)
            .await
            .map_err(|error| BrainError::other(error.to_string()))?;
        Ok(JsonValue::object([("summary", JsonValue::string(summary))]))
    }
}
