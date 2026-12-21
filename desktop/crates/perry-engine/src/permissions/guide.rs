//! `PermissionGuideCoordinator`: opens the settings page for one permission, shows the helper
//! card beside it and waits until the permission is granted or the person closes the card.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use perry_contract::state::permission_guide::{HelperPhase, PermissionGuideSlice};
use perry_platform::geometry::Rect;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::permissions::grant_monitor::{GrantMonitor, GrantStatus, PrivacyPane};
use crate::permissions::settings_window::{SettingsWindowSnapshot, SettingsWindowTracker};

pub const CARD_WIDTH: f64 = 420.0;
pub const CARD_HEIGHT: f64 = 200.0;

/// The helper card's window, as the shell draws it.
#[derive(Clone)]
pub struct Surface {
    pub show: Rc<dyn Fn(Rect)>,
    pub move_to: Rc<dyn Fn(Rect)>,
    pub set_hidden: Rc<dyn Fn(bool)>,
    pub set_dragging: Rc<dyn Fn(bool)>,
    pub close: Rc<dyn Fn()>,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            show: Rc::new(|_| {}),
            move_to: Rc::new(|_| {}),
            set_hidden: Rc::new(|_| {}),
            set_dragging: Rc::new(|_| {}),
            close: Rc::new(|| {}),
        }
    }
}

pub struct PermissionGuideServices {
    pub is_granted: Rc<dyn Fn(PrivacyPane) -> bool>,
    pub open: Rc<dyn Fn(PrivacyPane)>,
    pub can_grant: bool,
    pub tracker: Rc<SettingsWindowTracker>,
    pub monitor: Rc<GrantMonitor>,
    pub visible_frame: Rc<dyn Fn(Option<Rect>) -> Rect>,
    pub relaunch: Rc<dyn Fn()>,
    pub surface: Surface,
    /// Called after every change to the `permission_guide` slice.
    pub changed: Rc<dyn Fn(&PermissionGuideSlice)>,
    pub retry_after: Duration,
    pub granted_hold: Duration,
}

pub fn card_frame(visible: Rect) -> Rect {
    Rect::new(visible.max_x() - CARD_WIDTH - 16.0, visible.max_y() - CARD_HEIGHT - 16.0, CARD_WIDTH, CARD_HEIGHT)
}

fn wrong_location_frame(screen: Rect) -> Rect {
    Rect::new(screen.min_x() + (screen.width - CARD_WIDTH) / 2.0, screen.min_y() + 12.0, CARD_WIDTH, CARD_HEIGHT)
}

struct Inner {
    pane: PrivacyPane,
    services: PermissionGuideServices,
    phase: Cell<HelperPhase>,
    continuation: RefCell<Option<oneshot::Sender<GrantStatus>>>,
    retry_task: RefCell<Option<JoinHandle<()>>>,
    last_status: Cell<GrantStatus>,
    reopens_on_quit: Cell<bool>,
}

/// Main actor only. Clones share one guide.
#[derive(Clone)]
pub struct PermissionGuideCoordinator {
    inner: Rc<Inner>,
}

impl PermissionGuideCoordinator {
    pub fn new(pane: PrivacyPane, services: PermissionGuideServices) -> Self {
        Self {
            inner: Rc::new(Inner {
                pane,
                services,
                phase: Cell::new(HelperPhase::Instruction),
                continuation: RefCell::new(None),
                retry_task: RefCell::new(None),
                last_status: Cell::new(GrantStatus::NotGranted),
                reopens_on_quit: Cell::new(false),
            }),
        }
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    pub fn pane(&self) -> PrivacyPane {
        self.inner.pane
    }

    pub fn phase(&self) -> HelperPhase {
        self.inner.phase.get()
    }

    /// The person granted a permission that takes effect only after Perry restarts.
    pub fn reopens_on_quit(&self) -> bool {
        self.inner.reopens_on_quit.get()
    }

    fn set_phase(&self, phase: HelperPhase) {
        self.inner.phase.set(phase);
        (self.inner.services.changed)(&PermissionGuideSlice { phase: Some(phase) });
    }

    fn surface(&self) -> &Surface {
        &self.inner.services.surface
    }

    fn dock(&self, snapshot: SettingsWindowSnapshot) -> Rect {
        let visible = (self.inner.services.visible_frame)(Some(snapshot.frame));
        SettingsWindowTracker::dock_frame(snapshot.frame, visible, CARD_HEIGHT)
    }

    pub async fn present(&self) -> GrantStatus {
        let services = &self.inner.services;
        if (services.is_granted)(self.inner.pane) {
            return GrantStatus::Granted;
        }
        let (sender, receiver) = oneshot::channel();
        *self.inner.continuation.borrow_mut() = Some(sender);
        if !services.can_grant {
            self.set_phase(HelperPhase::WrongLocation);
            (self.surface().show)(wrong_location_frame((services.visible_frame)(None)));
            return receiver.await.unwrap_or(GrantStatus::NotGranted);
        }
        (services.open)(self.inner.pane);
        let window = services.tracker.wait_for_stable_frame(Duration::from_millis(1200)).await;
        self.set_phase(HelperPhase::Instruction);
        let frame =
            window.map(|window| self.dock(window)).unwrap_or_else(|| card_frame((services.visible_frame)(None)));
        (self.surface().show)(frame);
        let change = self.weak();
        services.tracker.set_on_change(move |snapshot| {
            let Some(this) = Self::upgrade(&change) else { return };
            (this.surface().move_to)(this.dock(snapshot));
            if this.phase() == HelperPhase::SettingsClosed {
                this.set_phase(HelperPhase::Instruction);
            }
        });
        let gone = self.weak();
        services.tracker.set_on_gone(move || {
            let Some(this) = Self::upgrade(&gone).filter(|this| this.phase() != HelperPhase::Granted) else { return };
            this.set_phase(HelperPhase::SettingsClosed);
            (this.surface().set_hidden)(false);
        });
        services.tracker.start();
        let status = self.weak();
        services.monitor.set_on_status(move |current| {
            if let Some(this) = Self::upgrade(&status) {
                this.status_changed(current);
            }
        });
        services.monitor.start(self.inner.pane);
        receiver.await.unwrap_or(GrantStatus::NotGranted)
    }

    fn cancel_retry(&self) {
        if let Some(task) = self.inner.retry_task.borrow_mut().take() {
            task.abort();
        }
    }

    pub fn drag_began(&self) {
        self.cancel_retry();
        (self.surface().set_dragging)(true);
    }

    pub fn drag_ended(&self, accepted: bool) {
        (self.surface().set_dragging)(false);
        if !accepted {
            return;
        }
        (self.surface().set_hidden)(true);
        self.inner.services.monitor.note_dropped();
        let weak = self.weak();
        let retry_after = self.inner.services.retry_after;
        *self.inner.retry_task.borrow_mut() = Some(tokio::task::spawn_local(async move {
            tokio::time::sleep(retry_after).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            if !matches!(this.phase(), HelperPhase::Instruction | HelperPhase::Retry) {
                return;
            }
            this.set_phase(HelperPhase::Retry);
            (this.surface().set_hidden)(false);
        }));
    }

    pub fn reopen_settings(&self) {
        (self.inner.services.open)(self.inner.pane);
    }

    pub fn restart(&self) {
        (self.inner.services.relaunch)();
    }

    pub fn close(&self) {
        self.finish(self.inner.last_status.get());
    }

    fn status_changed(&self, status: GrantStatus) {
        self.inner.last_status.set(status);
        match status {
            GrantStatus::NotGranted => {}
            GrantStatus::NeedsRelaunch => {
                self.inner.reopens_on_quit.set(true);
                self.cancel_retry();
                self.set_phase(HelperPhase::Restart);
                (self.surface().set_hidden)(false);
            }
            GrantStatus::Granted => {
                self.cancel_retry();
                self.set_phase(HelperPhase::Granted);
                (self.surface().set_hidden)(false);
                let weak = self.weak();
                let hold = self.inner.services.granted_hold;
                tokio::task::spawn_local(async move {
                    tokio::time::sleep(hold).await;
                    if let Some(this) = Self::upgrade(&weak) {
                        this.finish(GrantStatus::Granted);
                    }
                });
            }
        }
    }

    pub fn finish(&self, status: GrantStatus) {
        self.cancel_retry();
        self.inner.services.tracker.stop();
        self.inner.services.monitor.stop();
        (self.surface().close)();
        if let Some(continuation) = self.inner.continuation.borrow_mut().take() {
            let _ = continuation.send(status);
        }
        (self.inner.services.changed)(&PermissionGuideSlice { phase: None });
    }
}
