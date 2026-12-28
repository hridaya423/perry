use std::collections::HashMap;
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use windows::ApplicationModel::Appointments::{AppointmentManager, AppointmentStore, AppointmentStoreAccessType, FindAppointmentsOptions};
use windows::core::HSTRING;
use windows::Foundation::{DateTime, TimeSpan};

use super::{Calendar, CalendarAccess, CalendarEvent};
use crate::service::{ServiceError, ServiceResult};

const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
const TICKS_PER_SECOND: i64 = 10_000_000;

pub(crate) fn unix_seconds(time: DateTime) -> f64 {
    (time.UniversalTime - UNIX_EPOCH_TICKS) as f64 / TICKS_PER_SECOND as f64
}

pub(crate) fn date_time(seconds: f64) -> DateTime {
    DateTime { UniversalTime: UNIX_EPOCH_TICKS + (seconds * TICKS_PER_SECOND as f64).round() as i64 }
}

fn store_error(error: windows::core::Error) -> ServiceError {
    ServiceError::NotAvailable(format!("the Windows calendar store is not available: {}", error.message()))
}

/// The calendars in the Windows appointment store. Windows shows a desktop app no prompt for
/// them, so the consent Swift gets from EventKit's prompt is Perry's own, as on Linux:
/// `request_access` records it in a file, and nothing is read until it exists.
#[derive(Debug, Clone)]
pub struct AppointmentCalendar {
    consent: PathBuf,
    only: Option<String>,
}

impl AppointmentCalendar {
    pub fn new(consent: &Path) -> Self {
        Self { consent: consent.to_owned(), only: None }
    }

    /// Reads only the calendar with this display name, so a lab run never fetches anyone's own
    /// calendars.
    pub fn only_calendar(self, name: String) -> Self {
        Self { only: Some(name), ..self }
    }

    fn store() -> ServiceResult<AppointmentStore> {
        crate::com::keep_open();
        AppointmentManager::RequestStoreAsync(AppointmentStoreAccessType::AllCalendarsReadOnly)
            .and_then(|operation| operation.join())
            .map_err(store_error)
    }

    fn read(only: Option<&str>, start: f64, end: f64) -> ServiceResult<Vec<CalendarEvent>> {
        let store = Self::store()?;
        let names: HashMap<String, String> = store
            .FindAppointmentCalendarsAsync()
            .and_then(|operation| operation.join())
            .map_err(store_error)?
            .into_iter()
            .filter_map(|calendar| Some((calendar.LocalId().ok()?.to_string(), calendar.DisplayName().ok()?.to_string())))
            .collect();
        let length = TimeSpan { Duration: ((end - start).max(0.0) * TICKS_PER_SECOND as f64).round() as i64 };
        let options = FindAppointmentsOptions::new().map_err(store_error)?;
        if let Some(only) = only {
            let ids = options.CalendarIds().map_err(store_error)?;
            for (id, _) in names.iter().filter(|(_, name)| name.as_str() == only) {
                ids.Append(&HSTRING::from(id.as_str())).map_err(store_error)?;
            }
            if ids.Size().map_err(store_error)? == 0 {
                return Ok(Vec::new());
            }
        }
        let found = store
            .FindAppointmentsAsyncWithOptions(date_time(start), length, &options)
            .and_then(|operation| operation.join())
            .map_err(store_error)?;
        let mut events = Vec::new();
        for appointment in found {
            let begins = unix_seconds(appointment.StartTime().map_err(store_error)?);
            let lasts = appointment.Duration().map_err(store_error)?.Duration as f64 / TICKS_PER_SECOND as f64;
            let calendar_id = appointment.CalendarId().map(|id| id.to_string()).unwrap_or_default();
            let instance = appointment.OriginalStartTime().ok().and_then(|time| time.Value().ok()).map(unix_seconds);
            let local_id = appointment.LocalId().map(|id| id.to_string()).unwrap_or_default();
            events.push(CalendarEvent {
                id: instance.map_or_else(|| local_id.clone(), |at| format!("{local_id}@{at}")),
                title: appointment.Subject().map(|text| text.to_string()).unwrap_or_default(),
                start: begins,
                end: begins + lasts,
                all_day: appointment.AllDay().unwrap_or(false),
                location: appointment.Location().ok().map(|text| text.to_string()).filter(|text| !text.is_empty()),
                calendar: names.get(&calendar_id).cloned().unwrap_or_else(|| "Calendar".to_owned()),
            });
        }
        events.sort_by(|a, b| a.start.total_cmp(&b.start));
        Ok(events)
    }
}

impl Calendar for AppointmentCalendar {
    fn access(&self) -> CalendarAccess {
        if Self::store().is_err() {
            CalendarAccess::Unavailable
        } else if self.consent.is_file() {
            CalendarAccess::Granted
        } else {
            CalendarAccess::NotAsked
        }
    }

    fn request_access(&self) -> BoxFuture<'_, ServiceResult<bool>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(Self::store).await.map_err(|error| ServiceError::Failed(error.to_string()))??;
            let failed = |error: std::io::Error| ServiceError::Failed(format!("{}: {error}", self.consent.display()));
            if let Some(parent) = self.consent.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            std::fs::write(&self.consent, b"granted\n").map_err(failed)?;
            Ok(true)
        })
    }

    fn events(&self, start: f64, end: f64) -> BoxFuture<'_, ServiceResult<Vec<CalendarEvent>>> {
        let consented = self.consent.is_file();
        Box::pin(async move {
            if !consented {
                return Err(ServiceError::Denied("calendar access has not been granted to Perry".into()));
            }
            let only = self.only.clone();
            tokio::task::spawn_blocking(move || Self::read(only.as_deref(), start, end))
                .await
                .map_err(|error| ServiceError::Failed(error.to_string()))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_times_convert_to_unix_seconds_and_back() {
        let at = date_time(1_928_300_400.5);
        assert_eq!(at.UniversalTime, UNIX_EPOCH_TICKS + 19_283_004_005_000_000);
        assert_eq!(unix_seconds(at), 1_928_300_400.5);
        assert_eq!(unix_seconds(DateTime { UniversalTime: UNIX_EPOCH_TICKS }), 0.0);
    }

    #[tokio::test]
    async fn nothing_is_read_before_consent() {
        let directory = tempfile::tempdir().unwrap();
        let calendar = AppointmentCalendar::new(&directory.path().join("calendar-consent"));
        assert!(matches!(calendar.events(0.0, 86_400.0).await, Err(ServiceError::Denied(_))));
    }
}
