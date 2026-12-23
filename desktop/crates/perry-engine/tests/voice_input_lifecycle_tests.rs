mod voice_support;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_engine::shortcuts::gesture::{Gesture, ModifierSet};
use perry_engine::voice::controller::VoiceController;
use perry_engine::voice::push_to_talk::PushToTalkController;
use perry_engine::voice::wake_word::WakeWordMatcher;
use perry_platform::geometry::Point;
use perry_platform::input::{InputEvent, InputKind, InputMonitor, KeyEvent, KeyEventKind};
use perry_platform::service::{Events, ServiceResult};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use voice_support::run_local;

const OPTION_COMMAND: u64 = 0x80000 | 0x100000;
const FUNCTION: u64 = 0x800000;
const CONTROL: u64 = 0x40000;
const OPTION: u64 = 0x80000;
const COMMAND: u64 = 0x100000;
const SHIFT: u64 = 0x20000;

#[derive(Default)]
struct Counts {
    presses: Cell<usize>,
    releases: Cell<usize>,
}

fn controller(gesture: Gesture) -> (PushToTalkController, Rc<Counts>) {
    let counts = Rc::new(Counts::default());
    let press = counts.clone();
    let release = counts.clone();
    let controller = PushToTalkController::new(
        gesture,
        None,
        move || press.presses.set(press.presses.get() + 1),
        move || release.releases.set(release.releases.get() + 1),
    );
    (controller, counts)
}

fn handle(
    controller: &PushToTalkController,
    key_code: u16,
    timestamp: f64,
    down: bool,
    up: bool,
    modifiers: bool,
    tap_disabled: bool,
) {
    controller.handle(key_code, timestamp, if modifiers { OPTION_COMMAND } else { 0 }, down, up, tap_disabled);
}

fn option_command_space() -> Gesture {
    Gesture::Chord(ModifierSet::of(&[ModifierSet::OPTION, ModifierSet::COMMAND]), 49)
}

#[derive(Default)]
struct EndingInputMonitor {
    senders: Mutex<Vec<UnboundedSender<InputEvent>>>,
    subscriptions: AtomicUsize,
}

impl EndingInputMonitor {
    fn send(&self, event: KeyEvent) {
        for sender in self.senders.lock().unwrap().iter() {
            let _ = sender.send(InputEvent::Key(event));
        }
    }

    fn end_streams(&self) {
        self.senders.lock().unwrap().clear();
    }
}

impl InputMonitor for EndingInputMonitor {
    fn subscribe(&self, _kind: InputKind) -> ServiceResult<Events<InputEvent>> {
        self.subscriptions.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = unbounded_channel();
        self.senders.lock().unwrap().push(sender);
        Ok(receiver)
    }

    fn pointer_location(&self) -> Option<Point> {
        None
    }

    fn capture_keys(&self, _capture: bool) -> ServiceResult<()> {
        Ok(())
    }
}

#[test]
fn test_key_event_source_mask_includes_both_disabled_event_types() {
    run_local(async {
        let monitor = Arc::new(EndingInputMonitor::default());
        let counts = Rc::new(Counts::default());
        let press = counts.clone();
        let release = counts.clone();
        let controller = PushToTalkController::new(
            option_command_space(),
            Some(monitor.clone()),
            move || press.presses.set(press.presses.get() + 1),
            move || release.releases.set(release.releases.get() + 1),
        );
        controller.start();
        tokio::task::yield_now().await;
        monitor.send(KeyEvent {
            kind: KeyEventKind::Down,
            key_code: 49,
            modifiers: OPTION_COMMAND,
            is_repeat: false,
            timestamp: 1.0,
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(counts.presses.get(), 1);

        monitor.end_streams();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(counts.releases.get(), 1, "a key hook that stops reporting releases the shortcut");
        assert_eq!(monitor.subscriptions.load(Ordering::SeqCst), 2, "and is opened again");

        monitor.send(KeyEvent { kind: KeyEventKind::Up, key_code: 49, modifiers: 0, is_repeat: false, timestamp: 3.0 });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(counts.releases.get(), 1);
        controller.stop();
    });
}

struct WakeRun {
    matcher: WakeWordMatcher,
    clock: f64,
    wakes: Vec<String>,
    heard: usize,
}

impl WakeRun {
    fn new() -> Self {
        Self { matcher: WakeWordMatcher::default(), clock: 50.0, wakes: Vec::new(), heard: 0 }
    }

    fn frames(&mut self, seconds: f64, rms: f64) {
        for _ in 0..(seconds / 0.02).round() as usize {
            self.clock += 0.02;
            if let Some(command) = self.matcher.hear(rms, self.clock) {
                self.wakes.push(command);
            }
        }
    }

    fn inspect(&mut self, transcript: &str) {
        if self.matcher.inspect(transcript, self.clock) {
            self.heard += 1;
        }
    }
}

#[test]
fn test_wake_word_waits_for_the_end_of_the_sentence() {
    let mut run = WakeRun::new();
    run.frames(1.0, 0.001);
    let stream = [
        "hey",
        "hey perry",
        "hey perry what's",
        "hey perry what's the weather",
        "hey perry what's the weather in paris",
    ];
    for partial in stream {
        run.frames(0.3, 0.06);
        run.inspect(partial);
        assert!(run.wakes.is_empty(), "dispatched after \"{partial}\"");
    }
    assert_eq!(run.heard, 1);
    run.frames(0.5, 0.001);
    assert!(run.wakes.is_empty());
    run.frames(0.7, 0.001);
    assert_eq!(run.wakes, ["what's the weather in paris"]);
}

#[test]
fn test_hey_perry_alone_waits_for_the_request() {
    let mut run = WakeRun::new();
    run.frames(1.0, 0.001);
    run.frames(0.4, 0.06);
    run.inspect("Hey Perry.");
    run.frames(2.0, 0.001);
    assert!(run.wakes.is_empty());
    run.frames(0.6, 0.06);
    run.inspect("Hey Perry. Open my notes.");
    run.frames(1.0, 0.001);
    assert_eq!(run.wakes, ["Open my notes."]);
}

#[test]
fn test_hey_perry_with_nothing_after_gives_up_quietly() {
    let mut run = WakeRun::new();
    run.inspect("hey perry");
    run.frames(8.2, 0.001);
    assert_eq!(run.wakes, [""]);
}

#[test]
fn test_wake_remainder_keeps_the_spoken_text() {
    assert_eq!(WakeWordMatcher::remainder("Hey Perry, what's the weather in Paris?"), "what's the weather in Paris?");
    assert_eq!(WakeWordMatcher::remainder("hey perry"), "");
}

#[test]
fn test_push_to_talk_disabled_event_releases_once_and_ignores_later_key_up() {
    let (controller, counts) = controller(option_command_space());

    handle(&controller, 49, 1.0, true, false, true, false);
    handle(&controller, 0, 2.0, false, false, false, true);
    handle(&controller, 49, 3.0, false, true, false, false);

    assert_eq!(counts.presses.get(), 1);
    assert_eq!(counts.releases.get(), 1);
}

#[test]
fn test_push_to_talk_stop_releases_once_and_clears_latched_state() {
    run_local(async {
        let (controller, counts) = controller(option_command_space());

        handle(&controller, 49, 1.0, true, false, true, false);
        controller.stop();
        controller.stop();
        handle(&controller, 49, 2.0, false, true, false, false);

        assert_eq!(counts.presses.get(), 1);
        assert_eq!(counts.releases.get(), 1);
    });
}

#[test]
fn test_push_to_talk_shortcut_change_releases_once_and_clears_latched_state() {
    let (controller, counts) = controller(option_command_space());

    handle(&controller, 49, 1.0, true, false, true, false);
    controller.update(Gesture::DoubleTap(ModifierSet::CAPS_LOCK));
    handle(&controller, 49, 2.0, false, true, false, false);

    assert_eq!(counts.presses.get(), 1);
    assert_eq!(counts.releases.get(), 1);
}

#[test]
fn test_push_to_talk_start_reports_capture_mode_and_stop_clears_it() {
    run_local(async {
        let (controller, _) = controller(Gesture::DEFAULT_DICTATE);
        assert!(!controller.is_capturing());

        controller.start();
        assert!(controller.is_capturing());

        controller.stop();
        assert!(!controller.is_capturing());
    });
}

#[test]
fn test_push_to_talk_caps_lock_double_tap_within_window_presses_then_next_tap_releases() {
    let (controller, counts) = controller(Gesture::DoubleTap(ModifierSet::CAPS_LOCK));

    handle(&controller, 57, 1.0, true, false, false, false);
    handle(&controller, 57, 1.1, false, true, false, false);
    assert_eq!(counts.presses.get(), 0);

    handle(&controller, 57, 1.2, true, false, false, false);
    assert_eq!(counts.presses.get(), 1);

    handle(&controller, 57, 1.3, false, true, false, false);
    handle(&controller, 57, 1.4, true, false, false, false);
    assert_eq!(counts.releases.get(), 1);
}

#[test]
fn test_bluetooth_route_switch_gets_preroll_and_built_in_does_not() {
    assert!(VoiceController::bluetooth_preroll_delay(true) > Duration::ZERO);
    assert_eq!(VoiceController::bluetooth_preroll_delay(false), Duration::ZERO);
}

#[test]
fn test_push_to_talk_function_hold_grace_commits_and_chord_busts() {
    run_local(async {
        let (controller, counts) = controller(Gesture::Hold(ModifierSet::FUNCTION));

        controller.handle(63, 1.0, FUNCTION, false, false, false);
        controller.handle(123, 1.05, FUNCTION, true, false, false);
        controller.handle(63, 1.2, 0, false, false, false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(counts.presses.get(), 0);
        assert_eq!(counts.releases.get(), 0);

        controller.handle(63, 2.0, FUNCTION, false, false, false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(counts.presses.get(), 1);
        controller.handle(63, 2.5, 0, false, false, false);
        assert_eq!(counts.releases.get(), 1);
    });
}

#[test]
fn test_push_to_talk_control_option_command_hold_presses_and_extra_modifiers_bust() {
    run_local(async {
        let (controller, counts) = controller(Gesture::Hold(ModifierSet::of(&[
            ModifierSet::CONTROL,
            ModifierSet::OPTION,
            ModifierSet::COMMAND,
        ])));
        let hold = CONTROL | OPTION | COMMAND;

        controller.handle(0, 1.0, hold | SHIFT, false, false, false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(counts.presses.get(), 0);

        controller.handle(0, 2.0, hold, false, false, false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(counts.presses.get(), 1);
        controller.handle(0, 2.5, 0, false, false, false);
        assert_eq!(counts.releases.get(), 1);
    });
}

#[test]
fn test_push_to_talk_modifier_hold_stop_releases_once() {
    run_local(async {
        let (controller, counts) = controller(Gesture::Hold(ModifierSet::FUNCTION));

        controller.handle(63, 1.0, FUNCTION, false, false, false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(counts.presses.get(), 1);
        controller.stop();
        assert_eq!(counts.releases.get(), 1);
        controller.stop();
        controller.handle(63, 2.0, 0, false, false, false);
        assert_eq!(counts.releases.get(), 1);
    });
}

#[test]
fn test_push_to_talk_caps_lock_taps_outside_window_do_not_press() {
    let (controller, counts) = controller(Gesture::DoubleTap(ModifierSet::CAPS_LOCK));

    handle(&controller, 57, 1.0, true, false, false, false);
    handle(&controller, 57, 1.1, false, true, false, false);
    handle(&controller, 57, 2.0, true, false, false, false);

    assert_eq!(counts.presses.get(), 0);
    assert_eq!(counts.releases.get(), 0);
}
