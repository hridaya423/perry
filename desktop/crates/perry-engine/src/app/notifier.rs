//! `SystemNotifier`: task notifications through the system's notification service, with
//! Approve and Deny on a background approval.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use perry_core::task_id::TaskId;
use perry_guide::task_notification::{Notifying, TaskNotification, TaskNotificationKind};
use perry_platform::notifier::{Notification, NotificationAction, NotificationResponse, Notifier};
use perry_runtimes::BoxFuture;
use uuid::Uuid;

pub const APPROVE_ACTION: &str = "perry.background.approve";
pub const DENY_ACTION: &str = "perry.background.deny";

/// What the person asked for by answering a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationReply {
    Approve { task_id: TaskId, action_id: String, revision: Uuid },
    Deny { task_id: TaskId, revision: Uuid },
    Open,
}

#[derive(Clone)]
struct Posted {
    task_id: Option<TaskId>,
    action_id: Option<String>,
    revision: Option<Uuid>,
}

pub struct SystemNotifier {
    service: Arc<dyn Notifier>,
    posted: Mutex<HashMap<String, Posted>>,
}

impl SystemNotifier {
    pub fn new(service: Arc<dyn Notifier>) -> Self {
        Self { service, posted: Mutex::new(HashMap::new()) }
    }

    /// `requestAuthorization()`. Windows and Linux ask nothing before the first notification.
    pub fn request_authorization(&self) -> bool {
        true
    }

    pub fn post(&self, notification: &TaskNotification) {
        let id = perry_core::uuid_string(Uuid::new_v4());
        let actions = if notification.kind == TaskNotificationKind::NeedsConfirmation {
            vec![
                NotificationAction { id: APPROVE_ACTION.into(), title: "Approve".into() },
                NotificationAction { id: DENY_ACTION.into(), title: "Deny".into() },
            ]
        } else {
            Vec::new()
        };
        let posted = Posted {
            task_id: notification.task_id.clone(),
            action_id: notification.action_id.clone(),
            revision: notification.task_revision,
        };
        let request = Notification {
            id: id.clone(),
            title: notification.title.clone(),
            body: notification.body.clone(),
            actions,
        };
        if self.service.post(request).is_ok() {
            self.posted.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(id, posted);
        }
    }

    /// `userNotificationCenter(_:didReceive:)`.
    pub fn reply(&self, response: &NotificationResponse) -> NotificationReply {
        let posted =
            self.posted.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&response.notification_id);
        let Some(posted) = posted else { return NotificationReply::Open };
        match response.action_id.as_deref() {
            Some(APPROVE_ACTION) => match (posted.task_id, posted.action_id, posted.revision) {
                (Some(task_id), Some(action_id), Some(revision)) => {
                    NotificationReply::Approve { task_id, action_id, revision }
                }
                _ => NotificationReply::Open,
            },
            Some(DENY_ACTION) => match (posted.task_id, posted.revision) {
                (Some(task_id), Some(revision)) => NotificationReply::Deny { task_id, revision },
                _ => NotificationReply::Open,
            },
            _ => NotificationReply::Open,
        }
    }

    pub fn responses(&self) -> perry_platform::service::Events<NotificationResponse> {
        self.service.responses()
    }
}

impl Notifying for SystemNotifier {
    fn deliver(&self, notification: TaskNotification) -> BoxFuture<'_, ()> {
        self.post(&notification);
        Box::pin(async {})
    }
}
