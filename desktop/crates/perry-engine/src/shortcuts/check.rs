//! `ShortcutCheck`: "Try it" in Shortcuts settings. The next talk hold is
//! taken as proof that Perry hears the keys in other apps, and starts no turn.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

pub use perry_contract::state::settings::ShortcutCheckResult;
use tokio::task::JoinHandle;

/// `KeyEventSource.Capture`: how the key hook listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// Every key in every app.
    EventTap,
    /// Only keys Perry's own windows get.
    FallbackMonitors,
}

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

type OnChange = Box<dyn Fn(ShortcutCheckResult)>;

#[derive(Default)]
struct Inner {
    result: RefCell<ShortcutCheckResult>,
    timeout: RefCell<Option<JoinHandle<()>>>,
    on_change: RefCell<Option<OnChange>>,
}

/// Runs on the main actor.
#[derive(Clone, Default)]
pub struct ShortcutCheck {
    inner: Rc<Inner>,
}

impl ShortcutCheck {
    pub fn set_on_change(&self, on_change: impl Fn(ShortcutCheckResult) + 'static) {
        *self.inner.on_change.borrow_mut() = Some(Box::new(on_change));
    }

    pub fn result(&self) -> ShortcutCheckResult {
        *self.inner.result.borrow()
    }

    fn set(&self, result: ShortcutCheckResult) {
        *self.inner.result.borrow_mut() = result;
        if let Some(on_change) = self.inner.on_change.borrow().as_ref() {
            on_change(result);
        }
    }

    fn cancel_timeout(&self) {
        if let Some(timeout) = self.inner.timeout.borrow_mut().take() {
            timeout.abort();
        }
    }

    pub fn begin(&self, capture_mode: Option<Capture>, timeout_after: Duration) {
        self.cancel_timeout();
        if capture_mode != Some(Capture::EventTap) {
            self.set(ShortcutCheckResult::NeedsInputMonitoring);
            return;
        }
        self.set(ShortcutCheckResult::Listening);
        let weak = Rc::downgrade(&self.inner);
        let timeout = tokio::task::spawn_local(async move {
            tokio::time::sleep(timeout_after).await;
            let Some(inner) = weak.upgrade() else { return };
            let check = Self { inner };
            if check.result() == ShortcutCheckResult::Listening {
                check.set(ShortcutCheckResult::Idle);
            }
        });
        *self.inner.timeout.borrow_mut() = Some(timeout);
    }

    pub fn cancel(&self) {
        self.cancel_timeout();
        self.set(ShortcutCheckResult::Idle);
    }

    /// The talk hold calls this first; `true` means the hold was the check's.
    pub fn intercept(&self) -> bool {
        if self.result() != ShortcutCheckResult::Listening {
            return false;
        }
        self.cancel_timeout();
        self.set(ShortcutCheckResult::Heard);
        true
    }
}
