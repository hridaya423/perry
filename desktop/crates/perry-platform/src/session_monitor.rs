//! Lock, sleep and network state, in place of `NSWorkspace` and distributed notifications.

use std::sync::Mutex;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::service::Events;

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemSessionMonitor;
#[cfg(windows)]
pub use windows::SystemSessionMonitor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEvent {
    WillSleep,
    DidWake,
    Locked,
    Unlocked,
    ScreensSlept,
    ScreensWoke,
    Online(bool),
}

pub trait SessionMonitor: Send + Sync {
    fn is_locked(&self) -> bool;
    fn is_online(&self) -> bool;
    fn events(&self) -> Events<SessionEvent>;
}

#[derive(Debug)]
pub(crate) struct Subscribers<T> {
    senders: Mutex<Vec<UnboundedSender<T>>>,
}

impl<T> Default for Subscribers<T> {
    fn default() -> Self {
        Self { senders: Mutex::new(Vec::new()) }
    }
}

impl<T: Clone> Subscribers<T> {
    pub(crate) fn subscribe(&self) -> Events<T> {
        let (sender, receiver) = unbounded_channel();
        self.senders.lock().unwrap_or_else(|poison| poison.into_inner()).push(sender);
        receiver
    }

    pub(crate) fn send(&self, event: T) {
        self.senders.lock().unwrap_or_else(|poison| poison.into_inner()).retain(|sender| sender.send(event.clone()).is_ok());
    }
}

#[derive(Debug)]
pub(crate) struct SessionState {
    state: Mutex<(bool, bool)>,
    subscribers: Subscribers<SessionEvent>,
}

impl SessionState {
    pub(crate) fn new(locked: bool, online: bool) -> Self {
        Self { state: Mutex::new((locked, online)), subscribers: Subscribers::default() }
    }

    pub(crate) fn report(&self, event: SessionEvent) {
        {
            let mut state = self.state.lock().unwrap_or_else(|poison| poison.into_inner());
            match event {
                SessionEvent::Locked | SessionEvent::Unlocked => {
                    let locked = event == SessionEvent::Locked;
                    if state.0 == locked {
                        return;
                    }
                    state.0 = locked;
                }
                SessionEvent::Online(online) => {
                    if state.1 == online {
                        return;
                    }
                    state.1 = online;
                }
                _ => {}
            }
        }
        self.subscribers.send(event);
    }

    pub(crate) fn locked(&self) -> bool {
        self.state.lock().unwrap_or_else(|poison| poison.into_inner()).0
    }

    pub(crate) fn online(&self) -> bool {
        self.state.lock().unwrap_or_else(|poison| poison.into_inner()).1
    }

    pub(crate) fn subscribe(&self) -> Events<SessionEvent> {
        self.subscribers.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_states_are_reported_once_and_tracked() {
        let state = SessionState::new(false, true);
        let mut events = state.subscribe();
        state.report(SessionEvent::Unlocked);
        state.report(SessionEvent::Locked);
        state.report(SessionEvent::Locked);
        state.report(SessionEvent::Online(true));
        state.report(SessionEvent::Online(false));
        state.report(SessionEvent::WillSleep);
        state.report(SessionEvent::WillSleep);
        assert!(state.locked());
        assert!(!state.online());
        let mut seen = Vec::new();
        while let Ok(event) = events.try_recv() {
            seen.push(event);
        }
        assert_eq!(
            seen,
            [SessionEvent::Locked, SessionEvent::Online(false), SessionEvent::WillSleep, SessionEvent::WillSleep]
        );
    }
}
