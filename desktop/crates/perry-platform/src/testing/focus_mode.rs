use std::sync::atomic::{AtomicBool, Ordering};

use crate::focus_mode::FocusMode;

#[derive(Debug, Default)]
pub struct FixedFocusMode(pub AtomicBool);

impl FocusMode for FixedFocusMode {
    fn is_quiet(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}
