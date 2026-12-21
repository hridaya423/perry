use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, KeyPressEvent, ModMask};
use x11rb::wrapper::ConnectionExt as _;
use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::{Chord, GlobalHotkeys, HotkeyEvent};
use crate::input::tracker::Fanout;
use crate::service::{Events, ServiceError, ServiceResult};
use crate::window_capture::portal::{PORTAL, PORTAL_PATH, PortalInterface, field, portal_call, portal_failed};
use crate::workspace::linux::current_session;
use crate::workspace::rules::LinuxSession;
use crate::workspace::x11::{X11, x11_error};

/// Caps Lock (Lock) and Num Lock (Mod2 under every common keymap) must not stop a chord.
const LOCKS: [u16; 4] = [0, 0x2, 0x10, 0x12];
const CHORD_MASK: u16 = 0x1 | 0x4 | 0x8 | 0x40;

const GLOBAL_SHORTCUTS: PortalInterface = PortalInterface {
    name: "org.freedesktop.portal.GlobalShortcuts",
    label: "GlobalShortcuts portal",
    request: "the shortcut request",
    declined: "the shortcut was declined",
};
/// Registrations arriving together are bound in one portal dialog.
const BIND_SETTLE: Duration = Duration::from_millis(300);

struct Grab {
    mask: u16,
    keycode: u8,
    held: bool,
}

struct X11Hotkeys {
    x11: X11,
    grabs: Mutex<BTreeMap<String, Grab>>,
}

impl X11Hotkeys {
    fn ungrab(&self, grab: &Grab) {
        for lock in LOCKS {
            let _ = self.x11.connection.ungrab_key(grab.keycode, self.x11.root, ModMask::from(grab.mask | lock));
        }
        let _ = self.x11.connection.sync();
    }

    fn register(&self, id: &str, chord: Chord) -> ServiceResult<()> {
        let (mask, keycode) =
            chord.x11().ok_or_else(|| ServiceError::NotAvailable(format!("{chord:?} has no key on X11")))?;
        self.unregister(id);
        let grab = Grab { mask, keycode, held: false };
        for lock in LOCKS {
            let grabbed = self
                .x11
                .connection
                .grab_key(true, self.x11.root, ModMask::from(mask | lock), keycode, GrabMode::ASYNC, GrabMode::ASYNC)
                .map_err(x11_error)?
                .check();
            if grabbed.is_err() {
                self.ungrab(&grab);
                return Err(ServiceError::Denied(format!("{chord:?} is taken by another app")));
            }
        }
        self.grabs.lock().unwrap_or_else(|poison| poison.into_inner()).insert(id.into(), grab);
        Ok(())
    }

    fn unregister(&self, id: &str) {
        let removed = self.grabs.lock().unwrap_or_else(|poison| poison.into_inner()).remove(id);
        if let Some(grab) = removed {
            self.ungrab(&grab);
        }
    }

    fn key(&self, event: &KeyPressEvent, pressed: bool) -> Option<HotkeyEvent> {
        let state = u16::from(event.state) & CHORD_MASK;
        let mut grabs = self.grabs.lock().unwrap_or_else(|poison| poison.into_inner());
        let (id, grab) = grabs.iter_mut().find(|(_, grab)| {
            grab.keycode == event.detail && if pressed { grab.mask == state } else { grab.held }
        })?;
        if grab.held == pressed {
            return None;
        }
        grab.held = pressed;
        Some(if pressed { HotkeyEvent::Activated(id.clone()) } else { HotkeyEvent::Deactivated(id.clone()) })
    }

    /// Autorepeat sends a release and a press with the same time.
    fn run(self: Arc<Self>, events: Arc<Fanout<HotkeyEvent>>) {
        let connection = &self.x11.connection;
        let mut pending: Option<Event> = None;
        loop {
            let event = match pending.take().map(Ok).unwrap_or_else(|| connection.wait_for_event()) {
                Ok(event) => event,
                Err(_) => return,
            };
            let hotkey = match event {
                Event::KeyPress(press) => self.key(&press, true),
                Event::KeyRelease(release) => {
                    let _ = connection.flush();
                    match connection.poll_for_event() {
                        Ok(Some(Event::KeyPress(next))) if next.detail == release.detail && next.time == release.time => {
                            None
                        }
                        Ok(next) => {
                            pending = next;
                            self.key(&release, false)
                        }
                        Err(_) => return,
                    }
                }
                _ => None,
            };
            if let Some(hotkey) = hotkey {
                events.send(hotkey);
            }
        }
    }
}

struct PortalHotkeys {
    chords: Mutex<BTreeMap<String, Chord>>,
    changed: Mutex<mpsc::Sender<()>>,
}

fn shortcuts(chords: &BTreeMap<String, Chord>) -> Vec<(String, HashMap<&'static str, Value<'static>>)> {
    chords
        .iter()
        .filter_map(|(id, chord)| {
            let trigger = chord.portal_trigger()?;
            Some((
                id.clone(),
                HashMap::from([("description", Value::from(id.clone())), ("preferred_trigger", Value::from(trigger))]),
            ))
        })
        .collect()
}

fn bind(connection: &Connection, chords: &BTreeMap<String, Chord>) -> ServiceResult<String> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let create_token = format!("perry_create_{id}");
    let created = portal_call(
        connection,
        &GLOBAL_SHORTCUTS,
        "CreateSession",
        &create_token,
        &(HashMap::from([
            ("handle_token", Value::from(create_token.as_str())),
            ("session_handle_token", Value::from(format!("perry_shortcuts_{id}"))),
        ]),),
    )?;
    let session = field::<String>(&created, "session_handle")
        .ok_or_else(|| ServiceError::Failed("the portal gave no session".into()))?;
    let path = OwnedObjectPath::try_from(session.as_str()).map_err(|error| ServiceError::Failed(error.to_string()))?;
    let bind_token = format!("perry_bind_{id}");
    portal_call(
        connection,
        &GLOBAL_SHORTCUTS,
        "BindShortcuts",
        &bind_token,
        &(&path, shortcuts(chords), "", HashMap::from([("handle_token", Value::from(bind_token.as_str()))])),
    )?;
    Ok(session)
}

fn close(connection: &Connection, session: &str) {
    let _ = connection.call_method(Some(PORTAL), session, Some("org.freedesktop.portal.Session"), "Close", &());
}

impl PortalHotkeys {
    fn binder(self: Arc<Self>, connection: Connection, changes: mpsc::Receiver<()>, session: Arc<Mutex<Option<String>>>) {
        while changes.recv().is_ok() {
            while changes.recv_timeout(BIND_SETTLE).is_ok() {}
            let chords = self.chords.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
            let previous = session.lock().unwrap_or_else(|poison| poison.into_inner()).take();
            if let Some(previous) = previous {
                close(&connection, &previous);
            }
            if chords.is_empty() {
                continue;
            }
            if let Ok(bound) = bind(&connection, &chords) {
                *session.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(bound);
            }
        }
    }
}

fn listen(connection: &Connection, events: Arc<Fanout<HotkeyEvent>>, session: Arc<Mutex<Option<String>>>) {
    let Ok(rule) =
        MatchRule::builder().msg_type(MessageType::Signal).interface(GLOBAL_SHORTCUTS.name).map(|builder| builder.build())
    else {
        return;
    };
    let Ok(messages) = MessageIterator::for_match_rule(rule, connection, None) else { return };
    for message in messages.flatten() {
        let header = message.header();
        let activated = match header.member().map(|member| member.as_str()) {
            Some("Activated") => true,
            Some("Deactivated") => false,
            _ => continue,
        };
        let Ok((from, id, _, _)) =
            message.body().deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
        else {
            continue;
        };
        let current = session.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
        if current.as_deref() != Some(from.as_str()) {
            continue;
        }
        events.send(if activated { HotkeyEvent::Activated(id) } else { HotkeyEvent::Deactivated(id) });
    }
}

enum Backend {
    X11(Arc<X11Hotkeys>),
    Portal(Arc<PortalHotkeys>),
}

/// X11: `XGrabKey` on the root window, under every Caps Lock and Num Lock
/// state; a chord another client grabbed is refused as taken. Press and
/// release are reported, with autorepeat filtered out.
///
/// Wayland: the `org.freedesktop.portal.GlobalShortcuts` portal. Every
/// registration is bound in one session, a short moment after the last
/// change, so a burst of registrations shows the portal's dialog once;
/// `register` answers before the person has chosen. The chord is only the
/// preferred trigger: the person may bind another, or none. The portal
/// reports `Deactivated` on release.
pub struct SystemGlobalHotkeys {
    backend: Backend,
    events: Arc<Fanout<HotkeyEvent>>,
}

impl SystemGlobalHotkeys {
    pub fn start() -> ServiceResult<Self> {
        let session =
            current_session().ok_or_else(|| ServiceError::NotAvailable("no X11 or Wayland display".into()))?;
        let events = Arc::new(Fanout::default());
        let backend = match session {
            LinuxSession::X11 => {
                let hotkeys = Arc::new(X11Hotkeys { x11: X11::connect()?, grabs: Mutex::default() });
                let (thread_hotkeys, thread_events) = (hotkeys.clone(), events.clone());
                std::thread::Builder::new()
                    .name("perry-hotkeys".into())
                    .spawn(move || thread_hotkeys.run(thread_events))
                    .map_err(|error| ServiceError::Failed(error.to_string()))?;
                Backend::X11(hotkeys)
            }
            LinuxSession::Wayland => Backend::Portal(start_portal(events.clone())?),
        };
        Ok(Self { backend, events })
    }
}

fn start_portal(events: Arc<Fanout<HotkeyEvent>>) -> ServiceResult<Arc<PortalHotkeys>> {
    let connection = Connection::session().map_err(|error| ServiceError::NotAvailable(format!("no session bus: {error}")))?;
    let version: ServiceResult<u32> = connection
        .call_method(
            Some(PORTAL),
            PORTAL_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(GLOBAL_SHORTCUTS.name, "version"),
        )
        .and_then(|reply| reply.body().deserialize::<OwnedValue>())
        .map_err(|error| portal_failed(&GLOBAL_SHORTCUTS, error))
        .and_then(|value| u32::try_from(value).map_err(|error| ServiceError::Failed(error.to_string())));
    version.map_err(|_| ServiceError::NotAvailable("this desktop has no GlobalShortcuts portal".into()))?;
    let (changed, changes) = mpsc::channel();
    let hotkeys = Arc::new(PortalHotkeys { chords: Mutex::default(), changed: Mutex::new(changed) });
    let session = Arc::new(Mutex::new(None));
    let (binder, binder_connection, binder_session) = (hotkeys.clone(), connection.clone(), session.clone());
    std::thread::Builder::new()
        .name("perry-shortcuts".into())
        .spawn(move || binder.binder(binder_connection, changes, binder_session))
        .map_err(|error| ServiceError::Failed(error.to_string()))?;
    std::thread::Builder::new()
        .name("perry-shortcut-events".into())
        .spawn(move || listen(&connection, events, session))
        .map_err(|error| ServiceError::Failed(error.to_string()))?;
    Ok(hotkeys)
}

impl GlobalHotkeys for SystemGlobalHotkeys {
    fn register(&self, id: &str, chord: Chord) -> ServiceResult<()> {
        match &self.backend {
            Backend::X11(hotkeys) => hotkeys.register(id, chord),
            Backend::Portal(portal) => {
                chord
                    .portal_trigger()
                    .ok_or_else(|| ServiceError::NotAvailable(format!("{chord:?} has no key the portal can name")))?;
                portal.chords.lock().unwrap_or_else(|poison| poison.into_inner()).insert(id.into(), chord);
                let _ = portal.changed.lock().unwrap_or_else(|poison| poison.into_inner()).send(());
                Ok(())
            }
        }
    }

    fn unregister(&self, id: &str) {
        match &self.backend {
            Backend::X11(hotkeys) => hotkeys.unregister(id),
            Backend::Portal(portal) => {
                if portal.chords.lock().unwrap_or_else(|poison| poison.into_inner()).remove(id).is_some() {
                    let _ = portal.changed.lock().unwrap_or_else(|poison| poison.into_inner()).send(());
                }
            }
        }
    }

    fn events(&self) -> Events<HotkeyEvent> {
        self.events.subscribe()
    }
}
