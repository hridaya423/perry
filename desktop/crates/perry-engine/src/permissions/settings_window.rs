//! `SettingsWindowTracker`: follows the system settings window so the helper card can dock to it.
//! Frames use screen coordinates with a top-left origin.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use perry_platform::geometry::Rect;
use tokio::task::JoinHandle;
use tokio::time::Instant;

pub const GONE_AFTER: Duration = Duration::from_millis(500);
const TICK: Duration = Duration::from_micros(16_667);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingsWindowSnapshot {
    pub id: u64,
    pub frame: Rect,
}

pub type Locate = Rc<dyn Fn() -> Option<SettingsWindowSnapshot>>;

const SETTINGS_APPS: [&str; 6] = [
    "systemsettings.exe",
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
    "org.gnome.settings",
    "gnome-control-center",
    "org.kde.systemsettings",
    "systemsettings",
];

/// `SettingsWindowTracker.locate()`: the frontmost on-screen window of the system's settings app
/// (Windows Settings, GNOME Settings or KDE System Settings).
pub fn system_settings_window(windows: &[perry_platform::workspace::Window]) -> Option<SettingsWindowSnapshot> {
    windows
        .iter()
        .filter(|window| {
            let id = window.app.id.trim_end_matches(".desktop").to_ascii_lowercase();
            window.is_on_screen
                && (SETTINGS_APPS.contains(&id.as_str())
                    || (id == "applicationframehost.exe" && window.title.eq_ignore_ascii_case("settings")))
        })
        .min_by_key(|window| window.z)
        .map(|window| SettingsWindowSnapshot { id: window.id, frame: window.frame })
}

/// Main actor only.
pub struct SettingsWindowTracker {
    locate: Locate,
    on_change: RefCell<Rc<dyn Fn(SettingsWindowSnapshot)>>,
    on_gone: RefCell<Rc<dyn Fn()>>,
    last: Cell<Option<SettingsWindowSnapshot>>,
    missing_since: Cell<Option<Instant>>,
    timer: RefCell<Option<JoinHandle<()>>>,
    this: Weak<Self>,
}

impl SettingsWindowTracker {
    pub fn new(locate: Locate) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            locate,
            on_change: RefCell::new(Rc::new(|_| {})),
            on_gone: RefCell::new(Rc::new(|| {})),
            last: Cell::new(None),
            missing_since: Cell::new(None),
            timer: RefCell::new(None),
            this: this.clone(),
        })
    }

    pub fn set_on_change(&self, on_change: impl Fn(SettingsWindowSnapshot) + 'static) {
        *self.on_change.borrow_mut() = Rc::new(on_change);
    }

    pub fn set_on_gone(&self, on_gone: impl Fn() + 'static) {
        *self.on_gone.borrow_mut() = Rc::new(on_gone);
    }

    pub fn start(&self) {
        if self.timer.borrow().is_some() {
            return;
        }
        let weak = self.this.clone();
        *self.timer.borrow_mut() = Some(tokio::task::spawn_local(async move {
            let mut interval = tokio::time::interval(TICK);
            loop {
                interval.tick().await;
                let Some(this) = weak.upgrade() else { return };
                this.tick(Instant::now());
            }
        }));
    }

    pub fn stop(&self) {
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.abort();
        }
        self.last.set(None);
        self.missing_since.set(None);
    }

    pub fn tick(&self, now: Instant) {
        if let Some(snapshot) = (self.locate)() {
            self.missing_since.set(None);
            if Some(snapshot) != self.last.get() {
                self.last.set(Some(snapshot));
                let on_change = self.on_change.borrow().clone();
                on_change(snapshot);
            }
            return;
        }
        if self.last.get().is_none() {
            return;
        }
        let since = self.missing_since.get().unwrap_or(now);
        self.missing_since.set(Some(since));
        if now.duration_since(since) >= GONE_AFTER {
            self.last.set(None);
            self.missing_since.set(None);
            let on_gone = self.on_gone.borrow().clone();
            on_gone();
        }
    }

    pub async fn wait_for_stable_frame(&self, budget: Duration) -> Option<SettingsWindowSnapshot> {
        let deadline = Instant::now() + budget;
        let mut previous = None;
        while Instant::now() < deadline {
            let current = (self.locate)();
            if current.is_some() && current == previous {
                return current;
            }
            previous = current;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        previous
    }

    /// The helper card's frame along the bottom of the settings window, right of its sidebar.
    pub fn dock_frame(settings: Rect, visible: Rect, card_height: f64) -> Rect {
        let inset = 16.0;
        let sidebar = (settings.width * 0.31).clamp(215.0, 360.0);
        let min_x = (settings.min_x() + sidebar + inset).max(visible.min_x() + inset);
        let max_x = (settings.max_x() - inset).min(visible.max_x() - inset);
        let y = settings.max_y().min(visible.max_y()) - inset - card_height;
        Rect::new(min_x, y, (max_x - min_x).max(280.0), card_height)
    }
}

impl Drop for SettingsWindowTracker {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.get_mut().take() {
            timer.abort();
        }
    }
}
