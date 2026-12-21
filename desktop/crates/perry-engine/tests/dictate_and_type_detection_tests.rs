mod shortcuts_support;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use perry_engine::shortcuts::gesture::{Gesture, ModifierSet as M};
use perry_engine::voice::push_to_talk::PushToTalkController;
use shortcuts_support::{monitor_with, run};

const CONTROL: u64 = 0x40000;
const OPTION: u64 = 0x80000;
const COMMAND: u64 = 0x100000;
const SHIFT: u64 = 0x20000;
const FUNCTION: u64 = 0x800000;
const CAPS_LOCK: u64 = 0x10000;

#[derive(Clone, Default)]
struct Log {
    presses: Rc<Cell<usize>>,
    releases: Rc<Cell<usize>>,
}

fn make_controller(gesture: Gesture) -> (PushToTalkController, Log) {
    let log = Log::default();
    let (presses, releases) = (log.presses.clone(), log.releases.clone());
    let controller = PushToTalkController::new(
        gesture,
        None,
        move || presses.set(presses.get() + 1),
        move || releases.set(releases.get() + 1),
    );
    (controller, log)
}

fn key(controller: &PushToTalkController, code: u16, flags: u64, down: bool, timestamp: f64) {
    controller.handle(code, timestamp, flags, down, !down, false);
}

fn flags(controller: &PushToTalkController, flags: u64, timestamp: f64) {
    controller.handle(0, timestamp, flags, false, false, false);
}

#[test]
fn test_a_saved_chord_presses_on_its_key_with_exactly_its_modifiers() {
    let (controller, log) = make_controller(Gesture::Chord(M::of(&[M::CONTROL, M::OPTION]), 2));
    key(&controller, 2, CONTROL | OPTION | SHIFT, true, 1.0);
    key(&controller, 2, CONTROL, true, 1.0);
    key(&controller, 3, CONTROL | OPTION, true, 1.0);
    assert_eq!(log.presses.get(), 0);
    key(&controller, 2, CONTROL | OPTION, true, 1.0);
    assert_eq!(log.presses.get(), 1);
    key(&controller, 2, CONTROL | OPTION, true, 1.1);
    assert_eq!(log.presses.get(), 1);
    key(&controller, 2, 0, false, 1.5);
    assert_eq!(log.releases.get(), 1);
}

#[test]
fn test_the_old_option_command_space_chord_still_works_with_either_option_key() {
    let (controller, log) = make_controller(Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 49));
    key(&controller, 49, OPTION | COMMAND | 0x40, true, 1.0);
    assert_eq!(log.presses.get(), 1);
    key(&controller, 49, 0, false, 2.0);
    assert_eq!(log.releases.get(), 1);
}

#[test]
fn test_a_saved_hold_ignores_any_superset_of_its_modifiers() {
    run(async {
        let (controller, log) = make_controller(Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT])));
        flags(&controller, CONTROL | SHIFT | COMMAND, 1.0);
        flags(&controller, CONTROL | SHIFT | FUNCTION, 1.1);
        flags(&controller, CONTROL, 1.2);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(log.presses.get(), 0);
        flags(&controller, 0, 1.5);
        flags(&controller, CONTROL | SHIFT, 2.0);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(log.presses.get(), 1);
        flags(&controller, CONTROL | SHIFT | COMMAND, 2.5);
        assert_eq!(log.releases.get(), 1);
    });
}

#[test]
fn test_function_hold_no_longer_fires_when_another_modifier_joins() {
    run(async {
        let (controller, log) = make_controller(Gesture::Hold(M::FUNCTION));
        flags(&controller, FUNCTION | CONTROL, 1.0);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(log.presses.get(), 0);
    });
}

#[test]
fn test_caps_lock_double_tap_still_starts_and_stops_dictation() {
    let (controller, log) = make_controller(Gesture::DoubleTap(M::CAPS_LOCK));
    key(&controller, 57, 0, true, 1.0);
    key(&controller, 57, 0, false, 1.1);
    key(&controller, 57, 0, true, 1.2);
    assert_eq!(log.presses.get(), 1);
    key(&controller, 57, 0, false, 1.3);
    key(&controller, 57, 0, true, 1.4);
    assert_eq!(log.releases.get(), 1);
}

#[test]
fn test_caps_lock_toggle_events_without_key_up_still_double_tap() {
    let (controller, log) = make_controller(Gesture::DoubleTap(M::CAPS_LOCK));
    controller.caps_lock_toggled(1.0, CAPS_LOCK);
    assert_eq!(log.presses.get(), 0);
    controller.caps_lock_toggled(1.2, 0);
    assert_eq!(log.presses.get(), 1);
    controller.caps_lock_toggled(3.0, CAPS_LOCK);
    assert_eq!(log.releases.get(), 1);
}

#[test]
fn test_an_unsupported_double_tap_never_presses_dictation() {
    let (controller, log) = make_controller(Gesture::DoubleTap(M::CONTROL));
    flags(&controller, CONTROL, 1.0);
    flags(&controller, 0, 1.1);
    flags(&controller, CONTROL, 1.2);
    key(&controller, 57, 0, true, 1.3);
    key(&controller, 57, 0, true, 1.4);
    assert_eq!(log.presses.get(), 0);
}

#[test]
fn test_updating_the_gesture_switches_what_presses() {
    let (controller, log) = make_controller(Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 49));
    controller.update(Gesture::Chord(M::CONTROL, 2));
    key(&controller, 49, OPTION | COMMAND, true, 1.0);
    assert_eq!(log.presses.get(), 0);
    key(&controller, 2, CONTROL, true, 2.0);
    assert_eq!(log.presses.get(), 1);
}

fn tap(monitor: &perry_engine::shortcuts::modifier_hold::ModifierHoldMonitor, modifiers: M, at: f64) {
    monitor.handle(at, modifiers, true, false);
    monitor.handle(at + 0.05, M::default(), true, false);
}

#[test]
fn test_a_saved_double_tap_opens_the_composer_and_only_that_one() {
    let (monitor, log) = monitor_with(0.0, M::FUNCTION, M::OPTION);
    tap(&monitor, M::CONTROL, 1.0);
    tap(&monitor, M::CONTROL, 1.2);
    assert_eq!(log.get().composers, 0);
    tap(&monitor, M::OPTION, 2.0);
    monitor.handle(2.2, M::OPTION, true, false);
    assert_eq!(log.get().composers, 1);
}

#[test]
fn test_a_superset_of_the_saved_double_tap_never_opens_the_composer() {
    let (monitor, log) = monitor_with(0.0, M::FUNCTION, M::OPTION);
    tap(&monitor, M::OPTION, 1.0);
    monitor.handle(1.2, M::of(&[M::OPTION, M::COMMAND]), true, false);
    monitor.handle(1.25, M::default(), true, false);
    assert_eq!(log.get().composers, 0);

    tap(&monitor, M::of(&[M::OPTION, M::COMMAND]), 3.0);
    monitor.handle(3.2, M::OPTION, true, false);
    assert_eq!(log.get().composers, 0);
}

#[test]
fn test_a_multi_modifier_double_tap_needs_both_modifiers_each_time() {
    let (monitor, log) = monitor_with(0.0, M::FUNCTION, M::of(&[M::OPTION, M::SHIFT]));
    monitor.handle(1.0, M::OPTION, true, false);
    monitor.handle(1.02, M::of(&[M::OPTION, M::SHIFT]), true, false);
    monitor.handle(1.06, M::default(), true, false);
    monitor.handle(1.2, M::SHIFT, true, false);
    monitor.handle(1.22, M::of(&[M::OPTION, M::SHIFT]), true, false);
    assert_eq!(log.get().composers, 1);
}
