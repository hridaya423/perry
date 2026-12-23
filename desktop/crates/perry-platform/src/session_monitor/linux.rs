use std::collections::HashMap;
use std::sync::Arc;

use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{MatchRule, Message};

use super::{SessionEvent, SessionMonitor, SessionState};
use crate::service::{Events, ServiceError, ServiceResult};

const LOGIN1: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";
const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
const LOGIN1_SESSION: &str = "org.freedesktop.login1.Session";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const NETWORK_MONITOR: &str = "org.freedesktop.portal.NetworkMonitor";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub(crate) fn dbus_error(error: zbus::Error) -> ServiceError {
    match error {
        zbus::Error::InputOutput(_) | zbus::Error::Address(_) | zbus::Error::Handshake(_) | zbus::Error::Connection(..) => {
            ServiceError::NotAvailable(error.to_string())
        }
        zbus::Error::FDO(ref fdo)
            if matches!(**fdo, zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::UnknownMethod(_)) =>
        {
            ServiceError::NotAvailable(error.to_string())
        }
        zbus::Error::MethodError(ref name, _, _)
            if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown"
                || name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod"
                || name.as_str() == "org.freedesktop.DBus.Error.UnknownInterface" =>
        {
            ServiceError::NotAvailable(error.to_string())
        }
        _ => ServiceError::Failed(error.to_string()),
    }
}

pub(crate) fn watch_signals(
    connection: &Connection,
    rule: MatchRule<'static>,
    handler: impl Fn(&Message) + Send + 'static,
) -> ServiceResult<()> {
    let messages = MessageIterator::for_match_rule(rule, connection, None).map_err(dbus_error)?;
    std::thread::Builder::new()
        .name("perry-dbus-signals".into())
        .spawn(move || {
            for message in messages.flatten() {
                handler(&message);
            }
        })
        .map_err(|error| ServiceError::Failed(error.to_string()))?;
    Ok(())
}

pub(crate) fn signal_rule(sender: &'static str, path: &str, interface: &'static str, member: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(sender)?
        .path(path.to_owned())?
        .interface(interface)?
        .member(member)?
        .build())
}

pub(crate) fn property<T: TryFrom<OwnedValue>>(
    connection: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
    name: &str,
) -> ServiceResult<T> {
    let reply = connection
        .call_method(Some(destination), path, Some(PROPERTIES), "Get", &(interface, name))
        .map_err(dbus_error)?;
    let value: OwnedValue = reply.body().deserialize().map_err(dbus_error)?;
    T::try_from(value).map_err(|_| ServiceError::Failed(format!("{interface}.{name} has an unexpected type")))
}

pub(crate) fn sleep_event(start: bool) -> SessionEvent {
    if start { SessionEvent::WillSleep } else { SessionEvent::DidWake }
}

pub(crate) fn locked_hint(changed: &HashMap<String, OwnedValue>) -> Option<bool> {
    changed.get("LockedHint").and_then(|value| bool::try_from(value.clone()).ok())
}

/// Lock state from logind and network state from the desktop portal's network monitor, over
/// D-Bus. Without a logind session for this process, the session reads as unlocked and no lock
/// events arrive; without the portal, the network reads as online. No Linux service reports
/// that the screens slept, so `ScreensSlept` and `ScreensWoke` never arrive. Its listener
/// threads live as long as the process.
pub struct SystemSessionMonitor {
    state: Arc<SessionState>,
}

impl SystemSessionMonitor {
    pub fn start() -> ServiceResult<Self> {
        let system = Connection::system().map_err(dbus_error)?;
        let session_bus = Connection::session().ok();
        let session = Self::session_path(&system);
        let locked = session
            .as_ref()
            .and_then(|path| property::<bool>(&system, LOGIN1, path.as_str(), LOGIN1_SESSION, "LockedHint").ok())
            .unwrap_or(false);
        let online = session_bus.as_ref().and_then(Self::network_available).unwrap_or(true);
        let state = Arc::new(SessionState::new(locked, online));

        let sleeping = state.clone();
        let rule = signal_rule(LOGIN1, LOGIN1_PATH, LOGIN1_MANAGER, "PrepareForSleep").map_err(dbus_error)?;
        watch_signals(&system, rule, move |message| {
            if let Ok((start,)) = message.body().deserialize::<(bool,)>() {
                sleeping.report(sleep_event(start));
            }
        })?;

        if let Some(path) = session {
            let locking = state.clone();
            let rule = MatchRule::builder()
                .msg_type(MessageType::Signal)
                .sender(LOGIN1)
                .and_then(|rule| rule.path(path.as_str().to_owned()))
                .and_then(|rule| rule.interface(PROPERTIES))
                .and_then(|rule| rule.member("PropertiesChanged"))
                .and_then(|rule| rule.arg(0, LOGIN1_SESSION))
                .map_err(dbus_error)?
                .build();
            watch_signals(&system, rule, move |message| {
                let Ok((_, changed, _)) = message.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                else {
                    return;
                };
                if let Some(locked) = locked_hint(&changed) {
                    locking.report(if locked { SessionEvent::Locked } else { SessionEvent::Unlocked });
                }
            })?;
        }

        if let Some(bus) = session_bus.filter(|bus| Self::network_available(bus).is_some()) {
            let networking = state.clone();
            let rule = signal_rule(PORTAL, PORTAL_PATH, NETWORK_MONITOR, "changed").map_err(dbus_error)?;
            let watcher = bus.clone();
            watch_signals(&bus, rule, move |_| {
                if let Some(online) = Self::network_available(&watcher) {
                    networking.report(SessionEvent::Online(online));
                }
            })?;
        }
        Ok(Self { state })
    }

    fn session_path(system: &Connection) -> Option<OwnedObjectPath> {
        let by_pid = system
            .call_method(Some(LOGIN1), LOGIN1_PATH, Some(LOGIN1_MANAGER), "GetSessionByPID", &(std::process::id(),))
            .ok()
            .and_then(|reply| reply.body().deserialize::<OwnedObjectPath>().ok());
        by_pid.or_else(|| {
            let id = std::env::var("XDG_SESSION_ID").ok()?;
            system
                .call_method(Some(LOGIN1), LOGIN1_PATH, Some(LOGIN1_MANAGER), "GetSession", &(id,))
                .ok()?
                .body()
                .deserialize::<OwnedObjectPath>()
                .ok()
        })
    }

    fn network_available(bus: &Connection) -> Option<bool> {
        bus.call_method(Some(PORTAL), PORTAL_PATH, Some(NETWORK_MONITOR), "GetAvailable", &())
            .ok()?
            .body()
            .deserialize::<bool>()
            .ok()
    }
}

impl SessionMonitor for SystemSessionMonitor {
    fn is_locked(&self) -> bool {
        self.state.locked()
    }

    fn is_online(&self) -> bool {
        self.state.online()
    }

    fn events(&self) -> Events<SessionEvent> {
        self.state.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use zbus::zvariant::Value;

    use super::*;

    #[test]
    fn logind_signals_map_to_session_events() {
        assert_eq!(sleep_event(true), SessionEvent::WillSleep);
        assert_eq!(sleep_event(false), SessionEvent::DidWake);
        let mut changed = HashMap::new();
        assert_eq!(locked_hint(&changed), None);
        changed.insert("LockedHint".to_owned(), OwnedValue::try_from(Value::from(true)).unwrap());
        assert_eq!(locked_hint(&changed), Some(true));
        changed.insert("LockedHint".to_owned(), OwnedValue::try_from(Value::from(false)).unwrap());
        assert_eq!(locked_hint(&changed), Some(false));
    }

    #[test]
    fn a_missing_service_is_not_available_and_other_errors_fail() {
        let unknown = zbus::fdo::Error::ServiceUnknown("org.freedesktop.Notifications".into());
        assert!(matches!(dbus_error(zbus::Error::FDO(Box::new(unknown))), ServiceError::NotAvailable(_)));
        assert!(matches!(dbus_error(zbus::Error::Address("nope".into())), ServiceError::NotAvailable(_)));
        assert!(matches!(dbus_error(zbus::Error::Failure("broken".into())), ServiceError::Failed(_)));
    }
}
