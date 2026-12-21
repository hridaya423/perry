use std::sync::Mutex;

use futures::future::BoxFuture;

use crate::calendar::{Calendar, CalendarAccess, CalendarEvent};
use crate::service::{ServiceError, ServiceResult};

/// A calendar with a scripted access answer. `events: None` behaves as a system without a calendar service.
/// It returns every event whatever the window, as the Swift tests' source does, and records the window asked for.
#[derive(Debug)]
pub struct FixedCalendar {
    pub events: Option<Vec<CalendarEvent>>,
    pub access: Mutex<CalendarAccess>,
    /// What a request for access answers.
    pub grants: bool,
    pub requests: Mutex<usize>,
    pub requested_window: Mutex<Option<(f64, f64)>>,
}

impl Default for FixedCalendar {
    fn default() -> Self {
        Self::new(CalendarAccess::Unavailable, true, None)
    }
}

impl FixedCalendar {
    pub fn new(access: CalendarAccess, grants: bool, events: Option<Vec<CalendarEvent>>) -> Self {
        Self {
            events,
            access: Mutex::new(access),
            grants,
            requests: Mutex::new(0),
            requested_window: Mutex::new(None),
        }
    }
}

impl Calendar for FixedCalendar {
    fn access(&self) -> CalendarAccess {
        *self.access.lock().unwrap()
    }

    fn request_access(&self) -> BoxFuture<'_, ServiceResult<bool>> {
        *self.requests.lock().unwrap() += 1;
        *self.access.lock().unwrap() = if self.grants { CalendarAccess::Granted } else { CalendarAccess::Denied };
        let grants = self.grants;
        Box::pin(async move { Ok(grants) })
    }

    fn events(&self, start: f64, end: f64) -> BoxFuture<'_, ServiceResult<Vec<CalendarEvent>>> {
        *self.requested_window.lock().unwrap() = Some((start, end));
        let result = match &self.events {
            Some(events) => Ok(events.clone()),
            None => Err(ServiceError::NotAvailable("no calendar on this system".into())),
        };
        Box::pin(async move { result })
    }
}
