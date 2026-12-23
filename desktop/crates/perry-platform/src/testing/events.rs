use std::sync::Mutex;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::service::Events;

/// Hands out receivers and sends each event to every live one, in order.
#[derive(Debug)]
pub struct EventSource<T> {
    senders: Mutex<Vec<UnboundedSender<T>>>,
}

impl<T> Default for EventSource<T> {
    fn default() -> Self {
        Self { senders: Mutex::new(Vec::new()) }
    }
}

impl<T: Clone> EventSource<T> {
    pub fn subscribe(&self) -> Events<T> {
        let (sender, receiver) = unbounded_channel();
        self.senders.lock().unwrap().push(sender);
        receiver
    }

    pub fn send(&self, event: T) {
        self.senders.lock().unwrap().retain(|sender| sender.send(event.clone()).is_ok());
    }

    pub fn subscribers(&self) -> usize {
        self.senders.lock().unwrap().iter().filter(|sender| !sender.is_closed()).count()
    }
}
