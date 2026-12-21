//! `ClickAdvanceObserver`: every left click on the desktop, for the guide to check against the
//! highlighted control.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use perry_platform::geometry::Point;
use perry_platform::input::{InputEvent, InputKind, InputMonitor, PointerEventKind};
use tokio::task::JoinHandle;

pub struct ClickAdvanceObserver {
    input: Arc<dyn InputMonitor>,
    on_click: Rc<dyn Fn(Point)>,
    watch: RefCell<Option<JoinHandle<()>>>,
}

impl ClickAdvanceObserver {
    pub fn new(input: Arc<dyn InputMonitor>, on_click: Rc<dyn Fn(Point)>) -> Self {
        Self { input, on_click, watch: RefCell::new(None) }
    }

    pub fn is_running(&self) -> bool {
        self.watch.borrow().is_some()
    }

    pub fn start(&self) {
        if self.is_running() {
            return;
        }
        let Ok(mut events) = self.input.subscribe(InputKind::Pointer) else { return };
        let on_click = self.on_click.clone();
        *self.watch.borrow_mut() = Some(tokio::task::spawn_local(async move {
            while let Some(event) = events.recv().await {
                if let InputEvent::Pointer(pointer) = event
                    && pointer.kind == PointerEventKind::LeftDown
                    && !pointer.on_own_window
                {
                    on_click(pointer.location);
                }
            }
        }));
    }

    pub fn stop(&self) {
        if let Some(watch) = self.watch.borrow_mut().take() {
            watch.abort();
        }
    }
}
