//! The system calendar, in place of EventKit.

use futures::future::BoxFuture;

use crate::service::{ServiceError, ServiceResult};

#[cfg(target_os = "linux")]
mod eds;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod ical;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod zone;

#[cfg(target_os = "linux")]
pub use eds::EdsCalendar;

#[cfg(windows)]
mod appointments;
#[cfg(windows)]
pub use appointments::AppointmentCalendar;

#[derive(Debug, Clone, PartialEq)]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    pub start: f64,
    pub end: f64,
    pub all_day: bool,
    pub location: Option<String>,
    pub calendar: String,
}

/// `CalendarAccessState`, plus the state of a system with no calendar service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarAccess {
    NotAsked,
    Granted,
    Denied,
    /// No calendar service on this system or in this session: on Windows when the appointment
    /// store refuses Perry, and on Linux without Evolution Data Server.
    Unavailable,
}

pub trait Calendar: Send + Sync {
    /// Where this app stands with the calendar service now.
    fn access(&self) -> CalendarAccess;
    /// Asks the system for access once; `Ok(true)` when granted.
    fn request_access(&self) -> BoxFuture<'_, ServiceResult<bool>>;
    /// Events overlapping `start..end` (Unix seconds). `ServiceError::NotAvailable` where no calendar service exists.
    fn events(&self, start: f64, end: f64) -> BoxFuture<'_, ServiceResult<Vec<CalendarEvent>>>;
}

/// A system with no calendar service.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableCalendar;

impl Calendar for UnavailableCalendar {
    fn access(&self) -> CalendarAccess {
        CalendarAccess::Unavailable
    }

    fn request_access(&self) -> BoxFuture<'_, ServiceResult<bool>> {
        Box::pin(async { Err(ServiceError::NotAvailable("this system has no calendar service".into())) })
    }

    fn events(&self, _start: f64, _end: f64) -> BoxFuture<'_, ServiceResult<Vec<CalendarEvent>>> {
        Box::pin(async { Err(ServiceError::NotAvailable("this system has no calendar service".into())) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unavailable_calendar_never_grants_or_reads() {
        assert_eq!(UnavailableCalendar.access(), CalendarAccess::Unavailable);
        assert!(matches!(UnavailableCalendar.request_access().await, Err(ServiceError::NotAvailable(_))));
        assert!(matches!(UnavailableCalendar.events(0.0, 1.0).await, Err(ServiceError::NotAvailable(_))));
    }
}
