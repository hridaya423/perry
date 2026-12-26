use std::ffi::c_void;
use std::mem::size_of;

use ::windows::Graphics::Capture::GraphicsCaptureSession;
use ::windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
use ::windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use ::windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use ::windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use ::windows::core::HSTRING;

use super::{ConsentSettings, PermissionProbe, PermissionStatus, PlatformPermissions, WindowsPermissions};

const CONSENT_STORE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
const APP_PRIVACY_POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows\AppPrivacy";

pub(crate) fn registry_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let key = HSTRING::from(key);
    let value = HSTRING::from(value);
    let mut buffer = vec![0u16; 512];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: `buffer` holds `size` writable bytes and outlives the call; key and value are NUL-terminated.
    let status = unsafe {
        RegGetValueW(root, &key, &value, RRF_RT_REG_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = (size as usize / 2).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..len]);
    Some(text.trim_end_matches('\0').to_owned())
}

pub(crate) fn registry_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let key = HSTRING::from(key);
    let value = HSTRING::from(value);
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `data` is a writable u32 and `size` says so; key and value are NUL-terminated.
    let status = unsafe {
        RegGetValueW(root, &key, &value, RRF_RT_REG_DWORD, None, Some((&mut data as *mut u32).cast()), Some(&mut size))
    };
    (status == ERROR_SUCCESS).then_some(data)
}

fn consent(capability: &str, policy: &str) -> PermissionStatus {
    let key = format!(r"{CONSENT_STORE}\{capability}");
    let device = registry_string(HKEY_LOCAL_MACHINE, &key, "Value");
    let user = registry_string(HKEY_CURRENT_USER, &key, "Value");
    let desktop_apps = registry_string(HKEY_CURRENT_USER, &format!(r"{key}\NonPackaged"), "Value");
    ConsentSettings {
        device: device.as_deref(),
        user: user.as_deref(),
        desktop_apps: desktop_apps.as_deref(),
        policy: registry_dword(HKEY_LOCAL_MACHINE, APP_PRIVACY_POLICY, policy),
    }
    .status()
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by this module and is closed exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn token_elevated(process: HANDLE) -> Result<bool, ::windows::core::Error> {
    let mut token = HANDLE::default();
    // SAFETY: `process` is a valid process handle and `token` receives a handle closed by OwnedHandle.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }?;
    let token = OwnedHandle(token);
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: `elevation` is a writable TOKEN_ELEVATION of the size passed.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast::<c_void>()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    }?;
    Ok(elevation.TokenIsElevated != 0)
}

fn process_elevated() -> bool {
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing.
    token_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
}

fn foreground_window_elevated(process_elevated: bool) -> Option<bool> {
    // SAFETY: GetForegroundWindow takes no arguments and may return a null window.
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is a writable u32; a stale window handle yields 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    // SAFETY: OpenProcess has no memory-safety preconditions; the handle is closed by OwnedHandle.
    let process = OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    match token_elevated(process.0) {
        Ok(elevated) => Some(elevated),
        Err(_) if !process_elevated => Some(true),
        Err(_) => None,
    }
}

/// Permissions on Windows. Accessibility (UI Automation), input hooks and
/// screen reading need no grant there; the microphone and screen capture
/// privacy switches can deny them, and an elevated foreground window refuses
/// input from a non-elevated Perry.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsPermissionProbe;

impl WindowsPermissionProbe {
    pub fn details(&self) -> WindowsPermissions {
        let process_elevated = process_elevated();
        WindowsPermissions {
            microphone: self.check_microphone(),
            screen_capture: self.check_screen_recording(),
            process_elevated,
            foreground_window_elevated: foreground_window_elevated(process_elevated),
        }
    }
}

impl PermissionProbe for WindowsPermissionProbe {
    fn check_accessibility(&self) -> bool {
        true
    }

    fn check_screen_recording(&self) -> PermissionStatus {
        crate::com::keep_open();
        if GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            consent("graphicsCaptureProgrammatic", "LetAppsAccessGraphicsCaptureProgrammatic")
        } else {
            PermissionStatus::Denied
        }
    }

    fn check_input_monitoring(&self) -> bool {
        true
    }

    fn check_microphone(&self) -> PermissionStatus {
        consent("microphone", "LetAppsAccessMicrophone")
    }

    fn request_microphone(&self) -> bool {
        self.check_microphone().is_usable()
    }

    fn platform(&self) -> PlatformPermissions {
        PlatformPermissions::Windows(self.details())
    }
}
