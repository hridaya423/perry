//! Live tests of the X11 input monitor and global hotkeys. `live/desktop-x11.sh`
//! runs them under Xvfb, so the XTest input they send reaches no real screen.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use perry_platform::geometry::Point;
use perry_platform::global_hotkeys::{Chord, GlobalHotkeys, HotkeyEvent, SystemGlobalHotkeys};
use perry_platform::input::{
    InputEvent, InputKind, InputMonitor, KeyEvent, KeyEventKind, PointerEventKind, SystemInputMonitor,
};
use perry_platform::service::{Events, ServiceError};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, CreateWindowAux, GrabMode, GrabStatus, PropMode, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION: u8 = 6;
const LEFT_CONTROL: u8 = 37;
const LEFT_ALT: u8 = 64;
const SUPER: u8 = 133;
const SPACE: u8 = 65;
const A: u8 = 38;
const CONTROL: u64 = 0x40000;
const OPTION: u64 = 0x80000;
const COMMAND: u64 = 0x100000;

struct Xtest {
    connection: RustConnection,
    root: u32,
}

impl Xtest {
    fn connect() -> Self {
        let (connection, screen) = RustConnection::connect(None).unwrap();
        let root = connection.setup().roots[screen].root;
        Self { connection, root }
    }

    fn send(&self, kind: u8, detail: u8, x: i16, y: i16) {
        self.connection.xtest_fake_input(kind, detail, 0, self.root, x, y, 0).unwrap();
        self.connection.sync().unwrap();
    }

    fn key(&self, keycode: u8, pressed: bool) {
        self.send(if pressed { KEY_PRESS } else { KEY_RELEASE }, keycode, 0, 0);
    }
}

fn next<T: std::fmt::Debug>(events: &mut Events<T>, mut wanted: impl FnMut(&T) -> bool) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut skipped = Vec::new();
    while Instant::now() < deadline {
        match events.try_recv() {
            Ok(event) if wanted(&event) => return event,
            Ok(event) => skipped.push(event),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("no matching event within 5 s; saw {skipped:?}");
}

fn key(events: &mut Events<InputEvent>) -> KeyEvent {
    match next(events, |event| matches!(event, InputEvent::Key(_))) {
        InputEvent::Key(key) => key,
        InputEvent::Pointer(_) => unreachable!(),
    }
}

#[test]
#[ignore = "live: needs an X11 display with XInput 2.2 and XTest (live/desktop-x11.sh)"]
fn live_x11_input_reports_a_modifier_hold_and_its_release() {
    let monitor = SystemInputMonitor::start().unwrap();
    let mut events = monitor.subscribe(InputKind::Keys).unwrap();
    let xtest = Xtest::connect();
    let sent = Instant::now();
    xtest.key(LEFT_CONTROL, true);
    let control = key(&mut events);
    println!("x11 raw key latency: {:?}", sent.elapsed());
    xtest.key(LEFT_ALT, true);
    let both = key(&mut events);
    xtest.key(LEFT_ALT, false);
    let alt_up = key(&mut events);
    xtest.key(LEFT_CONTROL, false);
    let none = key(&mut events);
    assert_eq!((control.kind, control.key_code, control.modifiers), (KeyEventKind::FlagsChanged, 0x3B, CONTROL | 0x1));
    assert_eq!((both.key_code, both.modifiers), (0x3A, CONTROL | 0x1 | OPTION | 0x20));
    assert_eq!(alt_up.modifiers, CONTROL | 0x1);
    assert_eq!(none.modifiers & (CONTROL | OPTION), 0);
}

#[test]
#[ignore = "live: needs an X11 display with XInput 2.2 and XTest (live/desktop-x11.sh)"]
fn live_x11_input_reports_keys_down_and_up_with_the_held_modifiers() {
    let monitor = SystemInputMonitor::start().unwrap();
    let mut events = monitor.subscribe(InputKind::Keys).unwrap();
    let xtest = Xtest::connect();
    xtest.key(LEFT_ALT, true);
    xtest.key(A, true);
    xtest.key(A, false);
    xtest.key(LEFT_ALT, false);
    let down = next(&mut events, |event| matches!(event, InputEvent::Key(key) if key.kind == KeyEventKind::Down));
    let up = next(&mut events, |event| matches!(event, InputEvent::Key(key) if key.kind == KeyEventKind::Up));
    let (InputEvent::Key(down), InputEvent::Key(up)) = (down, up) else { unreachable!() };
    assert_eq!((down.key_code, down.modifiers & OPTION, down.is_repeat), (0x00, OPTION, false));
    assert_eq!(up.key_code, 0x00);
}

#[test]
#[ignore = "live: needs an X11 display with XInput 2.2 and XTest (live/desktop-x11.sh)"]
fn live_x11_input_marks_presses_on_this_processs_own_windows() {
    let monitor = SystemInputMonitor::start().unwrap();
    let mut events = monitor.subscribe(InputKind::Pointer).unwrap();
    let xtest = Xtest::connect();
    let connection = &xtest.connection;
    let window = connection.generate_id().unwrap();
    let screen = &connection.setup().roots[0];
    connection
        .create_window(
            screen.root_depth,
            window,
            xtest.root,
            100,
            100,
            200,
            200,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new().override_redirect(1).background_pixel(screen.white_pixel),
        )
        .unwrap();
    let pid = connection.intern_atom(false, b"_NET_WM_PID").unwrap().reply().unwrap().atom;
    connection.change_property32(PropMode::REPLACE, window, pid, AtomEnum::CARDINAL, &[std::process::id()]).unwrap();
    connection.map_window(window).unwrap();
    connection.sync().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let mut press_at = |x: i16, y: i16| {
        xtest.send(MOTION, 0, x, y);
        xtest.send(BUTTON_PRESS, 1, 0, 0);
        xtest.send(BUTTON_RELEASE, 1, 0, 0);
        let down =
            next(&mut events, |event| matches!(event, InputEvent::Pointer(p) if p.kind == PointerEventKind::LeftDown));
        let up =
            next(&mut events, |event| matches!(event, InputEvent::Pointer(p) if p.kind == PointerEventKind::LeftUp));
        let (InputEvent::Pointer(down), InputEvent::Pointer(up)) = (down, up) else { unreachable!() };
        (down.on_own_window, up.on_own_window)
    };
    assert_eq!(press_at(200, 200), (true, true), "a press on this process's window");
    assert_eq!(press_at(600, 600), (false, false), "a press beside it");
    connection.destroy_window(window).unwrap();
    connection.sync().unwrap();
}

#[test]
#[ignore = "live: needs an X11 display with XInput 2.2 and XTest (live/desktop-x11.sh)"]
fn live_x11_input_reports_pointer_moves_and_clicks_in_points() {
    let monitor = SystemInputMonitor::start().unwrap();
    let mut events = monitor.subscribe(InputKind::Pointer).unwrap();
    let xtest = Xtest::connect();
    xtest.send(MOTION, 0, 321, 234);
    let moved = next(&mut events, |event| {
        matches!(event, InputEvent::Pointer(pointer) if pointer.kind == PointerEventKind::Moved
            && pointer.location == Point::new(321.0, 234.0))
    });
    xtest.send(BUTTON_PRESS, 1, 0, 0);
    xtest.send(BUTTON_RELEASE, 1, 0, 0);
    xtest.send(BUTTON_PRESS, 1, 0, 0);
    xtest.send(BUTTON_RELEASE, 1, 0, 0);
    let first =
        next(&mut events, |event| matches!(event, InputEvent::Pointer(p) if p.kind == PointerEventKind::LeftDown));
    let second =
        next(&mut events, |event| matches!(event, InputEvent::Pointer(p) if p.kind == PointerEventKind::LeftDown));
    let (InputEvent::Pointer(moved), InputEvent::Pointer(first), InputEvent::Pointer(second)) = (moved, first, second)
    else {
        unreachable!()
    };
    assert_eq!(moved.click_count, 0);
    assert!(!moved.on_own_window && !first.on_own_window);
    assert_eq!((first.click_count, second.click_count), (1, 2));
    assert_eq!(monitor.pointer_location(), Some(Point::new(321.0, 234.0)));
}

#[test]
#[ignore = "live: needs an X11 display with XInput 2.2 and XTest (live/desktop-x11.sh)"]
fn live_x11_capture_grabs_the_keyboard_until_released() {
    let monitor = SystemInputMonitor::start().unwrap();
    let _events = monitor.subscribe(InputKind::Keys).unwrap();
    let other = Xtest::connect();
    let grab = |connection: &RustConnection, root: u32| {
        connection.grab_keyboard(false, root, 0u32, GrabMode::ASYNC, GrabMode::ASYNC).unwrap().reply().unwrap().status
    };
    monitor.capture_keys(true).unwrap();
    assert_eq!(grab(&other.connection, other.root), GrabStatus::ALREADY_GRABBED);
    monitor.capture_keys(false).unwrap();
    assert_eq!(grab(&other.connection, other.root), GrabStatus::SUCCESS);
    other.connection.ungrab_keyboard(0u32).unwrap();
    other.connection.sync().unwrap();
}

#[test]
#[ignore = "live: needs an X11 display with XInput 2.2 and XTest (live/desktop-x11.sh)"]
fn live_x11_captured_keys_still_reach_the_subscriber_once() {
    let monitor = SystemInputMonitor::start().unwrap();
    let mut events = monitor.subscribe(InputKind::Keys).unwrap();
    monitor.capture_keys(true).unwrap();
    let xtest = Xtest::connect();
    xtest.key(LEFT_CONTROL, true);
    let control = key(&mut events);
    xtest.key(A, true);
    let down = next(&mut events, |event| matches!(event, InputEvent::Key(key) if key.kind == KeyEventKind::Down));
    xtest.key(A, false);
    xtest.key(LEFT_CONTROL, false);
    let up = next(&mut events, |event| matches!(event, InputEvent::Key(key) if key.kind == KeyEventKind::Up));
    let released =
        next(&mut events, |event| matches!(event, InputEvent::Key(key) if key.kind == KeyEventKind::FlagsChanged));
    monitor.capture_keys(false).unwrap();
    let (InputEvent::Key(down), InputEvent::Key(up), InputEvent::Key(released)) = (down, up, released) else {
        unreachable!()
    };
    assert_eq!((control.kind, control.modifiers & CONTROL), (KeyEventKind::FlagsChanged, CONTROL));
    assert_eq!((down.key_code, down.modifiers & CONTROL, down.is_repeat), (0x00, CONTROL, false));
    assert_eq!(up.key_code, 0x00);
    assert_eq!(released.modifiers & CONTROL, 0);
    std::thread::sleep(Duration::from_millis(200));
    let extra: Vec<InputEvent> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert!(extra.is_empty(), "keys arrived twice: {extra:?}");
}

#[test]
#[ignore = "live: needs an X11 display with XTest (live/desktop-x11.sh)"]
fn live_x11_hotkey_reports_press_and_release_once_and_refuses_a_taken_chord() {
    let hotkeys = SystemGlobalHotkeys::start().unwrap();
    let mut events = hotkeys.events();
    let dictate = Chord { key_code: 0x31, modifiers: OPTION | COMMAND };
    hotkeys.register("perry.dictate", dictate).unwrap();
    let xtest = Xtest::connect();
    xtest.key(LEFT_ALT, true);
    xtest.key(SUPER, true);
    xtest.key(SPACE, true);
    xtest.key(SPACE, true);
    xtest.key(SPACE, false);
    xtest.key(SUPER, false);
    xtest.key(LEFT_ALT, false);
    assert_eq!(next(&mut events, |_| true), HotkeyEvent::Activated("perry.dictate".into()));
    assert_eq!(next(&mut events, |_| true), HotkeyEvent::Deactivated("perry.dictate".into()));
    let other = SystemGlobalHotkeys::start().unwrap();
    assert!(matches!(other.register("other", dictate), Err(ServiceError::Denied(_))));
    hotkeys.unregister("perry.dictate");
    other.register("other", dictate).unwrap();
}
