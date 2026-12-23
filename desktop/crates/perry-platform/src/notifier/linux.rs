use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use zbus::blocking::Connection;
use zbus::zvariant::Value;

use super::{Notification, NotificationResponse, Notifier};
use crate::service::{Events, ServiceResult};
use crate::session_monitor::Subscribers;
use crate::session_monitor::linux::{dbus_error, signal_rule, watch_signals};

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
const KEPT: usize = 64;

pub(crate) fn action_list(notification: &Notification) -> Vec<String> {
    let mut actions = vec!["default".to_owned(), String::new()];
    for action in &notification.actions {
        actions.push(action.id.clone());
        actions.push(action.title.clone());
    }
    actions
}

#[derive(Debug, Default)]
pub(crate) struct Posted {
    entries: VecDeque<(u32, String, Vec<String>)>,
}

impl Posted {
    pub(crate) fn remember(&mut self, server_id: u32, notification: &Notification) {
        self.entries.retain(|(id, _, _)| *id != server_id);
        self.entries.push_back((
            server_id,
            notification.id.clone(),
            notification.actions.iter().map(|action| action.id.clone()).collect(),
        ));
        if self.entries.len() > KEPT {
            self.entries.pop_front();
        }
    }

    pub(crate) fn response(&self, server_id: u32, key: &str) -> Option<NotificationResponse> {
        let (_, notification_id, actions) = self.entries.iter().find(|(id, _, _)| *id == server_id)?;
        let action_id = match key {
            "default" => None,
            key if actions.iter().any(|action| action == key) => Some(key.to_owned()),
            _ => return None,
        };
        Some(NotificationResponse { notification_id: notification_id.clone(), action_id })
    }
}

/// Notifications through `org.freedesktop.Notifications` on the session bus. A click arrives as
/// the `default` action; buttons need a server that supports actions (GNOME, KDE).
pub struct SystemNotifier {
    bus: Connection,
    posted: Arc<Mutex<Posted>>,
    subscribers: Arc<Subscribers<NotificationResponse>>,
}

impl SystemNotifier {
    pub fn new() -> ServiceResult<Self> {
        Self::with_connection(Connection::session().map_err(dbus_error)?)
    }

    pub fn with_connection(bus: Connection) -> ServiceResult<Self> {
        let posted = Arc::new(Mutex::new(Posted::default()));
        let subscribers = Arc::new(Subscribers::default());
        let rule = signal_rule(NOTIFICATIONS, NOTIFICATIONS_PATH, NOTIFICATIONS, "ActionInvoked").map_err(dbus_error)?;
        let (watching, delivering) = (posted.clone(), subscribers.clone());
        watch_signals(&bus, rule, move |message| {
            let Ok((server_id, key)) = message.body().deserialize::<(u32, String)>() else { return };
            let response = watching.lock().unwrap_or_else(|poison| poison.into_inner()).response(server_id, &key);
            if let Some(response) = response {
                delivering.send(response);
            }
        })?;
        Ok(Self { bus, posted, subscribers })
    }
}

impl Notifier for SystemNotifier {
    fn post(&self, notification: Notification) -> ServiceResult<()> {
        let hints: HashMap<&str, Value<'_>> = HashMap::new();
        let reply = self
            .bus
            .call_method(
                Some(NOTIFICATIONS),
                NOTIFICATIONS_PATH,
                Some(NOTIFICATIONS),
                "Notify",
                &("Perry", 0u32, "", notification.title.as_str(), notification.body.as_str(), action_list(&notification), hints, -1i32),
            )
            .map_err(dbus_error)?;
        let server_id: u32 = reply.body().deserialize().map_err(dbus_error)?;
        self.posted.lock().unwrap_or_else(|poison| poison.into_inner()).remember(server_id, &notification);
        Ok(())
    }

    fn responses(&self) -> Events<NotificationResponse> {
        self.subscribers.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifier::NotificationAction;

    fn approval(id: &str) -> Notification {
        Notification {
            id: id.into(),
            title: "Approve".into(),
            body: "body".into(),
            actions: vec![NotificationAction { id: "perry.background.approve".into(), title: "Approve".into() }],
        }
    }

    #[test]
    fn actions_start_with_the_default_click() {
        assert_eq!(action_list(&approval("t")), ["default", "", "perry.background.approve", "Approve"]);
    }

    #[test]
    fn only_offered_actions_of_posted_notifications_respond() {
        let mut posted = Posted::default();
        posted.remember(7, &approval("task-1"));
        assert_eq!(
            posted.response(7, "perry.background.approve"),
            Some(NotificationResponse { notification_id: "task-1".into(), action_id: Some("perry.background.approve".into()) })
        );
        assert_eq!(posted.response(7, "default"), Some(NotificationResponse { notification_id: "task-1".into(), action_id: None }));
        assert_eq!(posted.response(7, "perry.background.deny"), None);
        assert_eq!(posted.response(8, "default"), None);
        for server_id in 100..100 + KEPT as u32 {
            posted.remember(server_id, &approval("other"));
        }
        assert_eq!(posted.response(7, "default"), None);
    }
}
