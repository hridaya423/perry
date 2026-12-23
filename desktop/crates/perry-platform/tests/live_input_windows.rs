//! Live tests of the Windows input hooks and hotkeys. They inject keys with
//! `SendInput` into the logged-in session, so they run only when the owner
//! frees the PC's desktop.
#![cfg(windows)]

use std::time::{Duration, Instant};

use perry_platform::global_hotkeys::{Chord, GlobalHotkeys, HotkeyEvent, SystemGlobalHotkeys};
use perry_platform::input::{InputEvent, InputKind, InputMonitor, KeyEvent, KeyEventKind, SystemInputMonitor};
use perry_platform::service::Events;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE, SendInput, VIRTUAL_KEY,
};

const CONTROL: u64 = 0x40000;
const OPTION: u64 = 0x80000;
const COMMAND: u64 = 0x100000;
const VK_LCONTROL: u16 = 0xA2;
const VK_LMENU: u16 = 0xA4;
const VK_RMENU: u16 = 0xA5;
const VK_SPACE: u16 = 0x20;
const VK_LWIN: u16 = 0x5B;

fn key(virtual_key: u16, scan: u16, pressed: bool, extended: bool) -> INPUT {
    let mut flags = if pressed { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if scan != 0 && virtual_key == 0 {
        flags |= KEYEVENTF_SCANCODE;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(virtual_key), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn send(inputs: &[INPUT]) {
    // SAFETY: keyboard INPUTs with the size Windows expects.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    assert_eq!(sent as usize, inputs.len());
}

fn next<T>(events: &mut Events<T>, mut wanted: impl FnMut(&T) -> bool) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match events.try_recv() {
            Ok(event) if wanted(&event) => return Some(event),
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

fn flags(events: &mut Events<InputEvent>) -> Vec<KeyEvent> {
    let mut seen = Vec::new();
    while let Some(InputEvent::Key(key)) = next(events, |event| matches!(event, InputEvent::Key(_))) {
        seen.push(key);
        if key.modifiers & (CONTROL | OPTION | COMMAND) == 0 {
            break;
        }
    }
    seen
}

#[test]
#[ignore = "live: injects keys into the logged-in Windows desktop"]
fn live_desktop_hook_reports_a_control_alt_hold_and_its_release() {
    let monitor = SystemInputMonitor::start().unwrap();
    let mut events = monitor.subscribe(InputKind::Keys).unwrap();
    let sent = Instant::now();
    send(&[key(VK_LCONTROL, 0x1D, true, false), key(VK_LMENU, 0x38, true, false)]);
    std::thread::sleep(Duration::from_millis(300));
    send(&[key(VK_LMENU, 0x38, false, false), key(VK_LCONTROL, 0x1D, false, false)]);
    let seen = flags(&mut events);
    println!("windows hook latency to the last event: {:?}", sent.elapsed());
    let kinds: Vec<_> = seen.iter().map(|key| (key.kind, key.modifiers & (CONTROL | OPTION))).collect();
    assert_eq!(
        kinds,
        [
            (KeyEventKind::FlagsChanged, CONTROL),
            (KeyEventKind::FlagsChanged, CONTROL | OPTION),
            (KeyEventKind::FlagsChanged, CONTROL),
            (KeyEventKind::FlagsChanged, 0),
        ]
    );
}

#[test]
#[ignore = "live: injects keys into the logged-in Windows desktop"]
fn live_desktop_hook_drops_the_control_altgr_sends() {
    let monitor = SystemInputMonitor::start().unwrap();
    let mut events = monitor.subscribe(InputKind::Keys).unwrap();
    send(&[key(VK_LCONTROL, 0x21D, true, false), key(VK_RMENU, 0x38, true, true)]);
    send(&[key(VK_RMENU, 0x38, false, true), key(VK_LCONTROL, 0x21D, false, false)]);
    let seen = flags(&mut events);
    assert!(seen.iter().all(|key| key.modifiers & CONTROL == 0), "{seen:?}");
    assert_eq!(seen.first().map(|key| key.modifiers & (OPTION | 0x40)), Some(OPTION | 0x40));
}

#[test]
#[ignore = "live: injects keys into the logged-in Windows desktop"]
fn live_desktop_hotkey_reports_press_and_release() {
    let hotkeys = SystemGlobalHotkeys::start().unwrap();
    let mut events = hotkeys.events();
    hotkeys.register("perry.dictate", Chord { key_code: 0x31, modifiers: OPTION | COMMAND }).unwrap();
    send(&[key(VK_LMENU, 0x38, true, false), key(VK_LWIN, 0x5B, true, true), key(VK_SPACE, 0x39, true, false)]);
    assert_eq!(next(&mut events, |_| true), Some(HotkeyEvent::Activated("perry.dictate".into())));
    std::thread::sleep(Duration::from_millis(200));
    send(&[key(VK_SPACE, 0x39, false, false), key(VK_LWIN, 0x5B, false, true), key(VK_LMENU, 0x38, false, false)]);
    assert_eq!(next(&mut events, |_| true), Some(HotkeyEvent::Deactivated("perry.dictate".into())));
}
