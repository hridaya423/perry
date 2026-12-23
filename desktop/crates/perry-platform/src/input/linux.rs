use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use x11rb::CURRENT_TIME;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, GrabStatus, KeyButMask};
use x11rb::wrapper::ConnectionExt as _;

use super::tracker::{ClickCounter, Fanout, KeyTracker};
use super::{InputEvent, InputKind, InputMonitor, PointerEvent, PointerEventKind, monotonic};
use crate::displays::layout::DesktopLayout;
use crate::geometry::Point;
use crate::hotkeys::keymap::evdev_to_mac;
use crate::service::{Events, ServiceError, ServiceResult};
use crate::workspace::linux::current_session;
use crate::workspace::rules::LinuxSession;
use crate::workspace::x11::{X11, x11_error};

/// GTK's defaults; X11 publishes no double-click setting of its own.
const DOUBLE_CLICK_SECONDS: f64 = 0.4;
const DOUBLE_CLICK_SLOP: f64 = 5.0;
const LAYOUT_REFRESH: Duration = Duration::from_secs(1);
/// X11 key codes are evdev codes plus 8 under the evdev rules every current server uses.
const EVDEV_OFFSET: u32 = 8;

const NO_DESKTOP: &str = "Perry found no graphical desktop. Start Perry from inside your desktop session.";
const WAYLAND_NO_GLOBAL_INPUT: &str = "On Wayland, apps can’t see keys or clicks outside their own windows, so this \
    part of Perry is off. To use it, sign in to an X11 (Xorg) session.";
const OLD_X_SERVER: &str = "Your X server is too old for Perry to notice keys and clicks: it needs XInput 2.2.";
const KEYBOARD_HELD: &str =
    "Another app is holding the keyboard. Close its open menu or shortcut recorder, then try again.";

#[derive(Debug, Default)]
struct Shared {
    keys: Fanout<InputEvent>,
    pointer: Fanout<InputEvent>,
}

struct Session {
    x11: X11,
}

impl Session {
    fn select(&self, shared: &Shared) -> ServiceResult<()> {
        let mut mask = XIEventMask::from(0u32);
        if shared.keys.live() {
            mask = mask | XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE;
        }
        if shared.pointer.live() {
            mask = mask | XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE | XIEventMask::RAW_MOTION;
        }
        let masks = [EventMask { deviceid: u16::from(Device::ALL_MASTER), mask: vec![mask] }];
        self.x11.connection.xinput_xi_select_events(self.x11.root, &masks).map_err(x11_error)?;
        self.x11.connection.sync().map_err(x11_error)
    }

    fn on_own_window(&self) -> bool {
        let own = std::process::id();
        let mut window = self.x11.root;
        for _ in 0..16 {
            let Some(reply) = self.x11.connection.query_pointer(window).ok().and_then(|cookie| cookie.reply().ok())
            else {
                return false;
            };
            if reply.child == x11rb::NONE {
                return false;
            }
            window = reply.child;
            if self.x11.process_id(window) == own {
                return true;
            }
        }
        false
    }

    fn pointer(&self) -> Option<(Point, KeyButMask)> {
        let reply = self.x11.connection.query_pointer(self.x11.root).ok()?.reply().ok()?;
        Some((Point::new(f64::from(reply.root_x), f64::from(reply.root_y)), reply.mask))
    }
}

struct Reader {
    session: Arc<Session>,
    shared: Arc<Shared>,
    keys: KeyTracker,
    clicks: ClickCounter,
    last_click: u32,
    left_down: bool,
    layout: DesktopLayout,
    layout_at: Instant,
}

enum Raw {
    Key(u32, bool),
    Button(u32, bool),
    Motion,
}

fn raw(event: Event) -> Option<Raw> {
    Some(match event {
        Event::XinputRawKeyPress(event) => Raw::Key(event.detail, true),
        Event::XinputRawKeyRelease(event) => Raw::Key(event.detail, false),
        Event::KeyPress(event) => Raw::Key(u32::from(event.detail), true),
        Event::KeyRelease(event) => Raw::Key(u32::from(event.detail), false),
        Event::XinputRawButtonPress(event) => Raw::Button(event.detail, true),
        Event::XinputRawButtonRelease(event) => Raw::Button(event.detail, false),
        Event::XinputRawMotion(_) => Raw::Motion,
        _ => return None,
    })
}

impl Reader {
    fn location(&mut self) -> Option<Point> {
        if self.layout_at.elapsed() >= LAYOUT_REFRESH {
            self.layout = self.session.x11.layout();
            self.layout_at = Instant::now();
        }
        let (physical, _) = self.session.pointer()?;
        Some(self.layout.to_logical_point(physical))
    }

    fn batch(&mut self, events: Vec<Raw>) {
        let pointed = events.iter().any(|event| !matches!(event, Raw::Key(..)));
        let location = if pointed { self.location() } else { None };
        let own = events.iter().any(|event| matches!(event, Raw::Button(..))) && self.session.on_own_window();
        for event in events {
            match event {
                Raw::Key(code, pressed) => {
                    let key_code = code
                        .checked_sub(EVDEV_OFFSET)
                        .and_then(|evdev| u16::try_from(evdev).ok())
                        .and_then(evdev_to_mac)
                        .and_then(|mac| u16::try_from(mac).ok());
                    if let Some(event) = self.keys.key(key_code, pressed, false, monotonic()).event {
                        self.shared.keys.send(InputEvent::Key(event));
                    }
                }
                Raw::Button(button, pressed) => {
                    if let Some(location) = location {
                        self.button(button, pressed, location, own);
                    }
                }
                Raw::Motion => {
                    if let Some(location) = location {
                        let kind = if self.left_down { PointerEventKind::LeftDragged } else { PointerEventKind::Moved };
                        self.send(kind, location, 0, false);
                    }
                }
            }
        }
    }

    fn button(&mut self, button: u32, pressed: bool, location: Point, on_own_window: bool) {
        let timestamp = monotonic();
        let press = |reader: &mut Self, button: u8| {
            reader.last_click =
                reader.clicks.press(button, location, timestamp, DOUBLE_CLICK_SECONDS, DOUBLE_CLICK_SLOP);
            reader.last_click
        };
        let (kind, count) = match (button, pressed) {
            (1, true) => {
                self.left_down = true;
                (PointerEventKind::LeftDown, press(self, 1))
            }
            (1, false) => {
                self.left_down = false;
                (PointerEventKind::LeftUp, self.last_click)
            }
            (3, true) => (PointerEventKind::RightDown, press(self, 3)),
            (3, false) => (PointerEventKind::RightUp, self.last_click),
            (4..=7, true) => (PointerEventKind::Scroll, 0),
            _ => return,
        };
        self.send(kind, location, count, on_own_window);
    }

    fn send(&self, kind: PointerEventKind, location: Point, click_count: u32, on_own_window: bool) {
        let modifiers = self.keys.flags();
        let event = PointerEvent { kind, location, modifiers, click_count, timestamp: monotonic(), on_own_window };
        self.shared.pointer.send(InputEvent::Pointer(event));
    }

    fn run(mut self, owner: Weak<Mutex<Option<Arc<Session>>>>) {
        let session = self.session.clone();
        let connection = &session.x11.connection;
        while let Ok(first) = connection.wait_for_event() {
            let mut events: Vec<Raw> = raw(first).into_iter().collect();
            while let Ok(Some(event)) = connection.poll_for_event() {
                events.extend(raw(event));
            }
            if !events.is_empty() {
                self.batch(events);
            }
        }
        if let Some(owner) = owner.upgrade() {
            owner.lock().unwrap_or_else(|poison| poison.into_inner()).take();
        }
        self.shared.keys.close();
        self.shared.pointer.close();
    }
}

enum Backend {
    X11(Arc<Mutex<Option<Arc<Session>>>>),
    Wayland,
}

/// X11: XInput 2.2 raw key, button and motion events on the root window,
/// which arrive whatever window has focus or another client's grab, with the
/// pointer read by `QueryPointer` once per batch of events. Key codes are
/// evdev codes, so keys map by position as macOS key codes do. Capturing keys
/// grabs the keyboard, so no other client sees them; Xorg then stops raw key
/// events, so the keys come from the core events the grab delivers. A lost
/// connection ends every stream; subscribing again reconnects.
///
/// Wayland gives no client global keys or pointer: subscribing is refused
/// with `NotAvailable`, and hold-to-talk runs on a portal chord
/// ([`crate::global_hotkeys::SystemGlobalHotkeys`]).
pub struct SystemInputMonitor {
    backend: Backend,
    shared: Arc<Shared>,
}

impl SystemInputMonitor {
    pub fn start() -> ServiceResult<Self> {
        let session = current_session().ok_or_else(|| ServiceError::NotAvailable(NO_DESKTOP.into()))?;
        let backend = match session {
            LinuxSession::X11 => Backend::X11(Arc::default()),
            LinuxSession::Wayland => Backend::Wayland,
        };
        Ok(Self { backend, shared: Arc::default() })
    }

    fn session(&self) -> ServiceResult<Arc<Session>> {
        let Backend::X11(slot) = &self.backend else {
            return Err(ServiceError::NotAvailable(WAYLAND_NO_GLOBAL_INPUT.into()));
        };
        let mut current = slot.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(session) = current.as_ref() {
            return Ok(session.clone());
        }
        let x11 = X11::connect()?;
        let version = x11.connection.xinput_xi_query_version(2, 2).map_err(x11_error)?.reply().map_err(x11_error)?;
        if (version.major_version, version.minor_version) < (2, 2) {
            return Err(ServiceError::NotAvailable(OLD_X_SERVER.into()));
        }
        let session = Arc::new(Session { x11 });
        let mut keys = KeyTracker::default();
        if let Some((_, mask)) = session.pointer() {
            keys.set_caps_lock(mask.contains(KeyButMask::LOCK));
        }
        let reader = Reader {
            session: session.clone(),
            shared: self.shared.clone(),
            keys,
            clicks: ClickCounter::default(),
            last_click: 0,
            left_down: false,
            layout: session.x11.layout(),
            layout_at: Instant::now(),
        };
        let owner = Arc::downgrade(slot);
        std::thread::Builder::new()
            .name("perry-input".into())
            .spawn(move || reader.run(owner))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        *current = Some(session.clone());
        Ok(session)
    }
}

impl InputMonitor for SystemInputMonitor {
    fn subscribe(&self, kind: InputKind) -> ServiceResult<Events<InputEvent>> {
        let session = self.session()?;
        let events = match kind {
            InputKind::Keys => self.shared.keys.subscribe(),
            InputKind::Pointer => self.shared.pointer.subscribe(),
        };
        session.select(&self.shared)?;
        Ok(events)
    }

    fn pointer_location(&self) -> Option<Point> {
        let session = self.session().ok()?;
        let (physical, _) = session.pointer()?;
        Some(session.x11.layout().to_logical_point(physical))
    }

    fn capture_keys(&self, capture: bool) -> ServiceResult<()> {
        let session = self.session()?;
        let connection = &session.x11.connection;
        if !capture {
            connection.ungrab_keyboard(CURRENT_TIME).map_err(x11_error)?;
            return connection.sync().map_err(x11_error);
        }
        let reply = connection
            .grab_keyboard(false, session.x11.root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
            .map_err(x11_error)?
            .reply()
            .map_err(x11_error)?;
        if reply.status == GrabStatus::SUCCESS { Ok(()) } else { Err(ServiceError::Denied(KEYBOARD_HELD.into())) }
    }
}
