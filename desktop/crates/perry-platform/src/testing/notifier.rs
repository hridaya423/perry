use std::sync::Mutex;

use crate::notifier::{Notification, NotificationResponse, Notifier};
use crate::service::{Events, ServiceError, ServiceResult};
use crate::testing::events::EventSource;

#[derive(Debug, Default)]
pub struct RecordingNotifier {
    pub denied: bool,
    pub posted: Mutex<Vec<Notification>>,
    source: EventSource<NotificationResponse>,
}

impl RecordingNotifier {
    pub fn respond(&self, response: NotificationResponse) {
        self.source.send(response);
    }
}

impl Notifier for RecordingNotifier {
    fn post(&self, notification: Notification) -> ServiceResult<()> {
        if self.denied {
            return Err(ServiceError::Denied("notifications are off".into()));
        }
        self.posted.lock().unwrap().push(notification);
        Ok(())
    }

    fn responses(&self) -> Events<NotificationResponse> {
        self.source.subscribe()
    }
}
