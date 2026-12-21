//! System notifications, in place of `UNUserNotificationCenter`.

use crate::service::{Events, ServiceResult};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, test))]
mod toast;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemNotifier;
#[cfg(windows)]
pub use windows::SystemNotifier;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationAction {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub id: String,
    pub title: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationResponse {
    pub notification_id: String,
    /// `None` when the person clicked the notification itself.
    pub action_id: Option<String>,
}

pub trait Notifier: Send + Sync {
    fn post(&self, notification: Notification) -> ServiceResult<()>;
    fn responses(&self) -> Events<NotificationResponse>;
}
