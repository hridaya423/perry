use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent,
    SelectionRequestEvent, Window as XWindow, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use super::Clipboard;
use super::formats::{
    ClipboardSnapshot, SNAPSHOT_LIMIT, X11_TEXT_TARGETS, x11_decode_text, x11_encode_text, x11_target_restorable,
    x11_text_target,
};
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::x11::{X11, x11_error};

const READ_TIMEOUT: Duration = Duration::from_secs(1);
const OWN_COUNTED_WAIT: Duration = Duration::from_millis(500);

type Offer = Vec<(Atom, Vec<u8>)>;

fn hidden_window(x11: &X11, events: EventMask) -> ServiceResult<XWindow> {
    let window = x11.connection.generate_id().map_err(x11_error)?;
    x11.connection
        .create_window(
            0,
            window,
            x11.root,
            -10,
            -10,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(events),
        )
        .map_err(x11_error)?;
    Ok(window)
}

fn atom(x11: &X11, name: &str) -> Option<Atom> {
    x11.connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|reply| reply.atom)
}

fn atom_name(x11: &X11, atom: Atom) -> Option<String> {
    x11.connection.get_atom_name(atom).ok()?.reply().ok().map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
}

/// Answers other clients' requests for what Perry put on the clipboard, until another owner takes it,
/// and counts every change of owner.
fn serve(x11: Arc<X11>, window: XWindow, offer: Arc<Mutex<Offer>>, changes: Arc<AtomicU64>) {
    while let Ok(event) = x11.connection.wait_for_event() {
        match event {
            Event::XfixesSelectionNotify(_) => {
                changes.fetch_add(1, Ordering::SeqCst);
            }
            Event::SelectionClear(clear) if clear.selection == x11.atoms.CLIPBOARD => {
                offer.lock().unwrap_or_else(|poison| poison.into_inner()).clear();
            }
            Event::SelectionRequest(request) => answer(&x11, window, &offer, request),
            Event::DestroyNotify(destroyed) if destroyed.window == window => return,
            _ => {}
        }
    }
}

fn answer(x11: &X11, window: XWindow, offer: &Mutex<Offer>, request: SelectionRequestEvent) {
    let offer = offer.lock().unwrap_or_else(|poison| poison.into_inner());
    let property = if request.property == NONE { request.target } else { request.property };
    let served = request.owner == window && request.selection == x11.atoms.CLIPBOARD && !offer.is_empty() && {
        if request.target == x11.atoms.TARGETS {
            let targets: Vec<u32> =
                std::iter::once(x11.atoms.TARGETS).chain(offer.iter().map(|(target, _)| *target)).collect();
            x11.connection
                .change_property32(PropMode::REPLACE, request.requestor, property, AtomEnum::ATOM, &targets)
                .is_ok()
        } else if let Some((target, bytes)) = offer.iter().find(|(target, _)| *target == request.target) {
            bytes.len() + 64 < x11.connection.maximum_request_bytes()
                && x11
                    .connection
                    .change_property8(PropMode::REPLACE, request.requestor, property, *target, bytes)
                    .is_ok()
        } else {
            false
        }
    };
    let notify = SelectionNotifyEvent {
        response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: request.time,
        requestor: request.requestor,
        selection: request.selection,
        target: request.target,
        property: if served { property } else { NONE },
    };
    let _ = x11.connection.send_event(false, request.requestor, EventMask::NO_EVENT, notify);
    let _ = x11.connection.flush();
}

/// A connection of its own for reading the clipboard, so its events never reach the serving thread.
struct Reader {
    x11: X11,
    window: XWindow,
}

impl Reader {
    fn open() -> ServiceResult<Self> {
        let x11 = X11::connect()?;
        let window = hidden_window(&x11, EventMask::PROPERTY_CHANGE)?;
        Ok(Self { x11, window })
    }

    fn next_event(&self, deadline: Instant) -> Option<Event> {
        loop {
            match self.x11.connection.poll_for_event() {
                Ok(Some(event)) => return Some(event),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
                _ => return None,
            }
        }
    }

    /// The bytes the clipboard owner gives for `target`, following the INCR protocol for large values.
    fn read(&self, target: Atom) -> Option<Vec<u8>> {
        let property = self.x11.atoms.PERRY_SELECTION;
        self.x11.connection.delete_property(self.window, property).ok()?;
        self.x11
            .connection
            .convert_selection(self.window, self.x11.atoms.CLIPBOARD, target, property, CURRENT_TIME)
            .ok()?;
        self.x11.connection.flush().ok()?;
        let deadline = Instant::now() + READ_TIMEOUT;
        loop {
            match self.next_event(deadline)? {
                Event::SelectionNotify(notify) if notify.requestor == self.window => {
                    if notify.property == NONE {
                        return None;
                    }
                    break;
                }
                _ => continue,
            }
        }
        let reply = self
            .x11
            .connection
            .get_property(true, self.window, property, AtomEnum::ANY, 0, u32::MAX / 4)
            .ok()?
            .reply()
            .ok()?;
        if reply.type_ != self.x11.atoms.INCR {
            return Some(reply.value);
        }
        self.x11.connection.flush().ok()?;
        let mut bytes = Vec::new();
        let deadline = Instant::now() + READ_TIMEOUT * 5;
        loop {
            match self.next_event(deadline)? {
                Event::PropertyNotify(change)
                    if change.window == self.window
                        && change.atom == property
                        && change.state == x11rb::protocol::xproto::Property::NEW_VALUE =>
                {
                    let chunk = self
                        .x11
                        .connection
                        .get_property(true, self.window, property, AtomEnum::ANY, 0, u32::MAX / 4)
                        .ok()?
                        .reply()
                        .ok()?;
                    self.x11.connection.flush().ok()?;
                    if chunk.value.is_empty() {
                        return Some(bytes);
                    }
                    bytes.extend_from_slice(&chunk.value);
                    if bytes.len() > SNAPSHOT_LIMIT {
                        return None;
                    }
                }
                _ => continue,
            }
        }
    }

    fn targets(&self) -> Vec<Atom> {
        self.read(self.x11.atoms.TARGETS)
            .map(|bytes| bytes.as_chunks::<4>().0.iter().map(|word| u32::from_ne_bytes(*word)).collect())
            .unwrap_or_default()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.x11.connection.destroy_window(self.window);
        let _ = self.x11.connection.flush();
    }
}

/// The X11 `CLIPBOARD` selection, through Xwayland on Wayland. Perry owns the
/// selection from a hidden window and answers requests from a thread of its
/// own; the change count follows XFixes owner-change events.
pub struct SystemClipboard {
    x11: Arc<X11>,
    window: XWindow,
    offer: Arc<Mutex<Offer>>,
    changes: Arc<AtomicU64>,
}

impl SystemClipboard {
    pub fn connect() -> ServiceResult<Self> {
        let x11 = Arc::new(X11::connect()?);
        x11.connection.xfixes_query_version(5, 0).map_err(x11_error)?.reply().map_err(x11_error)?;
        let window = hidden_window(&x11, EventMask::STRUCTURE_NOTIFY)?;
        x11.connection
            .xfixes_select_selection_input(
                window,
                x11.atoms.CLIPBOARD,
                SelectionEventMask::SET_SELECTION_OWNER
                    | SelectionEventMask::SELECTION_WINDOW_DESTROY
                    | SelectionEventMask::SELECTION_CLIENT_CLOSE,
            )
            .map_err(x11_error)?;
        x11.connection.flush().map_err(x11_error)?;
        let offer = Arc::new(Mutex::new(Vec::new()));
        let changes = Arc::new(AtomicU64::new(0));
        let (serving, served_offer, served_changes) = (x11.clone(), offer.clone(), changes.clone());
        std::thread::Builder::new()
            .name("perry-clipboard".into())
            .spawn(move || serve(serving, window, served_offer, served_changes))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(Self { x11, window, offer, changes })
    }

    /// Takes the clipboard, then waits for the serve thread to count Perry's own owner change, so a
    /// `change_count` read after this returns already includes it.
    fn own(&self, offer: Offer) -> bool {
        *self.offer.lock().unwrap_or_else(|poison| poison.into_inner()) = offer;
        let before = self.changes.load(Ordering::SeqCst);
        if self.x11.connection.set_selection_owner(self.window, self.x11.atoms.CLIPBOARD, CURRENT_TIME).is_err()
            || self.x11.connection.flush().is_err()
        {
            return false;
        }
        let owned = self
            .x11
            .connection
            .get_selection_owner(self.x11.atoms.CLIPBOARD)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.owner == self.window);
        let deadline = Instant::now() + OWN_COUNTED_WAIT;
        while owned && self.changes.load(Ordering::SeqCst) == before && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        owned
    }

    /// Every content target the owner offers, for [`Self::restore`]. `None` when a target cannot be read,
    /// or the whole is larger than [`SNAPSHOT_LIMIT`] or than one X11 request can carry back.
    pub fn snapshot(&self) -> Option<ClipboardSnapshot> {
        let reader = Reader::open().ok()?;
        let mut snapshot = ClipboardSnapshot::default();
        for target in reader.targets() {
            let name = atom_name(&reader.x11, target)?;
            if !x11_target_restorable(&name) {
                continue;
            }
            let bytes = reader.read(target)?;
            if bytes.len() + 64 >= self.x11.connection.maximum_request_bytes() {
                return None;
            }
            snapshot.items.push((name, bytes));
            if snapshot.total_len() > SNAPSHOT_LIMIT {
                return None;
            }
        }
        Some(snapshot)
    }

    pub fn restore(&self, snapshot: &ClipboardSnapshot) -> ServiceResult<()> {
        let offer: Offer = snapshot
            .items
            .iter()
            .filter_map(|(name, bytes)| atom(&self.x11, name).map(|target| (target, bytes.clone())))
            .collect();
        if offer.is_empty() || self.own(offer) {
            Ok(())
        } else {
            Err(ServiceError::Failed("Perry could not put the clipboard back".into()))
        }
    }
}

impl Drop for SystemClipboard {
    fn drop(&mut self) {
        let _ = self.x11.connection.destroy_window(self.window);
        let _ = self.x11.connection.flush();
    }
}

impl Clipboard for SystemClipboard {
    fn get_text(&self) -> Option<String> {
        let reader = Reader::open().ok()?;
        let offered: Vec<(Atom, String)> =
            reader.targets().into_iter().filter_map(|target| Some((target, atom_name(&reader.x11, target)?))).collect();
        let name = x11_text_target(offered.iter().map(|(_, name)| name.as_str()))?;
        let (target, _) = offered.iter().find(|(_, offered)| offered == name)?;
        reader.read(*target).map(|bytes| x11_decode_text(name, &bytes))
    }

    fn set_text(&self, text: &str) -> bool {
        let offer: Offer = X11_TEXT_TARGETS
            .iter()
            .filter_map(|name| atom(&self.x11, name).map(|target| (target, x11_encode_text(name, text))))
            .collect();
        self.own(offer)
    }

    fn change_count(&self) -> u64 {
        self.changes.load(Ordering::SeqCst)
    }
}
