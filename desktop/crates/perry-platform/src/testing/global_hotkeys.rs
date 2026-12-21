use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::global_hotkeys::{Chord, GlobalHotkeys, HotkeyEvent};
use crate::service::{Events, ServiceError, ServiceResult};
use crate::testing::events::EventSource;

/// Keeps registrations in a map and refuses chords listed in `taken`.
#[derive(Debug, Default)]
pub struct MemoryGlobalHotkeys {
    pub registered: Mutex<BTreeMap<String, Chord>>,
    pub taken: Vec<Chord>,
    source: EventSource<HotkeyEvent>,
}

impl MemoryGlobalHotkeys {
    pub fn press(&self, id: &str) {
        self.source.send(HotkeyEvent::Activated(id.into()));
    }

    pub fn release(&self, id: &str) {
        self.source.send(HotkeyEvent::Deactivated(id.into()));
    }
}

impl GlobalHotkeys for MemoryGlobalHotkeys {
    fn register(&self, id: &str, chord: Chord) -> ServiceResult<()> {
        if self.taken.contains(&chord) {
            return Err(ServiceError::Denied(format!("{chord:?} is taken by another app")));
        }
        self.registered.lock().unwrap().insert(id.into(), chord);
        Ok(())
    }

    fn unregister(&self, id: &str) {
        self.registered.lock().unwrap().remove(id);
    }

    fn events(&self) -> Events<HotkeyEvent> {
        self.source.subscribe()
    }
}
