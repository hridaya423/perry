use std::sync::Mutex;

use crate::geometry::Point;
use crate::input::{InputEvent, InputKind, InputMonitor};
use crate::service::{Events, ServiceResult};
use crate::testing::events::EventSource;

/// Delivers the events a test sends, to subscribers of the matching kind.
#[derive(Debug, Default)]
pub struct ScriptedInputMonitor {
    keys: EventSource<InputEvent>,
    pointer: EventSource<InputEvent>,
    pub location: Mutex<Option<Point>>,
    pub capturing: Mutex<Vec<bool>>,
}

impl ScriptedInputMonitor {
    pub fn send(&self, event: InputEvent) {
        if let InputEvent::Pointer(pointer) = event {
            *self.location.lock().unwrap() = Some(pointer.location);
        }
        match event {
            InputEvent::Key(_) => self.keys.send(event),
            InputEvent::Pointer(_) => self.pointer.send(event),
        }
    }
}

impl InputMonitor for ScriptedInputMonitor {
    fn subscribe(&self, kind: InputKind) -> ServiceResult<Events<InputEvent>> {
        Ok(match kind {
            InputKind::Keys => self.keys.subscribe(),
            InputKind::Pointer => self.pointer.subscribe(),
        })
    }

    fn pointer_location(&self) -> Option<Point> {
        *self.location.lock().unwrap()
    }

    fn capture_keys(&self, capture: bool) -> ServiceResult<()> {
        self.capturing.lock().unwrap().push(capture);
        Ok(())
    }
}
