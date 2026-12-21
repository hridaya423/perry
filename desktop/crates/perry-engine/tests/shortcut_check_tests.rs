mod shortcuts_support;

use std::cell::RefCell;
use std::rc::Rc;

use perry_engine::shortcuts::check::{Capture, DEFAULT_TIMEOUT, ShortcutCheck, ShortcutCheckResult};
use perry_engine::shortcuts::gesture::ModifierSet as M;
use perry_engine::shortcuts::modifier_hold::{HoldCallbacks, ModifierHoldMonitor};
use shortcuts_support::run;

#[test]
fn test_only_the_event_tap_counts_as_hearing_the_key_everywhere() {
    run(async {
        let check = ShortcutCheck::default();
        check.begin(Some(Capture::FallbackMonitors), DEFAULT_TIMEOUT);
        assert_eq!(check.result(), ShortcutCheckResult::NeedsInputMonitoring);
        assert!(!check.intercept());
        check.begin(None, DEFAULT_TIMEOUT);
        assert_eq!(check.result(), ShortcutCheckResult::NeedsInputMonitoring);
        check.begin(Some(Capture::EventTap), DEFAULT_TIMEOUT);
        assert_eq!(check.result(), ShortcutCheckResult::Listening);
        assert!(check.intercept());
        assert_eq!(check.result(), ShortcutCheckResult::Heard);
        assert!(!check.intercept());
    });
}

#[test]
fn test_the_checked_hold_never_starts_a_talk_turn_and_the_next_one_does() {
    let counts = Rc::new(RefCell::new([0, 0, 0]));
    let count = |index: usize| {
        let counts = counts.clone();
        Box::new(move || counts.borrow_mut()[index] += 1) as Box<dyn Fn()>
    };
    let monitor = ModifierHoldMonitor::new(
        0.0,
        || M::of(&[M::CONTROL, M::OPTION]),
        || M::CONTROL,
        HoldCallbacks {
            on_hold_start: count(0),
            on_hold_commit: Box::new(|| {}),
            on_hold_end: count(1),
            on_hold_cancel: count(2),
            on_hold_tap: Box::new(|| {}),
            on_composer: Box::new(|| {}),
        },
    );
    let intercepts = Rc::new(RefCell::new(1));
    monitor.set_intercept_hold(move || {
        let mut left = intercepts.borrow_mut();
        let intercept = *left > 0;
        *left -= 1;
        intercept
    });
    monitor.handle(1.0, M::of(&[M::CONTROL, M::OPTION]), true, false);
    monitor.handle_key_down();
    monitor.handle(1.6, M::default(), true, false);
    assert_eq!(*counts.borrow(), [0, 0, 0]);
    monitor.handle(2.0, M::of(&[M::CONTROL, M::OPTION]), true, false);
    monitor.handle(2.6, M::default(), true, false);
    assert_eq!(*counts.borrow(), [1, 1, 0]);
}
