//! `SpatialSelectionController`: draws the circle-to-ask stroke, keeps the
//! selected area, and names what is inside it from the accessibility tree.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use perry_drivers::models::screen::{ScreenTargetHint, ScreenWorkerScope};
use perry_guide::ax_models::AXSnapshot;
use perry_platform::geometry::{Point, Rect};
use perry_platform::input::InputMonitor;
use perry_platform::workspace::Workspace;
use tokio::task::JoinHandle;

use super::spatial_input::{SpatialCallbacks, SpatialInputMonitor, SpatialSelection};
use crate::agent::worker_lease::{ScreenWorkers, with_worker};

pub const CANCELLED_STATUS: &str = if cfg!(target_os = "macos") {
    "Circle a window with ⌥⌘ and drag."
} else if cfg!(windows) {
    "Circle a window with Alt+Win and drag."
} else {
    "Circle a window with Alt+Super and drag."
};
pub const SELECTED_STATUS: &str = "Area selected. Tell Perry what to do there.";

pub type TargetHint = Rc<dyn Fn() -> Pin<Box<dyn Future<Output = ScreenTargetHint>>>>;

pub struct SelectionServices {
    pub overlay: Rc<crate::overlay_cell::SharedOverlay>,
    pub workers: Arc<dyn ScreenWorkers>,
    pub workspace: Arc<dyn Workspace>,
    pub target_hint: TargetHint,
    pub speak: Rc<dyn Fn(String)>,
    pub set_status: Rc<dyn Fn(String)>,
}

struct Inner {
    services: SelectionServices,
    describe_task: RefCell<Option<JoinHandle<()>>>,
    selection: RefCell<Option<SpatialSelection>>,
    monitor: RefCell<Option<SpatialInputMonitor>>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct SpatialSelectionController {
    inner: Rc<Inner>,
}

impl SpatialSelectionController {
    pub fn new(services: SelectionServices) -> Self {
        let controller = Self {
            inner: Rc::new(Inner {
                services,
                describe_task: RefCell::new(None),
                selection: RefCell::new(None),
                monitor: RefCell::new(None),
            }),
        };
        let (points, selected, cancelled) =
            (Rc::downgrade(&controller.inner), Rc::downgrade(&controller.inner), Rc::downgrade(&controller.inner));
        let monitor = SpatialInputMonitor::new(
            controller.inner.services.workspace.clone(),
            SpatialCallbacks {
                on_points_changed: Box::new(move |stroke| {
                    if let Some(inner) = points.upgrade() {
                        Self { inner }.show_stroke(stroke);
                    }
                }),
                on_selection: Box::new(move |selection| {
                    if let Some(inner) = selected.upgrade() {
                        Self { inner }.select(selection);
                    }
                }),
                on_cancel: Box::new(move || {
                    if let Some(inner) = cancelled.upgrade() {
                        Self { inner }.cancel_selection();
                    }
                }),
            },
        );
        *controller.inner.monitor.borrow_mut() = Some(monitor);
        controller
    }

    pub fn monitor(&self) -> SpatialInputMonitor {
        self.inner.monitor.borrow().clone().unwrap()
    }

    pub fn start_monitoring(&self, input: Arc<dyn InputMonitor>) {
        self.monitor().start(input);
    }

    pub fn stop_monitoring(&self) {
        self.monitor().stop();
    }

    pub fn selection(&self) -> Option<SpatialSelection> {
        self.inner.selection.borrow().clone()
    }

    pub fn clear_selection(&self) {
        *self.inner.selection.borrow_mut() = None;
    }

    /// Stops naming the area; nothing is said for it afterwards.
    pub fn cancel_description(&self) {
        if let Some(task) = self.inner.describe_task.borrow_mut().take() {
            task.abort();
        }
    }

    pub async fn join_description(&self) {
        let task = self.inner.describe_task.borrow_mut().take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    fn show_stroke(&self, points: Vec<Point>) {
        let mut overlay = self.inner.services.overlay.borrow_mut();
        if points.is_empty() {
            overlay.circle_snapped_rect = None;
            overlay.circle_snap_label = None;
        }
        overlay.circle_live_points = points;
    }

    fn cancel_selection(&self) {
        self.cancel_description();
        {
            let mut overlay = self.inner.services.overlay.borrow_mut();
            overlay.circle_live_points.clear();
            overlay.circle_snapped_rect = None;
            overlay.circle_snap_label = None;
        }
        *self.inner.selection.borrow_mut() = None;
        (self.inner.services.set_status)(CANCELLED_STATUS.into());
    }

    fn select(&self, selection: SpatialSelection) {
        {
            let mut overlay = self.inner.services.overlay.borrow_mut();
            overlay.circle_live_points = selection.points.clone();
            overlay.circle_snapped_rect = Some(selection.rect);
        }
        *self.inner.selection.borrow_mut() = Some(selection.clone());
        (self.inner.services.set_status)(SELECTED_STATUS.into());
        self.cancel_description();
        let weak = Rc::downgrade(&self.inner);
        let task = tokio::task::spawn_local(async move {
            let Some(inner) = weak.upgrade() else { return };
            Self { inner }.describe(&selection).await;
        });
        *self.inner.describe_task.borrow_mut() = Some(task);
    }

    async fn describe(&self, selection: &SpatialSelection) {
        let services = &self.inner.services;
        let target_hint = services.target_hint.clone();
        let snapshot = with_worker(
            services.workers.as_ref(),
            ScreenWorkerScope::Dictation,
            BTreeSet::new(),
            |worker| async move {
                let hint = target_hint().await;
                let capture =
                    worker.capture(Some(&hint), true).await.map_err(crate::agent::worker_lease::worker_error)?;
                Ok(capture.accessibility_snapshot_model)
            },
        )
        .await
        .ok()
        .flatten();
        let label = label(selection.rect, snapshot.as_ref());
        services.overlay.borrow_mut().circle_snap_label = label.clone();
        (services.speak)(match label {
            Some(label) => format!("I have {label}."),
            None => "I have the area you circled.".into(),
        });
    }
}

fn intersects(a: Rect, b: Rect) -> bool {
    a.min_x() <= b.max_x() && b.min_x() <= a.max_x() && a.min_y() <= b.max_y() && b.min_y() <= a.max_y()
}

/// `label(for:snapshot:)`: up to three named controls inside the area, else the window title.
pub fn label(ax_rect: Rect, snapshot: Option<&AXSnapshot>) -> Option<String> {
    let snapshot = snapshot?;
    let names: Vec<String> = snapshot
        .actionable_elements()
        .into_iter()
        .filter(|element| {
            let frame = element.frame;
            intersects(Rect::new(frame.x, frame.y, frame.width, frame.height), ax_rect)
        })
        .take(3)
        .filter_map(|element| element.label.clone())
        .collect();
    if names.is_empty() {
        return (!snapshot.window_title.is_empty()).then(|| snapshot.window_title.clone());
    }
    Some(names.join(", "))
}
