use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use perry_overlay::companion_follower::OverlayPerfProbe;

#[test]
fn test_cursor_tracking_degraded_hook_fires_on_transition_only() {
    let mut probe = OverlayPerfProbe::default();
    let fires = Arc::new(AtomicUsize::new(0));
    let counter = fires.clone();
    probe.on_cursor_tracking_degraded = Some(Box::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));

    probe.mark_cursor_tracking_degraded(false);
    assert_eq!(fires.load(Ordering::SeqCst), 0);
    assert!(!probe.cursor_tracking_degraded());

    probe.mark_cursor_tracking_degraded(true);
    assert_eq!(fires.load(Ordering::SeqCst), 1);
    assert!(probe.cursor_tracking_degraded());

    probe.mark_cursor_tracking_degraded(false);
    assert_eq!(fires.load(Ordering::SeqCst), 1);
    assert!(!probe.cursor_tracking_degraded());
}
