mod shortcuts_support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_brain::setup_advisor::VoiceService;
use perry_contract::event::ShellEvent;
use perry_contract::state::settings::VoiceKeyState;
use perry_core::keychain_store::KeychainStore;
use perry_engine::preferences::{STORED_DICTATE_GESTURE, TALK_GESTURE, dictate_gesture};
use perry_engine::settings::voice_key_capture::{KeyServices, VoiceKeyCapture};
use perry_engine::shortcuts::DIVERGENCES;
use perry_engine::shortcuts::check::Capture;
use perry_engine::shortcuts::gesture::{
    Gesture, KeyboardSystem, MAC_DEFAULTS, ModifierSet as M, WAYLAND_DEFAULTS, WINDOWS_DEFAULTS, X11_DEFAULTS,
};
use perry_engine::shortcuts::hotkey::{CMD_KEY, HOT_KEY_EXISTS, HotkeyController, HotkeyError, OPTION_KEY};
use perry_engine::shortcuts::modifier_hold::{TALK_CHORD_ID, talk_hold_modifiers};
use perry_engine::shortcuts::recorder::{CaptureState, ShortcutCapture, ShortcutRecorders};
use perry_engine::shortcuts::role::{ShortcutRole, adapt_saved_gestures};
use perry_engine::shortcuts::spatial_input::{SpatialCallbacks, SpatialInputMonitor};
use perry_engine::shortcuts::spatial_selection::CANCELLED_STATUS;
use perry_engine::talk::session::{COULD_NOT_START_LISTENING, DID_NOT_CATCH, STILL_ON_LAST_TASK};
use perry_platform::SymbolicHotkey;
use perry_platform::clipboard::Clipboard;
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::global_hotkeys::Chord;
use perry_platform::input::{KeyEventKind, PointerEventKind};
use perry_platform::testing::MemorySecretStore;
use perry_platform::testing::clipboard::MemoryClipboard;
use perry_platform::testing::global_hotkeys::MemoryGlobalHotkeys;
use perry_platform::testing::url_opener::RecordingUrlOpener;
use perry_platform::testing::workspace::MemoryWorkspace;
use perry_platform::workspace::AppRef;
use perry_voice::tts::neural::CloudVoiceOption;
use shortcuts_support::*;

const CONTROL: u64 = 0x40000;
const OPTION: u64 = 0x80000;
const COMMAND: u64 = 0x100000;
const SHIFT: u64 = 0x20000;
const LEFT_CONTROL: u64 = 0x1;
const LEFT_ALT: u64 = 0x20;
const RIGHT_ALT: u64 = 0x40;

fn chord(members: &[M], key: u16) -> Gesture {
    Gesture::Chord(M::of(members), key)
}

#[test]
fn the_defaults_are_one_constant_per_system() {
    let control_option = M::of(&[M::CONTROL, M::OPTION]);
    let option_command_space = chord(&[M::OPTION, M::COMMAND], 49);
    assert_eq!(MAC_DEFAULTS.talk, Gesture::Hold(control_option));
    assert_eq!(MAC_DEFAULTS.dictate, Gesture::Hold(M::FUNCTION));
    assert_eq!(MAC_DEFAULTS.type_gesture, Gesture::DoubleTap(M::CONTROL));
    assert_eq!(MAC_DEFAULTS.wake, chord(&[M::OPTION, M::COMMAND], 35));
    for defaults in [WINDOWS_DEFAULTS, X11_DEFAULTS] {
        assert_eq!(defaults.talk, Gesture::Hold(control_option));
        assert_eq!(defaults.dictate, option_command_space);
    }
    assert_eq!(WINDOWS_DEFAULTS.wake, chord(&[M::OPTION, M::COMMAND], 31));
    assert_eq!(X11_DEFAULTS.wake, MAC_DEFAULTS.wake);
    assert_eq!(WAYLAND_DEFAULTS.talk, Gesture::Chord(control_option, 49));
    assert_eq!(WAYLAND_DEFAULTS.dictate, option_command_space);
    let systems = [KeyboardSystem::Mac, KeyboardSystem::Windows, KeyboardSystem::X11, KeyboardSystem::Wayland];
    let tables = [MAC_DEFAULTS, WINDOWS_DEFAULTS, X11_DEFAULTS, WAYLAND_DEFAULTS];
    for (system, table) in systems.into_iter().zip(tables) {
        assert_eq!(system.defaults(), table, "{system:?}");
        for gesture in [table.talk, table.dictate, table.wake] {
            assert!(system.detects(gesture), "{system:?} cannot detect its own default {}", gesture.raw_value());
        }
    }
    assert!(!KeyboardSystem::Windows.detects(Gesture::Hold(M::FUNCTION)));
    assert!(!KeyboardSystem::Wayland.detects(Gesture::Hold(control_option)));
    assert!(!KeyboardSystem::Wayland.detects(Gesture::DoubleTap(M::CONTROL)));
}

#[test]
fn this_build_runs_on_its_own_system() {
    let current = KeyboardSystem::current();
    if cfg!(windows) {
        assert_eq!(current, KeyboardSystem::Windows);
    } else if cfg!(target_os = "linux") {
        assert!(matches!(current, KeyboardSystem::X11 | KeyboardSystem::Wayland));
    } else {
        assert_eq!(current, KeyboardSystem::Mac);
    }
}

#[test]
fn a_mac_default_the_system_cannot_detect_is_replaced_in_the_mac_format() {
    let defaults = MemoryDefaults::default();
    assert!(adapt_saved_gestures(&defaults, KeyboardSystem::Mac).is_empty());
    assert_eq!(defaults.object(STORED_DICTATE_GESTURE.key), None);

    assert_eq!(adapt_saved_gestures(&defaults, KeyboardSystem::Windows), [ShortcutRole::Dictate]);
    assert_eq!(STORED_DICTATE_GESTURE.get(&defaults).as_deref(), Some("chord:option+command:49"));
    assert_eq!(defaults.object(TALK_GESTURE.key), None);
    assert!(adapt_saved_gestures(&defaults, KeyboardSystem::Windows).is_empty());

    let wayland = MemoryDefaults::default();
    assert_eq!(adapt_saved_gestures(&wayland, KeyboardSystem::Wayland), [ShortcutRole::Talk, ShortcutRole::Dictate]);
    assert_eq!(wayland.object(TALK_GESTURE.key).unwrap(), "chord:control+option:49");
    assert_eq!(dictate_gesture(&wayland), chord(&[M::OPTION, M::COMMAND], 49));

    let chosen = MemoryDefaults::default();
    TALK_GESTURE.set(&chosen, Gesture::Hold(M::FUNCTION));
    assert_eq!(adapt_saved_gestures(&chosen, KeyboardSystem::X11), [ShortcutRole::Talk, ShortcutRole::Dictate]);
    let kept = MemoryDefaults::default();
    TALK_GESTURE.set(&kept, Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT])));
    adapt_saved_gestures(&kept, KeyboardSystem::X11);
    assert_eq!(TALK_GESTURE.get(&kept), Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT])));
}

#[test]
fn alt_gr_never_starts_the_windows_talk_hold() {
    let (monitor, log) = monitor(0.0, talk_hold_modifiers(WINDOWS_DEFAULTS.talk));
    monitor.handle(1.0, M::from_event_flags(CONTROL | LEFT_CONTROL), true, false);
    monitor.handle(1.01, M::from_event_flags(CONTROL | OPTION | LEFT_CONTROL | RIGHT_ALT), true, false);
    monitor.handle(1.6, M::default(), true, false);
    assert_eq!(log.get().starts, 0);

    monitor.handle(2.0, M::from_event_flags(CONTROL | OPTION | LEFT_CONTROL | LEFT_ALT), true, false);
    monitor.handle(2.6, M::default(), true, false);
    assert_eq!(log.get().starts, 1);
    assert_eq!(log.get().ends, 1);
}

#[test]
fn a_hook_that_stops_ends_a_running_hold_and_listens_again() {
    run(async {
        let input = shared_input();
        let (monitor, log) = monitor(0.0, control_option());
        monitor.start(input.clone());
        settle().await;
        assert_eq!(monitor.capture_mode(), Some(Capture::EventTap));
        input.send(flags(CONTROL | OPTION, 1.0));
        settle().await;
        assert_eq!(log.get().starts, 1);
        input.end_streams();
        settle().await;
        assert_eq!(log.get().cancels, 1);
        assert_eq!(log.get().ends, 0);
        assert_eq!(*input.subscriptions.lock().unwrap(), 2);
        input.send(flags(CONTROL | OPTION, 3.0));
        input.send(flags(0, 3.6));
        settle().await;
        assert_eq!(log.get().starts, 2);
        assert_eq!(log.get().ends, 1);
    });
}

#[test]
fn a_refused_hook_reports_no_capture() {
    run(async {
        let input = shared_input();
        *input.refuse.lock().unwrap() = true;
        let (monitor, _log) = monitor(0.0, control_option());
        monitor.start(input.clone());
        settle().await;
        assert_eq!(monitor.capture_mode(), None);
        monitor.stop();
    });
}

#[test]
fn a_release_reported_as_key_up_still_ends_the_hold() {
    run(async {
        let input = shared_input();
        let (monitor, log) = monitor(0.0, control_option());
        monitor.start(input.clone());
        settle().await;
        input.send(flags(CONTROL | OPTION, 1.0));
        input.send(key(KeyEventKind::Up, 0x3A, CONTROL, 1.5));
        settle().await;
        assert_eq!(log.get().starts, 1);
        assert_eq!(log.get().ends, 1);
        input.send(key(KeyEventKind::Up, 0x3B, 0, 1.6));
        settle().await;
        assert_eq!(log.get().ends + log.get().cancels + log.get().taps, 1);
    });
}

#[test]
fn a_hold_that_ends_before_its_commit_delay_never_commits() {
    run(async {
        let held = M::of(&[M::CONTROL, M::OPTION]);
        let (released, released_log) = monitor(0.02, control_option());
        released.handle(1.0, held, true, false);
        released.handle(1.3, M::default(), true, false);
        let (reset, reset_log) = monitor(0.02, control_option());
        reset.handle(1.0, held, true, false);
        reset.handle(1.1, M::default(), false, true);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!((released_log.get().cancels, released_log.get().commits), (1, 0));
        assert_eq!((reset_log.get().cancels, reset_log.get().commits), (1, 0));
    });
}

#[test]
fn a_release_that_arrives_out_of_order_still_ends_the_hold() {
    let (monitor, log) = monitor(0.0, control_option());
    monitor.handle(2.0, M::of(&[M::CONTROL, M::OPTION]), true, false);
    monitor.handle(1.0, M::default(), true, false);
    let log = log.get();
    assert_eq!(log.starts, 1);
    assert_eq!(log.ends + log.cancels + log.taps, 1);
}

#[test]
fn the_wayland_talk_chord_holds_from_press_to_release() {
    run(async {
        let hotkeys = Arc::new(MemoryGlobalHotkeys::default());
        let (monitor, log) = monitor(0.0, talk_hold_modifiers(WAYLAND_DEFAULTS.talk));
        monitor.start_chord(hotkeys.clone(), Chord { key_code: 49, modifiers: CONTROL | OPTION }).unwrap();
        assert_eq!(monitor.capture_mode(), Some(Capture::EventTap));
        assert_eq!(
            hotkeys.registered.lock().unwrap().get(TALK_CHORD_ID),
            Some(&Chord { key_code: 49, modifiers: CONTROL | OPTION })
        );
        hotkeys.press(TALK_CHORD_ID);
        settle().await;
        assert_eq!(log.get().starts, 1);
        tokio::time::sleep(Duration::from_millis(300)).await;
        hotkeys.release(TALK_CHORD_ID);
        settle().await;
        assert_eq!(log.get().ends, 1);

        hotkeys.press(TALK_CHORD_ID);
        settle().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        hotkeys.press(TALK_CHORD_ID);
        settle().await;
        assert_eq!(log.get().starts, 2);
        assert_eq!(log.get().ends, 2);

        monitor.stop();
        assert!(hotkeys.registered.lock().unwrap().is_empty());
    });
}

fn spatial(workspace: Arc<MemoryWorkspace>) -> (SpatialInputMonitor, Rc<RefCell<Vec<String>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let (points, selected, cancelled) = (events.clone(), events.clone(), events.clone());
    let monitor = SpatialInputMonitor::new(
        workspace,
        SpatialCallbacks {
            on_points_changed: Box::new(move |stroke| points.borrow_mut().push(format!("points {}", stroke.len()))),
            on_selection: Box::new(move |selection| {
                selected.borrow_mut().push(format!(
                    "selected {} {}",
                    selection.description(),
                    selection.window.map(|window| window.app_bundle_id).unwrap_or_default()
                ))
            }),
            on_cancel: Box::new(move || cancelled.borrow_mut().push("cancel".into())),
        },
    );
    (monitor, events)
}

fn circle(monitor: &SpatialInputMonitor, modifiers: u64) {
    monitor.handle(pointer(PointerEventKind::LeftDown, 100.0, 100.0, modifiers));
    for (x, y) in [(200.0, 100.0), (200.0, 200.0), (100.0, 200.0)] {
        monitor.handle(pointer(PointerEventKind::LeftDragged, x, y, modifiers));
    }
    monitor.handle(pointer(PointerEventKind::LeftUp, 105.0, 105.0, modifiers));
}

#[test]
fn clicks_without_option_and_command_are_never_drawn_or_selected() {
    let (monitor, events) = spatial(Arc::new(MemoryWorkspace::default()));
    for modifiers in [0, OPTION, COMMAND, CONTROL | SHIFT] {
        circle(&monitor, modifiers);
        monitor.handle(key(KeyEventKind::Down, 53, 0, 1.0));
    }
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(!monitor.is_drawing());
}

#[test]
fn an_option_command_loop_selects_its_area_and_escape_cancels_a_drawing() {
    let workspace = Arc::new(MemoryWorkspace::default());
    *workspace.front.lock().unwrap() = Some(AppRef { id: "notepad.exe".into(), name: "Notepad".into(), process_id: 7 });
    let (monitor, events) = spatial(workspace);
    circle(&monitor, OPTION | COMMAND);
    assert_eq!(events.borrow().last().unwrap(), "selected x 92, y 92, width 117, height 117 notepad.exe");
    events.borrow_mut().clear();
    monitor.handle(pointer(PointerEventKind::LeftDown, 10.0, 10.0, OPTION | COMMAND));
    monitor.handle(key(KeyEventKind::Down, 53, 0, 1.0));
    assert_eq!(*events.borrow(), ["points 1", "points 0", "cancel"]);
    assert!(!monitor.is_drawing());
}

fn hotkeys_with(system: KeyboardSystem, hotkeys: Vec<SymbolicHotkey>) -> ShortcutCapture {
    let mut capture = ShortcutRole::Wake.capture(&[], hotkeys, system);
    capture.begin();
    capture
}

#[test]
fn windows_and_linux_warn_with_their_own_shortcut_tables() {
    let win_space = SymbolicHotkey { key_code: 49, modifiers: 0x100000 };
    let mut windows = hotkeys_with(KeyboardSystem::Windows, vec![win_space]);
    windows.key_down(49, M::COMMAND);
    assert_eq!(
        windows.state(),
        &CaptureState::Conflict(Gesture::Chord(M::COMMAND, 49), "a Windows keyboard shortcut".into())
    );
    windows.begin();
    windows.key_down(8, M::CONTROL);
    assert_eq!(
        windows.state(),
        &CaptureState::Refused(
            Gesture::Chord(M::CONTROL, 8),
            "⌃C is already a shortcut in most apps and in Windows. Pick one with Alt or the Windows key.".into()
        )
    );
    windows.begin();
    windows.key_down(12, M::COMMAND);
    assert_eq!(windows.state(), &CaptureState::Captured(Gesture::Chord(M::COMMAND, 12)));

    for system in [KeyboardSystem::X11, KeyboardSystem::Wayland] {
        let mut linux = hotkeys_with(system, vec![win_space]);
        linux.key_down(49, M::COMMAND);
        assert_eq!(
            linux.state(),
            &CaptureState::Conflict(Gesture::Chord(M::COMMAND, 49), "a desktop keyboard shortcut".into()),
            "{system:?}"
        );
        linux.begin();
        linux.key_down(13, M::of(&[M::CONTROL, M::SHIFT]));
        assert!(matches!(linux.state(), CaptureState::Refused(..)), "{system:?}");
        linux.begin();
        linux.key_down(49, M::OPTION);
        assert_eq!(linux.state(), &CaptureState::Captured(Gesture::Chord(M::OPTION, 49)), "{system:?}");
    }

    let mut mac = hotkeys_with(KeyboardSystem::Mac, vec![]);
    mac.key_down(8, M::CONTROL);
    assert_eq!(mac.state(), &CaptureState::Captured(Gesture::Chord(M::CONTROL, 8)));
}

#[test]
fn presets_offer_only_what_the_system_detects() {
    assert_eq!(
        ShortcutRole::Dictate.presets(KeyboardSystem::Windows),
        [
            chord(&[M::OPTION, M::COMMAND], 49),
            Gesture::DoubleTap(M::CAPS_LOCK),
            Gesture::Hold(M::of(&[M::CONTROL, M::OPTION, M::COMMAND]))
        ]
    );
    assert_eq!(
        ShortcutRole::Talk.presets(KeyboardSystem::X11),
        [Gesture::Hold(M::of(&[M::OPTION, M::RIGHT_OPTION])), Gesture::DEFAULT_TALK]
    );
    assert_eq!(ShortcutRole::Talk.presets(KeyboardSystem::Wayland), [chord(&[M::CONTROL, M::OPTION], 49)]);
    assert!(ShortcutRole::Type.presets(KeyboardSystem::Wayland).is_empty());
    assert_eq!(ShortcutRole::Talk.presets(KeyboardSystem::Mac).len(), 3);

    let mut talk = ShortcutRole::Talk.capture(&[], vec![], KeyboardSystem::Wayland);
    talk.begin();
    talk.flags_changed(M::of(&[M::CONTROL, M::OPTION]));
    talk.flags_changed(M::default());
    assert_eq!(talk.state(), &CaptureState::Recording);
    talk.key_down(49, M::of(&[M::CONTROL, M::OPTION]));
    assert_eq!(talk.state(), &CaptureState::Captured(chord(&[M::CONTROL, M::OPTION], 49)));
}

type Saved = Rc<RefCell<Vec<(ShortcutRole, Gesture)>>>;

fn recorders(input: Arc<EndableInput>, refuse: Option<String>) -> (ShortcutRecorders, Saved, Rc<RefCell<usize>>) {
    let saved: Saved = Rc::default();
    let checks = Rc::new(RefCell::new(0));
    let (store, cancelled) = (saved.clone(), checks.clone());
    let recorders = ShortcutRecorders::new(
        input,
        KeyboardSystem::Mac,
        Vec::new,
        Box::new(move |role, gesture| {
            store.borrow_mut().push((role, gesture));
            refuse.clone().map_or(Ok(()), Err)
        }),
        move || *cancelled.borrow_mut() += 1,
    );
    (recorders, saved, checks)
}

#[test]
fn a_recording_row_takes_keys_only_until_it_finishes() {
    run(async {
        let input = shared_input();
        let (recorders, saved, checks) = recorders(input.clone(), None);
        recorders.toggle(ShortcutRole::Talk);
        settle().await;
        assert!(recorders.is_recording());
        assert_eq!(*checks.borrow(), 1);
        assert_eq!(input.capturing(), [true]);
        input.send(key(KeyEventKind::Down, 4, 0, 1.0));
        input.send(flags(CONTROL | SHIFT, 1.1));
        input.send(flags(0, 1.2));
        settle().await;
        assert!(!recorders.is_recording());
        assert_eq!(input.capturing(), [true, false]);
        assert_eq!(*saved.borrow(), [(ShortcutRole::Talk, Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT])))]);

        recorders.toggle(ShortcutRole::Dictate);
        settle().await;
        recorders.disappear();
        assert_eq!(input.capturing(), [true, false, true, false]);
        assert_eq!(recorders.capture(ShortcutRole::Dictate).state(), &CaptureState::Idle);

        recorders.toggle(ShortcutRole::Wake);
        settle().await;
        input.send(key(KeyEventKind::Down, 53, 0, 2.0));
        settle().await;
        assert_eq!(input.capturing(), [true, false, true, false, true, false]);
        assert_eq!(saved.borrow().len(), 1);

        recorders.toggle(ShortcutRole::Wake);
        settle().await;
        input.end_streams();
        settle().await;
        assert!(!recorders.is_recording());
        assert_eq!(input.capturing().last(), Some(&false));
    });
}

#[test]
fn a_key_the_recording_row_takes_is_published_without_another_event() {
    run(async {
        let input = shared_input();
        let (recorders, _saved, _checks) = recorders(input.clone(), None);
        let published: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
        let (shown, rows) = (published.clone(), recorders.clone());
        recorders.set_on_change(move || {
            let talk = &rows.rows()[0];
            shown.borrow_mut().push((talk.pill_text.clone(), talk.recording));
        });
        recorders.toggle(ShortcutRole::Talk);
        settle().await;
        input.send(flags(CONTROL | SHIFT, 1.1));
        input.send(flags(0, 1.2));
        settle().await;
        let held = Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT])).keys();
        assert_eq!(published.borrow().last(), Some(&(held.clone(), false)));

        published.borrow_mut().clear();
        recorders.toggle(ShortcutRole::Talk);
        settle().await;
        input.send(key(KeyEventKind::Down, 53, 0, 2.0));
        settle().await;
        assert_eq!(published.borrow().last(), Some(&(held.clone(), false)), "Escape ends the recording on the row");

        published.borrow_mut().clear();
        recorders.toggle(ShortcutRole::Talk);
        settle().await;
        input.end_streams();
        settle().await;
        assert_eq!(published.borrow().last(), Some(&(held, false)), "a recording whose keys stop is shown as ended");
    });
}

#[test]
fn a_failed_save_keeps_the_old_gesture_and_shows_why() {
    run(async {
        let input = shared_input();
        let (recorders, _saved, _checks) = recorders(input, Some("taken".into()));
        recorders.choose(ShortcutRole::Wake, chord(&[M::CONTROL, M::COMMAND], 31));
        assert_eq!(recorders.error().as_deref(), Some("taken"));
        assert_eq!(recorders.capture(ShortcutRole::Wake).state(), &CaptureState::Idle);
        assert_eq!(recorders.capture(ShortcutRole::Wake).saved(), Gesture::DEFAULT_WAKE);
    });
}

#[test]
fn a_taken_wake_chord_keeps_the_old_registration() {
    run(async {
        let taken = Chord { key_code: 31, modifiers: OPTION | COMMAND };
        let mut hotkeys = MemoryGlobalHotkeys::default();
        hotkeys.taken = vec![taken];
        let hotkeys = Arc::new(hotkeys);
        let pressed = Rc::new(RefCell::new(0));
        let count = pressed.clone();
        let mut controller =
            HotkeyController::new(hotkeys.clone(), OPTION_KEY | CMD_KEY, 35, "perry.wake", move || {
                *count.borrow_mut() += 1
            })
            .unwrap();
        assert_eq!(controller.update(OPTION_KEY | CMD_KEY, 31), Err(HotkeyError::Registration(HOT_KEY_EXISTS)));
        assert_eq!(controller.key_code(), 35);
        let registered = hotkeys.registered.lock().unwrap().get("perry.wake").cloned();
        assert_eq!(registered, Some(Chord { key_code: 35, modifiers: OPTION | COMMAND }));
        hotkeys.press("perry.wake");
        hotkeys.press("other");
        settle().await;
        assert_eq!(*pressed.borrow(), 1);
        drop(controller);
        assert!(hotkeys.registered.lock().unwrap().is_empty());
    });
}

const OPENAI_KEY: &str = "sk-abcdefghijklmnopqrstuvwxyz0123456789ABCD";

struct KeyHarness {
    capture: VoiceKeyCapture,
    clipboard: Arc<MemoryClipboard>,
    secrets: Arc<MemorySecretStore>,
    opener: Arc<RecordingUrlOpener>,
    checked: Arc<Mutex<Vec<String>>>,
}

fn key_capture(accept: bool) -> KeyHarness {
    let clipboard = Arc::new(MemoryClipboard::default());
    let secrets = Arc::new(MemorySecretStore::default());
    let opener = Arc::new(RecordingUrlOpener::default());
    let checked = Arc::new(Mutex::new(Vec::new()));
    let seen = checked.clone();
    let capture = VoiceKeyCapture::new(KeyServices {
        clipboard: clipboard.clone(),
        opener: opener.clone(),
        keychain: KeychainStore::new("dev.perry.tests.voice", secrets.clone()),
        defaults: Arc::new(MemoryDefaults::default()),
        verify: Rc::new(move |_service, key| {
            seen.lock().unwrap().push(key);
            Box::pin(async move {
                if accept {
                    Ok(vec![CloudVoiceOption { id: "marin".into(), name: "Marin".into(), detail: None }])
                } else {
                    Err("OpenAI did not accept that key.".into())
                }
            })
        }),
    });
    KeyHarness { capture, clipboard, secrets, opener, checked }
}

#[test]
fn copied_text_without_the_awaited_key_shape_is_never_checked() {
    run(async {
        let harness = key_capture(true);
        harness.capture.get_key(VoiceService::OpenAi);
        for text in ["hello from my notes", "sk-short", "sk_0123456789abcdef0123456789abcdef01234567"] {
            harness.clipboard.set_text(text);
            tokio::time::sleep(Duration::from_millis(700)).await;
            settle().await;
        }
        assert!(harness.checked.lock().unwrap().is_empty(), "{:?}", harness.checked.lock().unwrap());
        assert!(matches!(harness.capture.state(), VoiceKeyState::Waiting { .. }), "{:?}", harness.capture.state());
        harness.clipboard.set_text(OPENAI_KEY);
        tokio::time::sleep(Duration::from_millis(700)).await;
        settle().await;
        assert_eq!(*harness.checked.lock().unwrap(), [OPENAI_KEY]);
    });
}

#[test]
fn a_copied_key_is_kept_only_in_the_secret_store() {
    run(async {
        let harness = key_capture(true);
        harness.capture.get_key(VoiceService::OpenAi);
        assert_eq!(harness.opener.opened.lock().unwrap().as_slice(), ["https://platform.openai.com/api-keys"]);
        harness.clipboard.set_text(&format!("  {OPENAI_KEY}\n"));
        tokio::time::sleep(Duration::from_millis(700)).await;
        settle().await;
        assert!(matches!(harness.capture.state(), VoiceKeyState::Saved { .. }), "{:?}", harness.capture.state());
        let store = KeychainStore::new("dev.perry.tests.voice", harness.secrets.clone());
        assert_eq!(
            store.read_checked(&perry_voice::tts::neural::key_account(VoiceService::OpenAi)).unwrap().as_deref(),
            Some(OPENAI_KEY)
        );
        assert_eq!(harness.clipboard.get_text().as_deref(), Some(""));
        assert!(!format!("{:?}", harness.capture.state()).contains(OPENAI_KEY));
        assert_eq!(*harness.checked.lock().unwrap(), [OPENAI_KEY]);
    });
}

#[test]
fn a_refused_key_is_not_saved() {
    run(async {
        let harness = key_capture(false);
        harness.capture.submit(OPENAI_KEY);
        settle().await;
        assert_eq!(
            harness.capture.state(),
            VoiceKeyState::Failed { message: "OpenAI did not accept that key.".into() }
        );
        let store = KeychainStore::new("dev.perry.tests.voice", harness.secrets.clone());
        assert!(store.accounts().unwrap().is_empty());
        harness.capture.submit("not a key");
        assert_eq!(
            harness.capture.state(),
            VoiceKeyState::Failed { message: "That does not look like an ElevenLabs, OpenAI or Cartesia key.".into() }
        );
    });
}

#[test]
fn the_clipboard_watch_ends_after_ten_minutes() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, async {
        let harness = key_capture(true);
        harness.capture.get_key(VoiceService::OpenAi);
        tokio::time::sleep(Duration::from_secs(601)).await;
        assert_eq!(harness.capture.state(), VoiceKeyState::Idle);
        harness.clipboard.set_text(OPENAI_KEY);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(harness.checked.lock().unwrap().is_empty());
        assert_eq!(harness.clipboard.get_text().as_deref(), Some(OPENAI_KEY));
    });
}

#[test]
fn shortcut_and_settings_code_writes_nothing_to_a_log_or_the_console() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for directory in ["shortcuts", "settings"] {
        for entry in std::fs::read_dir(source.join(directory)).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            for call in [
                "println!",
                "eprintln!",
                "print!",
                "eprint!",
                "dbg!",
                "tracing::",
                "log::",
                "info!",
                "debug!",
                "warn!",
                "error!",
                "trace!",
                "PerfMark",
                "perf_log",
            ] {
                let called = text
                    .match_indices(call)
                    .any(|(at, _)| !text[..at].ends_with(|before: char| before.is_alphanumeric() || before == '_'));
                assert!(!called, "{} calls {call}", path.display());
            }
        }
    }
}

#[test]
fn every_divergence_cites_a_swift_line() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for (citation, note) in DIVERGENCES {
        let (path, line) = citation.rsplit_once(':').unwrap();
        let line: usize = line.parse().unwrap();
        assert!(path.starts_with("App/") && path.ends_with(".swift"), "{citation}");
        assert!(line > 0 && !note.is_empty(), "{citation}");
        let text = std::fs::read_to_string(root.join(path)).unwrap_or_else(|_| panic!("{citation} does not exist"));
        assert!(text.lines().count() >= line, "{citation} is past the end of the file");
    }
}

#[test]
fn a_row_that_cannot_take_keys_does_not_stay_recording() {
    run(async {
        let input = shared_input();
        *input.refuse.lock().unwrap() = true;
        let (recorders, _saved, _checks) = recorders(input.clone(), None);
        recorders.toggle(ShortcutRole::Talk);
        assert!(!recorders.is_recording());
        assert_eq!(recorders.capture(ShortcutRole::Talk).state(), &CaptureState::Idle);
        assert!(input.capturing().is_empty());
    });
}

#[test]
fn recorder_events_drive_each_row_and_the_rows_show_its_capture() {
    run(async {
        let input = shared_input();
        let saved: Saved = Rc::default();
        let store = saved.clone();
        let recorders = ShortcutRecorders::new(
            input.clone(),
            KeyboardSystem::Mac,
            || ShortcutRole::ALL.into_iter().map(|role| (role, role.default_gesture(KeyboardSystem::Mac))).collect(),
            Box::new(move |role, gesture| {
                store.borrow_mut().push((role, gesture));
                if role == ShortcutRole::Type { Err("That shortcut could not be saved.".into()) } else { Ok(()) }
            }),
            || {},
        );
        let none = perry_platform::testing::FixedSystemHotkeys(Vec::new());
        assert!(recorders.handle(&ShellEvent::ShortcutRecordersShown, &none));

        let rows = recorders.rows();
        let roles: Vec<&str> = rows.iter().map(|row| row.role.as_str()).collect();
        assert_eq!(roles, ["talk", "type", "dictate", "wake"]);
        let talk = &rows[0];
        assert_eq!(talk.title, "Talk to Perry");
        assert_eq!(talk.pill_text, Gesture::DEFAULT_TALK.keys());
        assert!(!talk.recording && !talk.conflict && talk.notice.is_none());
        let chips: Vec<(&str, bool)> = talk.presets.iter().map(|chip| (chip.gesture.as_str(), chip.selected)).collect();
        let expected: Vec<(String, bool)> = ShortcutRole::Talk
            .presets(KeyboardSystem::Mac)
            .into_iter()
            .map(|preset| (preset.raw_value(), preset == Gesture::DEFAULT_TALK))
            .collect();
        assert_eq!(chips, expected.iter().map(|(raw, selected)| (raw.as_str(), *selected)).collect::<Vec<_>>());
        assert!(!talk.custom_selected);

        let toggle = ShellEvent::ShortcutRecordToggle { role: "talk".into() };
        assert!(recorders.handle(&toggle, &none));
        settle().await;
        assert!(recorders.rows()[0].recording);
        assert_eq!(recorders.rows()[0].pill_text, "Hold the keys…");
        assert!(recorders.handle(&ShellEvent::ShortcutRecordersHidden, &none));
        assert!(!recorders.rows()[0].recording);
        assert_eq!(input.capturing(), [true, false]);

        let taken =
            ShellEvent::ShortcutChoosePreset { role: "dictate".into(), gesture: Gesture::DEFAULT_TALK.raw_value() };
        assert!(recorders.handle(&taken, &none));
        let dictate = &recorders.rows()[2];
        assert!(dictate.conflict);
        assert_eq!(dictate.notice.as_deref(), Some("Talk to Perry already uses this."));
        assert_eq!(dictate.pill_text, Gesture::DEFAULT_TALK.keys());
        assert!(saved.borrow().is_empty(), "a conflict is not saved until Use anyway");
        assert!(recorders.handle(&ShellEvent::ShortcutUseAnyway { role: "dictate".into() }, &none));
        assert_eq!(*saved.borrow(), [(ShortcutRole::Dictate, Gesture::DEFAULT_TALK)]);
        assert!(!ShortcutRole::Dictate.presets(KeyboardSystem::Mac).contains(&Gesture::DEFAULT_TALK));
        assert!(recorders.rows()[2].custom_selected);

        let refused = ShellEvent::ShortcutChoosePreset {
            role: "type".into(),
            gesture: Gesture::DoubleTap(M::OPTION).raw_value(),
        };
        assert!(recorders.handle(&refused, &none));
        assert_eq!(recorders.error().as_deref(), Some("That shortcut could not be saved."));
        assert!(recorders.handle(&ShellEvent::ShortcutErrorDismissed, &none));
        assert_eq!(recorders.error(), None);

        assert!(recorders.handle(&ShellEvent::ShortcutPickAnother { role: "wake".into() }, &none));
        settle().await;
        assert!(recorders.rows()[3].recording);
        recorders.disappear();

        assert!(!recorders.handle(&ShellEvent::ShortcutRecordToggle { role: "launch".into() }, &none));
        assert!(
            !recorders
                .handle(&ShellEvent::ShortcutChoosePreset { role: "wake".into(), gesture: "nonsense".into() }, &none)
        );
        assert!(!recorders.handle(&ShellEvent::OpenHome, &none));
    });
}

#[test]
fn a_pointer_stream_that_ends_cancels_the_stroke_and_listens_again() {
    run(async {
        let input = shared_input();
        let (monitor, events) = spatial(Arc::new(MemoryWorkspace::default()));
        monitor.start(input.clone());
        settle().await;
        input.send(pointer(PointerEventKind::LeftDown, 100.0, 100.0, OPTION | COMMAND));
        settle().await;
        assert!(monitor.is_drawing());
        input.end_streams();
        settle().await;
        assert!(!monitor.is_drawing());
        assert_eq!(*input.subscriptions.lock().unwrap(), 4);
        input.send(pointer(PointerEventKind::LeftDown, 100.0, 100.0, OPTION | COMMAND));
        for (x, y) in [(200.0, 100.0), (200.0, 200.0), (100.0, 200.0)] {
            input.send(pointer(PointerEventKind::LeftDragged, x, y, OPTION | COMMAND));
        }
        input.send(pointer(PointerEventKind::LeftUp, 105.0, 105.0, OPTION | COMMAND));
        settle().await;
        assert_eq!(events.borrow().iter().filter(|event| *event == "cancel").count(), 1);
        assert!(events.borrow().iter().any(|event| event.starts_with("selected")));
        monitor.stop();
    });
}

#[test]
fn copy_that_is_spoken_names_this_systems_keys() {
    let needs_modifier = HotkeyError::NeedsModifier.to_string();
    let release = Gesture::DEFAULT_TALK.release_hint();
    let wake = Gesture::DEFAULT_WAKE.plain_keys();
    let sentences = [
        STILL_ON_LAST_TASK,
        COULD_NOT_START_LISTENING,
        DID_NOT_CATCH,
        CANCELLED_STATUS,
        needs_modifier.as_str(),
        release.as_str(),
        wake.as_str(),
    ];
    for sentence in sentences {
        let glyphs = sentence.contains(['⌃', '⌥', '⇧', '⌘']);
        assert_eq!(glyphs, cfg!(target_os = "macos"), "{sentence}");
    }
    if cfg!(target_os = "macos") {
        return;
    }
    let windows_key = if cfg!(windows) { "Win" } else { "Super" };
    assert_eq!(wake, format!("Alt+{windows_key}+P"));
    assert_eq!(CANCELLED_STATUS, format!("Circle a window with Alt+{windows_key} and drag."));
    assert_eq!(
        needs_modifier,
        format!("A shortcut needs Ctrl, Alt, Shift or {windows_key} together with a key. Choose another shortcut.")
    );
    assert_eq!(release, "Release Ctrl+Alt when you’re done");
    assert_eq!(Gesture::DEFAULT_TYPE.release_hint(), "Tap Ctrl when you’re done");
    assert_eq!(chord(&[M::CONTROL, M::SHIFT], 36).plain_keys(), "Ctrl+Shift+Enter");
    assert_eq!(Gesture::Hold(M::of(&[M::OPTION, M::RIGHT_OPTION])).plain_keys(), "Right Alt");
}

#[test]
fn a_taken_wake_row_keeps_saying_so_until_a_shortcut_registers() {
    run(async {
        let wake_notice = |recorders: &ShortcutRecorders| recorders.rows()[3].notice.clone();
        let (refusing, _saved, _checks) = recorders(shared_input(), Some("still taken".into()));
        refusing.mark_taken(ShortcutRole::Wake, "another app");
        let taken = wake_notice(&refusing).expect("the row names the app holding the shortcut");
        assert!(taken.ends_with(" is taken by another app. Pick another."), "{taken}");

        refusing.toggle(ShortcutRole::Wake);
        assert_eq!(wake_notice(&refusing), None, "a recording row shows no notice");
        refusing.toggle(ShortcutRole::Wake);
        assert_eq!(wake_notice(&refusing), Some(taken.clone()), "after a cancelled recording");

        refusing.choose(ShortcutRole::Wake, chord(&[M::CONTROL, M::COMMAND], 31));
        assert_eq!(refusing.error().as_deref(), Some("still taken"));
        assert_eq!(wake_notice(&refusing), Some(taken), "after a refused choice");

        let (accepting, _saved, _checks) = recorders(shared_input(), None);
        accepting.mark_taken(ShortcutRole::Wake, "another app");
        accepting.choose(ShortcutRole::Wake, chord(&[M::CONTROL, M::COMMAND], 31));
        assert_eq!(wake_notice(&accepting), None);
        accepting.toggle(ShortcutRole::Wake);
        accepting.toggle(ShortcutRole::Wake);
        assert_eq!(wake_notice(&accepting), None);
    });
}
