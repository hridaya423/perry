//! `SpatialInputMonitor`: the ⌥⌘ circle-to-ask gesture (Alt+Win on Windows,
//! Alt+Super on Linux). It only observes the pointer: a click without both
//! modifiers is never drawn, kept or held back from the app under it.
//! Points use the platform's top-left screen coordinates, which are also the
//! accessibility tree's.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use perry_core::trust_guard::WindowContext;
use perry_platform::geometry::{Point, Rect};
use perry_platform::input::{InputEvent, InputKind, InputMonitor, KeyEventKind, PointerEventKind};
use perry_platform::workspace::Workspace;
use tokio::task::JoinHandle;

use crate::shortcuts::modifier_hold::SUBSCRIBE_RETRY;

pub const MAX_POINTS: usize = 240;
const ESCAPE: u16 = 53;
const OPTION_FLAG: u64 = 0x80000;
const COMMAND_FLAG: u64 = 0x100000;

#[derive(Debug, Clone, PartialEq)]
pub struct SpatialSelection {
    pub window: Option<WindowContext>,
    pub rect: Rect,
    pub points: Vec<Point>,
}

impl SpatialSelection {
    pub fn description(&self) -> String {
        format!(
            "x {}, y {}, width {}, height {}",
            self.rect.x as i64, self.rect.y as i64, self.rect.width as i64, self.rect.height as i64
        )
    }
}

pub struct SpatialCallbacks {
    pub on_points_changed: Box<dyn Fn(Vec<Point>)>,
    pub on_selection: Box<dyn Fn(SpatialSelection)>,
    pub on_cancel: Box<dyn Fn()>,
}

#[derive(Default)]
struct State {
    points: Vec<Point>,
    active_window: Option<WindowContext>,
    is_drawing: bool,
}

struct Inner {
    callbacks: SpatialCallbacks,
    workspace: Arc<dyn Workspace>,
    state: RefCell<State>,
    listeners: RefCell<Vec<JoinHandle<()>>>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct SpatialInputMonitor {
    inner: Rc<Inner>,
}

enum Outcome {
    Nothing,
    Points(Vec<Point>),
    Cancel,
    Select(SpatialSelection),
}

impl SpatialInputMonitor {
    pub fn new(workspace: Arc<dyn Workspace>, callbacks: SpatialCallbacks) -> Self {
        Self {
            inner: Rc::new(Inner { callbacks, workspace, state: RefCell::default(), listeners: RefCell::default() }),
        }
    }

    pub fn is_drawing(&self) -> bool {
        self.inner.state.borrow().is_drawing
    }

    /// Listens to the pointer and keys through `input`. A stream that ends
    /// (a hook the system removed) cancels a running stroke and is opened again.
    pub fn start(&self, input: Arc<dyn InputMonitor>) {
        if !self.inner.listeners.borrow().is_empty() {
            return;
        }
        for kind in [InputKind::Pointer, InputKind::Keys] {
            let weak = Rc::downgrade(&self.inner);
            let input = input.clone();
            self.inner.listeners.borrow_mut().push(tokio::task::spawn_local(async move {
                loop {
                    let Ok(mut events) = input.subscribe(kind) else {
                        tokio::time::sleep(SUBSCRIBE_RETRY).await;
                        continue;
                    };
                    while let Some(event) = events.recv().await {
                        let Some(inner) = weak.upgrade() else { return };
                        Self { inner }.handle(event);
                    }
                    let Some(inner) = weak.upgrade() else { return };
                    let monitor = Self { inner };
                    if monitor.is_drawing() {
                        monitor.reset();
                        (monitor.inner.callbacks.on_cancel)();
                    }
                }
            }));
        }
    }

    pub fn stop(&self) {
        for listener in self.inner.listeners.borrow_mut().drain(..) {
            listener.abort();
        }
        self.reset();
    }

    pub fn handle(&self, event: InputEvent) {
        let outcome = match event {
            InputEvent::Key(key) => {
                if key.kind == KeyEventKind::Down && key.key_code == ESCAPE && self.is_drawing() {
                    self.reset();
                    Outcome::Cancel
                } else {
                    Outcome::Nothing
                }
            }
            InputEvent::Pointer(pointer) => match pointer.kind {
                PointerEventKind::LeftDown => {
                    if pointer.modifiers & (OPTION_FLAG | COMMAND_FLAG) != OPTION_FLAG | COMMAND_FLAG {
                        return;
                    }
                    let window = self.inner.workspace.frontmost().map(|app| WindowContext::new(app.id, app.name));
                    let mut state = self.inner.state.borrow_mut();
                    state.is_drawing = true;
                    state.points = vec![pointer.location];
                    state.active_window = window;
                    Outcome::Points(state.points.clone())
                }
                PointerEventKind::LeftDragged => {
                    let mut state = self.inner.state.borrow_mut();
                    if !state.is_drawing {
                        return;
                    }
                    state.points.push(pointer.location);
                    if state.points.len() > MAX_POINTS {
                        let excess = state.points.len() - MAX_POINTS;
                        state.points.drain(..excess);
                    }
                    Outcome::Points(state.points.clone())
                }
                PointerEventKind::LeftUp => {
                    let selection = {
                        let mut state = self.inner.state.borrow_mut();
                        if !state.is_drawing {
                            return;
                        }
                        state.points.push(pointer.location);
                        make_selection(&state.points, state.active_window.clone())
                    };
                    self.reset();
                    selection.map_or(Outcome::Cancel, Outcome::Select)
                }
                _ => Outcome::Nothing,
            },
        };
        let callbacks = &self.inner.callbacks;
        match outcome {
            Outcome::Nothing => {}
            Outcome::Points(points) => (callbacks.on_points_changed)(points),
            Outcome::Cancel => (callbacks.on_cancel)(),
            Outcome::Select(selection) => (callbacks.on_selection)(selection),
        }
    }

    fn reset(&self) {
        *self.inner.state.borrow_mut() = State::default();
        (self.inner.callbacks.on_points_changed)(Vec::new());
    }
}

/// `makeSelection`: a closed loop at least 28 points each way, padded by 8.
pub fn make_selection(points: &[Point], window: Option<WindowContext>) -> Option<SpatialSelection> {
    let (first, last) = (points.first()?, points.last()?);
    if points.len() < 4 {
        return None;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
    for point in points {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x + 1.0);
        max_y = max_y.max(point.y + 1.0);
    }
    let (width, height) = (max_x - min_x, max_y - min_y);
    let closure = (last.x - first.x).hypot(last.y - first.y);
    if width < 28.0 || height < 28.0 || closure > width.max(height) * 0.45 {
        return None;
    }
    Some(SpatialSelection {
        window,
        rect: Rect::new(min_x - 8.0, min_y - 8.0, width + 16.0, height + 16.0),
        points: points.to_vec(),
    })
}
