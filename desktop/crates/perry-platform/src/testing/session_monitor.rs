use std::sync::Mutex;

use crate::service::Events;
use crate::session_monitor::{SessionEvent, SessionMonitor};
use crate::testing::events::EventSource;

/// Tracks lock and network state from the events a test sends.
#[derive(Debug)]
pub struct ScriptedSessionMonitor {
    state: Mutex<(bool, bool)>,
    source: EventSource<SessionEvent>,
}

impl Default for ScriptedSessionMonitor {
    fn default() -> Self {
        Self { state: Mutex::new((false, true)), source: EventSource::default() }
    }
}

impl ScriptedSessionMonitor {
    pub fn send(&self, event: SessionEvent) {
        {
            let mut state = self.state.lock().unwrap();
            match event {
                SessionEvent::Locked => state.0 = true,
                SessionEvent::Unlocked => state.0 = false,
                SessionEvent::Online(online) => state.1 = online,
                _ => {}
            }
        }
        self.source.send(event);
    }
}

impl SessionMonitor for ScriptedSessionMonitor {
    fn is_locked(&self) -> bool {
        self.state.lock().unwrap().0
    }

    fn is_online(&self) -> bool {
        self.state.lock().unwrap().1
    }

    fn events(&self) -> Events<SessionEvent> {
        self.source.subscribe()
    }
}
