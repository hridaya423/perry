mod shortcuts_support;

use std::time::Duration;

use perry_engine::shortcuts::gesture::{Gesture, ModifierSet as M};
use shortcuts_support::{CallLog, control_option, monitor, run};

fn flags(control: bool, option: bool) -> M {
    let mut set = M::default();
    if control {
        set = M(set.0 | M::CONTROL.0);
    }
    if option {
        set = M(set.0 | M::OPTION.0);
    }
    set
}

#[test]
fn test_hold_starts_on_control_option_and_ends_on_release() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, true), true, false);
    monitor.handle(1.1, flags(true, true), true, false);
    assert_eq!(log.get().starts, 1);
    monitor.handle(1.4, flags(false, true), true, false);
    assert_eq!(log.get().ends, 1);
    assert_eq!(log.get().cancels, 0);
    assert_eq!(log.get().taps, 0);
}

#[test]
fn test_holding_control_option_command_never_submits_a_talk_turn() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, M::of(&[M::CONTROL, M::OPTION]), true, false);
    monitor.handle(1.05, M::of(&[M::CONTROL, M::OPTION, M::COMMAND]), true, false);
    monitor.handle(1.6, M::default(), true, false);
    assert_eq!(log.get().ends, 0);
    assert_eq!(log.get().cancels, 1);

    let (late, late_log) = shortcuts_support::monitor(0.0, control_option());
    late.handle(2.0, M::COMMAND, true, false);
    late.handle(2.05, M::of(&[M::COMMAND, M::CONTROL, M::OPTION]), true, false);
    late.handle(2.6, M::default(), true, false);
    assert_eq!(late_log.get().starts, 0);
}

#[test]
fn test_a_saved_custom_hold_fires_and_the_default_no_longer_does() {
    let (monitor, log) = monitor(0.0, M::FUNCTION);
    monitor.handle(1.0, M::of(&[M::CONTROL, M::OPTION]), true, false);
    monitor.handle(1.5, M::default(), true, false);
    assert_eq!(log.get().starts, 0);
    monitor.handle(2.0, M::from_event_flags(0x800000), true, false);
    monitor.handle(2.6, M::default(), true, false);
    assert_eq!(log.get().starts, 1);
    assert_eq!(log.get().ends, 1);
}

#[test]
fn test_right_option_is_its_own_hold() {
    let (monitor, log) = monitor(0.0, M::of(&[M::OPTION, M::RIGHT_OPTION]));
    monitor.handle(1.0, M::from_event_flags(0x80000 | 0x20), true, false);
    assert_eq!(log.get().starts, 0);
    monitor.handle(1.1, M::default(), true, false);
    monitor.handle(2.0, M::from_event_flags(0x80000 | 0x40), true, false);
    assert_eq!(log.get().starts, 1);
}

#[test]
fn test_gestures_survive_saving_and_read_the_way_they_are_pressed() {
    let gestures = [
        Gesture::Hold(M::of(&[M::CONTROL, M::OPTION])),
        Gesture::Hold(M::FUNCTION),
        Gesture::Hold(M::of(&[M::OPTION, M::RIGHT_OPTION])),
        Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 49),
        Gesture::DoubleTap(M::CONTROL),
    ];
    for gesture in gestures {
        assert_eq!(Gesture::from_raw(&gesture.raw_value()), Some(gesture), "{}", gesture.raw_value());
    }
    assert_eq!(Gesture::from_raw("hold:"), None);
    assert_eq!(Gesture::from_raw("hold:hyper"), None);
    assert_eq!(Gesture::DEFAULT_TALK.spoken(), "Hold ⌃⌥");
    assert_eq!(Gesture::Hold(M::of(&[M::OPTION, M::RIGHT_OPTION])).spoken(), "Hold right ⌥");
    assert_eq!(Gesture::Hold(M::FUNCTION).spoken(), "Hold fn");
    assert_eq!(Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 49).keys(), "⌥⌘Space");
}

#[test]
fn test_bare_option_or_control_alone_does_not_hold() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, false), true, false);
    monitor.handle(1.1, flags(false, false), true, false);
    monitor.handle(1.2, flags(false, true), true, false);
    assert_eq!(log.get().starts, 0);
    assert_eq!(log.get().ends, 0);
}

#[test]
fn test_key_press_during_hold_cancels_instead_of_submitting() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, true), true, false);
    monitor.handle_key_down();
    monitor.handle(1.4, flags(false, false), true, false);
    assert_eq!(log.get().starts, 1);
    assert_eq!(log.get().cancels, 1);
    assert_eq!(log.get().ends, 0);
}

#[test]
fn test_release_before_commit_cancels() {
    run(async {
        let (monitor, log) = monitor(60.0, control_option());
        monitor.handle(1.0, flags(true, true), true, false);
        monitor.handle(1.3, flags(false, false), true, false);
        let log: CallLog = log.get();
        assert_eq!(log.starts, 1);
        assert_eq!(log.cancels, 1);
        assert_eq!(log.ends, 0);
        assert_eq!(log.commits, 0);
        assert_eq!(log.taps, 0);
    });
}

#[test]
fn test_press_shorter_than250ms_is_a_tap_not_a_send() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, true), true, false);
    monitor.handle(1.2, flags(false, false), true, false);
    let log = log.get();
    assert_eq!(log.commits, 1);
    assert_eq!(log.taps, 1);
    assert_eq!(log.ends, 0);
    assert_eq!(log.cancels, 0);
}

#[test]
fn test_chord_during_a_short_press_still_cancels() {
    run(async {
        let (monitor, log) = monitor(60.0, control_option());
        monitor.handle(1.0, flags(true, true), true, false);
        monitor.handle_key_down();
        monitor.handle(1.1, flags(false, false), true, false);
        assert_eq!(log.get().cancels, 1);
        assert_eq!(log.get().taps, 0);
    });
}

#[test]
fn test_hold_commits_after_threshold_and_submits_on_release() {
    run(async {
        let (monitor, log) = monitor(0.02, control_option());
        monitor.handle(1.0, flags(true, true), true, false);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(log.get().commits, 1);
        monitor.handle(1.5, flags(false, false), true, false);
        assert_eq!(log.get().ends, 1);
        assert_eq!(log.get().cancels, 0);
    });
}

#[test]
fn test_cancelled_hold_never_commits() {
    run(async {
        let (monitor, log) = monitor(0.02, control_option());
        monitor.handle(1.0, flags(true, true), true, false);
        monitor.handle_key_down();
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(log.get().commits, 0);
    });
}

#[test]
fn test_double_tap_control_opens_composer() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, false), true, false);
    monitor.handle(1.1, flags(false, false), true, false);
    monitor.handle(1.2, flags(true, false), true, false);
    assert_eq!(log.get().composers, 1);
    assert_eq!(log.get().starts, 0);
}

#[test]
fn test_slow_second_tap_does_not_open_composer() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, false), true, false);
    monitor.handle(1.1, flags(false, false), true, false);
    monitor.handle(2.0, flags(true, false), true, false);
    assert_eq!(log.get().composers, 0);
}

#[test]
fn test_control_chords_never_open_composer() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.00, flags(true, false), true, false);
    monitor.handle_key_down();
    monitor.handle(1.05, flags(false, false), true, false);
    monitor.handle(1.15, flags(true, false), true, false);
    monitor.handle_key_down();
    monitor.handle(1.20, flags(false, false), true, false);
    assert_eq!(log.get().composers, 0);
}

#[test]
fn test_typed_key_between_control_taps_breaks_double_tap() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, false), true, false);
    monitor.handle(1.1, flags(false, false), true, false);
    monitor.handle_key_down();
    monitor.handle(1.2, flags(true, false), true, false);
    assert_eq!(log.get().composers, 0);
}

#[test]
fn test_long_control_press_does_not_count_as_tap() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, false), true, false);
    monitor.handle(1.5, flags(false, false), true, false);
    monitor.handle(1.6, flags(true, false), true, false);
    assert_eq!(log.get().composers, 0);
}

#[test]
fn test_tap_disabled_during_hold_cancels() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(1.0, flags(true, true), true, false);
    monitor.handle(1.1, flags(true, true), false, true);
    assert_eq!(log.get().cancels, 1);
    assert_eq!(log.get().ends, 0);
}
