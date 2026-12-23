use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use super::ical::{Zones, occurrences, parse_events};
use super::zone::civil_from_days;
use super::{Calendar, CalendarAccess, CalendarEvent};
use crate::service::{ServiceError, ServiceResult};
use crate::session_monitor::linux::dbus_error;

const SOURCES_PREFIX: &str = "org.gnome.evolution.dataserver.Sources";
const CALENDAR_PREFIX: &str = "org.gnome.evolution.dataserver.Calendar";
const SOURCE_MANAGER: &str = "/org/gnome/evolution/dataserver/SourceManager";
const CALENDAR_FACTORY: &str = "/org/gnome/evolution/dataserver/CalendarFactory";
const SOURCE: &str = "org.gnome.evolution.dataserver.Source";

pub(crate) fn newest_service(names: &[String], prefix: &str) -> Option<String> {
    names
        .iter()
        .filter_map(|name| Some((name.strip_prefix(prefix)?.parse::<u32>().ok()?, name)))
        .max_by_key(|(version, _)| *version)
        .map(|(_, name)| name.clone())
}

pub(crate) fn key_value<'a>(data: &'a str, group: &str, key: &str) -> Option<&'a str> {
    let mut in_group = false;
    for line in data.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_group = line == format!("[{group}]");
            continue;
        }
        if in_group
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim());
        }
    }
    None
}

pub(crate) fn calendar_source(data: &str) -> Option<String> {
    let is_calendar = data.lines().any(|line| line.trim() == "[Calendar]");
    let enabled = key_value(data, "Data Source", "Enabled") != Some("false");
    (is_calendar && enabled).then(|| {
        key_value(data, "Data Source", "DisplayName")
            .filter(|name| !name.is_empty())
            .unwrap_or("Calendar")
            .to_owned()
    })
}

pub(crate) fn time_range_query(start: i64, end: i64) -> String {
    let stamp = |seconds: i64| {
        let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
        let time = seconds.rem_euclid(86_400);
        format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", time / 3600, time / 60 % 60, time % 60)
    };
    format!("(occur-in-time-range? (make-time \"{}\") (make-time \"{}\"))", stamp(start), stamp(end))
}

/// The calendars of Evolution Data Server on the session bus (GNOME's calendar store, also used
/// by GNOME Calendar and Evolution). Linux asks no permission before an app reads them, so the
/// consent Swift gets from EventKit's prompt is Perry's own: `request_access` records it in an
/// owner-only file, and nothing is read until it exists. Without EDS on the bus the calendar is
/// `Unavailable`. Recurring events are expanded here, because EDS returns them unexpanded over
/// D-Bus; zones come from `/usr/share/zoneinfo`.
#[derive(Debug, Clone)]
pub struct EdsCalendar {
    consent: PathBuf,
    zoneinfo: PathBuf,
}

impl EdsCalendar {
    pub fn new(consent: &Path) -> Self {
        Self { consent: consent.to_owned(), zoneinfo: PathBuf::from("/usr/share/zoneinfo") }
    }

    fn services(bus: &Connection) -> Option<(String, String)> {
        let mut names = Vec::new();
        for method in ["ListNames", "ListActivatableNames"] {
            let reply = bus
                .call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), method, &())
                .ok()?;
            names.extend(reply.body().deserialize::<Vec<String>>().ok()?);
        }
        Some((newest_service(&names, SOURCES_PREFIX)?, newest_service(&names, CALENDAR_PREFIX)?))
    }

    fn available() -> bool {
        Connection::session().ok().as_ref().and_then(Self::services).is_some()
    }

    fn sources(bus: &Connection, registry: &str) -> ServiceResult<Vec<(String, String)>> {
        let reply = bus
            .call_method(Some(registry), SOURCE_MANAGER, Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())
            .map_err(dbus_error)?;
        let objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> =
            reply.body().deserialize().map_err(dbus_error)?;
        let mut sources: Vec<(String, String)> = objects
            .into_values()
            .filter_map(|interfaces| {
                let properties = interfaces.get(SOURCE)?;
                let uid = String::try_from(properties.get("UID")?.clone()).ok()?;
                let data = String::try_from(properties.get("Data")?.clone()).ok()?;
                Some((uid, calendar_source(&data)?))
            })
            .collect();
        sources.sort();
        Ok(sources)
    }

    fn read(&self, start: i64, end: i64) -> ServiceResult<Vec<CalendarEvent>> {
        let bus = Connection::session().map_err(dbus_error)?;
        let (registry, factory) = Self::services(&bus)
            .ok_or_else(|| ServiceError::NotAvailable("Evolution Data Server is not on the session bus".into()))?;
        let mut zones = Zones::new(&self.zoneinfo);
        let query = time_range_query(start, end);
        let mut found = Vec::new();
        for (uid, title) in Self::sources(&bus, &registry)? {
            let reply = bus
                .call_method(
                    Some(factory.as_str()),
                    CALENDAR_FACTORY,
                    Some("org.gnome.evolution.dataserver.CalendarFactory"),
                    "OpenCalendar",
                    &(uid.as_str(),),
                )
                .map_err(dbus_error)?;
            let (path, bus_name) = match reply.body().deserialize::<(String, String)>() {
                Ok((path, bus_name)) => (path, bus_name),
                Err(_) => (reply.body().deserialize::<String>().map_err(dbus_error)?, factory.clone()),
            };
            let calendar = Some("org.gnome.evolution.dataserver.Calendar");
            bus.call_method(Some(bus_name.as_str()), path.as_str(), calendar, "Open", &()).map_err(dbus_error)?;
            let objects: Vec<String> = bus
                .call_method(Some(bus_name.as_str()), path.as_str(), calendar, "GetObjectList", &(query.as_str(),))
                .map_err(dbus_error)?
                .body()
                .deserialize()
                .map_err(dbus_error)?;
            let _ = bus.call_method(Some(bus_name.as_str()), path.as_str(), calendar, "Close", &());
            let events: Vec<_> = objects.iter().flat_map(|object| parse_events(object)).collect();
            found.extend(occurrences(&events, (start, end), &title, &mut zones));
        }
        Ok(found)
    }
}

impl Calendar for EdsCalendar {
    fn access(&self) -> CalendarAccess {
        if !Self::available() {
            CalendarAccess::Unavailable
        } else if self.consent.is_file() {
            CalendarAccess::Granted
        } else {
            CalendarAccess::NotAsked
        }
    }

    fn request_access(&self) -> BoxFuture<'_, ServiceResult<bool>> {
        Box::pin(async move {
            if !Self::available() {
                return Err(ServiceError::NotAvailable("Evolution Data Server is not on the session bus".into()));
            }
            let failed = |error: std::io::Error| ServiceError::Failed(format!("{}: {error}", self.consent.display()));
            if let Some(parent) = self.consent.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            let mut file =
                std::fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&self.consent).map_err(failed)?;
            file.write_all(b"granted\n").map_err(failed)?;
            file.set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(failed)?;
            Ok(true)
        })
    }

    fn events(&self, start: f64, end: f64) -> BoxFuture<'_, ServiceResult<Vec<CalendarEvent>>> {
        let calendar = self.clone();
        Box::pin(async move {
            if !calendar.consent.is_file() {
                return Err(ServiceError::Denied("calendar access has not been granted to Perry".into()));
            }
            tokio::task::spawn_blocking(move || calendar.read(start.floor() as i64, end.ceil() as i64))
                .await
                .map_err(|error| ServiceError::Failed(error.to_string()))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_eds_interface_version_is_used() {
        let names: Vec<String> = [
            "org.gnome.evolution.dataserver.Sources5",
            "org.gnome.evolution.dataserver.Calendar7",
            "org.gnome.evolution.dataserver.Calendar8",
            "org.gnome.evolution.dataserver.CalendarFactory",
            "org.freedesktop.Notifications",
        ]
        .map(Into::into)
        .to_vec();
        assert_eq!(newest_service(&names, SOURCES_PREFIX).as_deref(), Some("org.gnome.evolution.dataserver.Sources5"));
        assert_eq!(newest_service(&names, CALENDAR_PREFIX).as_deref(), Some("org.gnome.evolution.dataserver.Calendar8"));
        assert_eq!(newest_service(&names, "org.gnome.evolution.dataserver.AddressBook"), None);
    }

    #[test]
    fn only_enabled_calendar_sources_are_read() {
        let calendar = "[Data Source]\nDisplayName=Work\nEnabled=true\nParent=local-stub\n\n[Calendar]\nBackendName=local\n";
        assert_eq!(calendar_source(calendar).as_deref(), Some("Work"));
        assert_eq!(calendar_source(&calendar.replace("Enabled=true", "Enabled=false")), None);
        assert_eq!(calendar_source(&calendar.replace("DisplayName=Work", "DisplayName=")).as_deref(), Some("Calendar"));
        assert_eq!(calendar_source("[Data Source]\nDisplayName=Tasks\n\n[Task List]\nBackendName=local\n"), None);
    }

    #[test]
    fn the_query_names_the_window_in_utc() {
        assert_eq!(
            time_range_query(1_778_544_000, 1_779_753_600),
            "(occur-in-time-range? (make-time \"20260512T000000Z\") (make-time \"20260526T000000Z\"))"
        );
    }

    #[tokio::test]
    async fn nothing_is_read_before_consent() {
        let directory = tempfile::tempdir().unwrap();
        let calendar = EdsCalendar::new(&directory.path().join("calendar-consent"));
        assert!(matches!(calendar.events(0.0, 86_400.0).await, Err(ServiceError::Denied(_))));
    }
}
