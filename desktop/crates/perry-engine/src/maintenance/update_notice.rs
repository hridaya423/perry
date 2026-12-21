//! `UpdateNoticeController`: says once that Perry updated, and offers updates when a feed exists.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use perry_platform::defaults::Defaults;

use crate::preferences::LAST_SEEN_VERSION;

pub const UPDATED_LINE: &str = "Perry updated. Open What’s new from the menu.";
pub const NO_FEED: &str = "This build does not have a valid HTTPS update feed and EdDSA public key.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdaterAvailability {
    Available,
    Unavailable(String),
}

pub struct UpdateNoticeController {
    defaults: Arc<dyn Defaults>,
    current_version: String,
    has_updater: bool,
    on_present: Rc<dyn Fn()>,
    on_speak: Rc<dyn Fn(&str)>,
    has_started: Cell<bool>,
    has_presented: Cell<bool>,
}

impl UpdateNoticeController {
    pub fn new(
        defaults: Arc<dyn Defaults>,
        current_version: &str,
        has_updater: bool,
        on_present: Rc<dyn Fn()>,
        on_speak: Rc<dyn Fn(&str)>,
    ) -> Self {
        Self {
            defaults,
            current_version: current_version.to_owned(),
            has_updater,
            on_present,
            on_speak,
            has_started: Cell::new(false),
            has_presented: Cell::new(false),
        }
    }

    pub fn availability(&self) -> UpdaterAvailability {
        if self.has_updater { UpdaterAvailability::Available } else { UpdaterAvailability::Unavailable(NO_FEED.into()) }
    }

    /// Records this version as seen; presents the notice when it differs from the last one seen.
    pub fn start(&self) {
        if self.has_started.replace(true) {
            return;
        }
        let previous = LAST_SEEN_VERSION.get(self.defaults.as_ref());
        LAST_SEEN_VERSION.set(self.defaults.as_ref(), Some(self.current_version.clone()));
        if previous.is_some_and(|previous| previous != self.current_version) {
            self.present();
        }
    }

    fn present(&self) {
        if self.has_presented.replace(true) {
            return;
        }
        (self.on_speak)(UPDATED_LINE);
        (self.on_present)();
    }
}
