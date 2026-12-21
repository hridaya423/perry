use std::thread::sleep;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, Keycode};
use x11rb::protocol::xtest::ConnectionExt as _;

use super::{InsertionMethod, PROTECTED_APP, SECURE_FIELD, TARGET_MOVED, TextInsertion, may_restore};
use crate::accessibility::SystemAccessibility;
use crate::accessibility::linux::Focus;
use crate::clipboard::{Clipboard, SystemClipboard};
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::x11::{X11, x11_error};
use crate::workspace::{AppRef, ProtectedCheck};

const PASTE_SETTLE: Duration = Duration::from_millis(250);
const MODIFIER_WAIT: Duration = Duration::from_secs(1);

const XK_CONTROL_L: u32 = 0xffe3;
const XK_V: u32 = 0x0076;
const MODIFIER_KEYSYMS: [u32; 8] = [0xffe1, 0xffe2, 0xffe3, 0xffe4, 0xffe9, 0xffea, 0xffeb, 0xffec];

fn keycodes(x11: &X11, keysyms: &[u32]) -> Vec<Option<Keycode>> {
    let setup = x11.connection.setup();
    let (first, last) = (setup.min_keycode, setup.max_keycode);
    let Some(mapping) =
        x11.connection.get_keyboard_mapping(first, last - first + 1).ok().and_then(|cookie| cookie.reply().ok())
    else {
        return vec![None; keysyms.len()];
    };
    let per = usize::from(mapping.keysyms_per_keycode.max(1));
    keysyms
        .iter()
        .map(|wanted| {
            mapping
                .keysyms
                .chunks(per)
                .position(|codes| codes.contains(wanted))
                .and_then(|index| u8::try_from(usize::from(first) + index).ok())
        })
        .collect()
}

fn modifiers_held(x11: &X11, modifiers: &[Keycode]) -> bool {
    let Some(keymap) = x11.connection.query_keymap().ok().and_then(|cookie| cookie.reply().ok()) else { return false };
    modifiers.iter().any(|code| keymap.keys[usize::from(*code / 8)] & (1 << (code % 8)) != 0)
}

fn press_paste(x11: &X11) -> ServiceResult<()> {
    let codes = keycodes(x11, &[XK_CONTROL_L, XK_V]);
    let (Some(control), Some(v)) = (codes[0], codes[1]) else {
        return Err(ServiceError::Failed("the keyboard map has no Control or V key".into()));
    };
    for (kind, code) in
        [(KEY_PRESS_EVENT, control), (KEY_PRESS_EVENT, v), (KEY_RELEASE_EVENT, v), (KEY_RELEASE_EVENT, control)]
    {
        x11.connection.xtest_fake_input(kind, code, 0, x11.root, 0, 0, 0).map_err(x11_error)?;
    }
    x11.connection.flush().map_err(x11_error)
}

/// AT-SPI `EditableText` at the caret, with the caret moved past the text;
/// else, on X11, a paste through XTest with the person's clipboard put back.
/// Refuses password fields, protected apps and a target no longer in front.
/// Wayland apps without `EditableText` are refused: typing into them needs the
/// RemoteDesktop portal, which Perry does not use yet.
pub struct SystemTextInsertion {
    accessibility: SystemAccessibility,
    clipboard: Option<SystemClipboard>,
}

impl SystemTextInsertion {
    pub fn connect(protected: ProtectedCheck) -> ServiceResult<Self> {
        let accessibility = SystemAccessibility::connect(protected)?;
        let clipboard = if accessibility.x11().is_some() { Some(SystemClipboard::connect()?) } else { None };
        Ok(Self { accessibility, clipboard })
    }

    fn checked_focus(&self, target: Option<&AppRef>) -> ServiceResult<Focus> {
        let focus = self
            .accessibility
            .focus()
            .map_err(|error| match error {
                ServiceError::Denied(_) => ServiceError::Denied(PROTECTED_APP.into()),
                other => other,
            })?
            .ok_or_else(|| ServiceError::Failed("nothing has keyboard focus".into()))?;
        if target.is_some_and(|target| target.process_id != focus.app.process_id) {
            return Err(ServiceError::Failed(TARGET_MOVED.into()));
        }
        if focus.is_secure() {
            return Err(ServiceError::Denied(SECURE_FIELD.into()));
        }
        Ok(focus)
    }

    fn insert_accessible(&self, focus: &Focus, text: &str) -> bool {
        let atspi = self.accessibility.atspi();
        if !focus.is_editable() {
            return false;
        }
        let Some(before) = atspi.character_count(&focus.node) else { return false };
        let caret = atspi.caret(&focus.node).filter(|caret| (0..=before).contains(caret)).unwrap_or(before);
        let length = text.chars().count() as i32;
        if !atspi.insert_text(&focus.node, caret, text) || atspi.character_count(&focus.node) != Some(before + length) {
            return false;
        }
        atspi.set_caret(&focus.node, caret + length);
        true
    }

    fn await_released_modifiers(&self, x11: &X11) -> ServiceResult<()> {
        let modifiers: Vec<Keycode> = keycodes(x11, &MODIFIER_KEYSYMS).into_iter().flatten().collect();
        let deadline = Instant::now() + MODIFIER_WAIT;
        while modifiers_held(x11, &modifiers) {
            if Instant::now() >= deadline {
                return Err(ServiceError::Failed("a modifier key is still held".into()));
            }
            sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn paste(&self, clipboard: &SystemClipboard, x11: &X11, text: &str) -> ServiceResult<()> {
        let previous = clipboard
            .snapshot()
            .ok_or_else(|| ServiceError::Failed("the clipboard could not be saved, so Perry did not paste".into()))?;
        if !clipboard.set_text(text) {
            return Err(ServiceError::Failed("the clipboard did not take the text".into()));
        }
        let ours = clipboard.change_count();
        let pasted = press_paste(x11);
        sleep(PASTE_SETTLE);
        if may_restore(ours, clipboard.change_count()) {
            clipboard.restore(&previous)?;
        }
        pasted
    }
}

impl TextInsertion for SystemTextInsertion {
    fn insert(&self, text: &str, target: Option<&AppRef>) -> ServiceResult<InsertionMethod> {
        let focus = self.checked_focus(target)?;
        if self.insert_accessible(&focus, text) {
            return Ok(InsertionMethod::Accessibility);
        }
        let (Some(x11), Some(clipboard)) = (self.accessibility.x11(), &self.clipboard) else {
            return Err(ServiceError::NotAvailable("this app takes no text from Perry on Wayland".into()));
        };
        self.await_released_modifiers(x11)?;
        self.checked_focus(target)?;
        self.paste(clipboard, x11, text)?;
        Ok(InsertionMethod::Paste)
    }
}
