//! The engine's overlay state, shared on the main actor. Every mutable borrow marks it changed,
//! so the engine can publish the `overlay` slice that the shell's `OverlayHost` draws.

use std::cell::{Ref, RefCell, RefMut};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use perry_overlay::state::OverlayState;
use tokio::sync::Notify;

#[derive(Default)]
pub struct SharedOverlay {
    state: RefCell<OverlayState>,
    changed: Notify,
}

pub struct OverlayGuard<'a> {
    state: RefMut<'a, OverlayState>,
    changed: &'a Notify,
}

impl SharedOverlay {
    pub fn shared() -> Rc<Self> {
        Rc::new(Self::default())
    }

    pub fn borrow(&self) -> Ref<'_, OverlayState> {
        self.state.borrow()
    }

    pub fn borrow_mut(&self) -> OverlayGuard<'_> {
        OverlayGuard { state: self.state.borrow_mut(), changed: &self.changed }
    }

    /// Waits until a mutable borrow since the last wait has ended.
    pub async fn changed(&self) {
        self.changed.notified().await;
    }
}

impl Deref for OverlayGuard<'_> {
    type Target = OverlayState;

    fn deref(&self) -> &OverlayState {
        &self.state
    }
}

impl DerefMut for OverlayGuard<'_> {
    fn deref_mut(&mut self) -> &mut OverlayState {
        &mut self.state
    }
}

impl Drop for OverlayGuard<'_> {
    fn drop(&mut self) {
        self.changed.notify_one();
    }
}
