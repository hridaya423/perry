use std::sync::Mutex;

use crate::displays::{Display, DisplayEvent, Displays};
use crate::geometry::{Point, Rect};
use crate::service::Events;
use crate::testing::events::EventSource;

#[derive(Debug, Default)]
pub struct FixedDisplays {
    pub displays: Mutex<Vec<Display>>,
    source: EventSource<DisplayEvent>,
}

impl FixedDisplays {
    pub fn new(displays: Vec<Display>) -> Self {
        Self { displays: Mutex::new(displays), source: EventSource::default() }
    }

    /// One 1512 x 982 display at the origin, the size of a 14-inch MacBook Pro.
    pub fn single() -> Self {
        let frame = Rect::new(0.0, 0.0, 1512.0, 982.0);
        Self::new(vec![Display {
            id: "main".into(),
            frame,
            visible_frame: Rect::new(0.0, 0.0, 1512.0, 934.0),
            scale: 2.0,
            has_notch: false,
        }])
    }

    pub fn replace(&self, displays: Vec<Display>) {
        *self.displays.lock().unwrap() = displays;
        self.source.send(DisplayEvent::Changed);
    }
}

impl Displays for FixedDisplays {
    fn list(&self) -> Vec<Display> {
        self.displays.lock().unwrap().clone()
    }

    fn screen_at(&self, point: Point) -> Option<Display> {
        self.displays.lock().unwrap().iter().find(|display| display.frame.contains(point)).cloned()
    }

    fn events(&self) -> Events<DisplayEvent> {
        self.source.subscribe()
    }
}
