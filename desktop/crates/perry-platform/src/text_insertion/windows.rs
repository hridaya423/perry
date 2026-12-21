use std::thread::sleep;
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{CloseHandle, HANDLE};
use ::windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TokenIntegrityLevel,
};
use ::windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT, VK_TAB,
    VK_V,
};

use super::{
    ELEVATED_TARGET, InsertionMethod, Keystroke, PROTECTED_APP, SECURE_FIELD, TARGET_MOVED, TextInsertion, keystrokes,
    may_restore, uipi_blocks,
};
use crate::accessibility::windows::Focus;
use crate::accessibility::{NO_ANSWER_IN_TIME, SystemAccessibility};
use crate::clipboard::{Clipboard, SystemClipboard};
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::{AppRef, ProtectedCheck};

const PASTE_SETTLE: Duration = Duration::from_millis(250);
const MODIFIER_WAIT: Duration = Duration::from_secs(1);

fn integrity_of(process: HANDLE) -> Option<u32> {
    // SAFETY: queries the token of a process handle the caller owns into a local buffer sized by the first call;
    // the SID pointer it holds points into that buffer and is read only while it lives. The token is closed.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed);
        let mut buffer = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
        let read =
            GetTokenInformation(token, TokenIntegrityLevel, Some(buffer.as_mut_ptr().cast()), needed, &mut needed);
        let _ = CloseHandle(token);
        read.ok()?;
        let label = &*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let count = *GetSidSubAuthorityCount(label.Label.Sid);
        (count > 0).then(|| *GetSidSubAuthority(label.Label.Sid, u32::from(count - 1)))
    }
}

fn process_integrity(process_id: u32) -> Option<u32> {
    // SAFETY: opens a query-only handle, reads its integrity and closes it.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
        let integrity = integrity_of(process);
        let _ = CloseHandle(process);
        integrity
    }
}

fn own_integrity() -> u32 {
    // SAFETY: the pseudo-handle of this process needs no closing.
    integrity_of(unsafe { GetCurrentProcess() }).unwrap_or(super::MEDIUM_INTEGRITY)
}

fn key(virtual_key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: virtual_key, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn press(virtual_key: VIRTUAL_KEY) -> [INPUT; 2] {
    [key(virtual_key, 0, KEYBD_EVENT_FLAGS(0)), key(virtual_key, 0, KEYEVENTF_KEYUP)]
}

fn send(inputs: &[INPUT]) -> ServiceResult<()> {
    // SAFETY: `inputs` is a slice of initialized keyboard INPUTs and the size is that of one INPUT.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(ServiceError::Failed("Windows did not take the key presses".into()))
    }
}

fn modifiers_held() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|virtual_key| {
        // SAFETY: a state query with a valid virtual key.
        let state = unsafe { GetAsyncKeyState(i32::from(virtual_key.0)) };
        state < 0
    })
}

/// Waits for the person to let go of modifier keys, which would turn Ctrl+V or typed letters into shortcuts.
fn await_released_modifiers() -> ServiceResult<()> {
    let deadline = Instant::now() + MODIFIER_WAIT;
    while modifiers_held() {
        if Instant::now() >= deadline {
            return Err(ServiceError::Failed("a modifier key is still held".into()));
        }
        sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn type_keys(text: &str) -> ServiceResult<()> {
    let inputs: Vec<INPUT> = keystrokes(text, true)
        .into_iter()
        .flat_map(|stroke| match stroke {
            Keystroke::Enter => press(VK_RETURN),
            Keystroke::Tab => press(VK_TAB),
            Keystroke::Unit(unit) => [
                key(VIRTUAL_KEY(0), unit as u16, KEYEVENTF_UNICODE),
                key(VIRTUAL_KEY(0), unit as u16, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ],
        })
        .collect();
    send(&inputs)
}

/// UI Automation `ValuePattern` into an empty field, else a paste of the text
/// kept out of clipboard history with the person's clipboard put back, else
/// Unicode key presses. Refuses password fields, protected apps, a target no
/// longer in front, and windows of a higher integrity level than Perry.
pub struct SystemTextInsertion {
    accessibility: SystemAccessibility,
    clipboard: SystemClipboard,
}

impl SystemTextInsertion {
    pub fn start(protected: ProtectedCheck) -> ServiceResult<Self> {
        Ok(Self { accessibility: SystemAccessibility::start(protected)?, clipboard: SystemClipboard::new() })
    }

    fn checked_focus(&self, target: Option<&AppRef>) -> ServiceResult<Focus> {
        let window = self.accessibility.readable_foreground().map_err(|error| match error {
            ServiceError::Denied(_) => ServiceError::Denied(PROTECTED_APP.into()),
            other => other,
        })?;
        if target.is_some_and(|target| target.process_id != window.process_id) {
            return Err(ServiceError::Failed(TARGET_MOVED.into()));
        }
        let focus = self.accessibility.focus().map_err(|error| match error {
            ServiceError::Denied(_) => ServiceError::Denied(PROTECTED_APP.into()),
            ServiceError::NotAvailable(message) | ServiceError::Failed(message) => {
                ServiceError::Failed(format!("Perry could not check the field in front: {message}"))
            }
        })?;
        if focus.is_password {
            return Err(ServiceError::Denied(SECURE_FIELD.into()));
        }
        if uipi_blocks(own_integrity(), process_integrity(focus.process_id)) {
            return Err(ServiceError::Denied(ELEVATED_TARGET.into()));
        }
        Ok(focus)
    }

    fn paste(&self, text: &str) -> ServiceResult<bool> {
        let Some(previous) = self.clipboard.snapshot() else { return Ok(false) };
        self.clipboard.set_private_text(text)?;
        let ours = self.clipboard.change_count();
        let pasted = send(&[
            key(VK_CONTROL, 0, KEYBD_EVENT_FLAGS(0)),
            key(VK_V, 0, KEYBD_EVENT_FLAGS(0)),
            key(VK_V, 0, KEYEVENTF_KEYUP),
            key(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ]);
        sleep(PASTE_SETTLE);
        if may_restore(ours, self.clipboard.change_count()) {
            self.clipboard.restore(&previous)?;
        }
        pasted.map(|()| true)
    }
}

impl TextInsertion for SystemTextInsertion {
    fn insert(&self, text: &str, target: Option<&AppRef>) -> ServiceResult<InsertionMethod> {
        let focus = self.checked_focus(target)?;
        if focus.value_writable == Some(true) {
            match self.accessibility.fill_empty(text) {
                Ok(true) => return Ok(InsertionMethod::Accessibility),
                Ok(false) => {}
                Err(ServiceError::Denied(message)) if message == SECURE_FIELD => {
                    return Err(ServiceError::Denied(message));
                }
                Err(ServiceError::Denied(_)) => return Err(ServiceError::Denied(PROTECTED_APP.into())),
                Err(ServiceError::Failed(message)) if message == NO_ANSWER_IN_TIME => {
                    return Err(ServiceError::Failed(message));
                }
                Err(_) => {}
            }
        }
        await_released_modifiers()?;
        self.checked_focus(target)?;
        if self.paste(text)? {
            return Ok(InsertionMethod::Paste);
        }
        type_keys(text)?;
        Ok(InsertionMethod::Keystrokes)
    }
}
