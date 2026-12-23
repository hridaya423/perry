use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::mpsc;

use ::windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WIN32_ERROR, WPARAM};
use ::windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, GetNetworkConnectivityHint, NotifyNetworkConnectivityHintChange,
};
use ::windows::Win32::Networking::WinSock::{
    NL_NETWORK_CONNECTIVITY_HINT, NL_NETWORK_CONNECTIVITY_LEVEL_HINT, NetworkConnectivityLevelHintNone,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use ::windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSRegisterSessionNotification, WTSSessionInfoEx,
};
use ::windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    HWND_MESSAGE, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, PostThreadMessageW,
    RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_POWERBROADCAST, WM_QUIT, WM_WTSSESSION_CHANGE, WNDCLASSW,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use ::windows::core::{PWSTR, w};

use super::{SessionEvent, SessionMonitor, SessionState};
use crate::service::{Events, ServiceError, ServiceResult};

pub(crate) fn window_event(message: u32, wparam: usize, display_state: Option<u32>) -> Option<SessionEvent> {
    match message {
        WM_WTSSESSION_CHANGE => match wparam as u32 {
            WTS_SESSION_LOCK => Some(SessionEvent::Locked),
            WTS_SESSION_UNLOCK => Some(SessionEvent::Unlocked),
            _ => None,
        },
        WM_POWERBROADCAST => match wparam as u32 {
            PBT_APMSUSPEND => Some(SessionEvent::WillSleep),
            PBT_APMRESUMEAUTOMATIC => Some(SessionEvent::DidWake),
            PBT_POWERSETTINGCHANGE => match display_state? {
                0 => Some(SessionEvent::ScreensSlept),
                1 => Some(SessionEvent::ScreensWoke),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn online(level: NL_NETWORK_CONNECTIVITY_LEVEL_HINT) -> bool {
    level != NetworkConnectivityLevelHintNone
}

pub(crate) fn locked_from_session_flags(flags: i32) -> Option<bool> {
    match flags {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

thread_local! {
    static WINDOW_STATE: RefCell<Option<Arc<SessionState>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn window_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let display_state = (message == WM_POWERBROADCAST && wparam.0 as u32 == PBT_POWERSETTINGCHANGE && lparam.0 != 0)
        .then(|| {
            // SAFETY: for PBT_POWERSETTINGCHANGE, `lparam` points to a POWERBROADCAST_SETTING the system owns for the
            // duration of this call; only its GUID and first data byte are read, and DataLength is checked.
            unsafe {
                let setting = &*(lparam.0 as *const POWERBROADCAST_SETTING);
                (setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && setting.DataLength >= 1)
                    .then(|| u32::from(setting.Data[0]))
            }
        })
        .flatten();
    if let Some(event) = window_event(message, wparam.0, display_state) {
        WINDOW_STATE.with(|state| {
            if let Some(state) = state.borrow().as_ref() {
                state.report(event);
            }
        });
    }
    // SAFETY: forwards the message unchanged to the default procedure for this window.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe extern "system" fn connectivity_changed(context: *const c_void, hint: NL_NETWORK_CONNECTIVITY_HINT) {
    // SAFETY: `context` is the pointer from `Arc::into_raw` that `SystemSessionMonitor` keeps alive until it has
    // cancelled this notification, so it points to a live SessionState.
    let state = unsafe { &*(context as *const SessionState) };
    state.report(SessionEvent::Online(online(hint.ConnectivityLevel)));
}

fn win32(error: ::windows::core::Error) -> ServiceError {
    ServiceError::Failed(error.to_string())
}

fn session_locked() -> bool {
    let mut buffer = PWSTR::null();
    let mut size = 0u32;
    // SAFETY: the system allocates `buffer` with `size` bytes; it is read as WTSINFOEXW only when large enough and
    // freed with WTSFreeMemory.
    unsafe {
        if WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut size,
        )
        .is_err()
        {
            return false;
        }
        let locked = (size as usize >= size_of::<WTSINFOEXW>() && !buffer.is_null())
            .then(|| {
                let info = &*(buffer.0 as *const WTSINFOEXW);
                (info.Level == 1).then_some(info.Data.WTSInfoExLevel1.SessionFlags)
            })
            .flatten()
            .and_then(locked_from_session_flags)
            .unwrap_or(false);
        WTSFreeMemory(buffer.0.cast());
        locked
    }
}

/// Lock, unlock, sleep, wake and display power from a message-only window
/// (`WTSRegisterSessionNotification`, `WM_POWERBROADCAST`, `GUID_CONSOLE_DISPLAY_STATE`), and
/// network reachability from `NotifyNetworkConnectivityHintChange`. The window is never shown.
pub struct SystemSessionMonitor {
    state: Arc<SessionState>,
    thread: u32,
    network: HANDLE,
    context: *const SessionState,
}

// SAFETY: `context` is an `Arc` pointer used only to release it on drop; the handle is a notification handle that
// any thread may cancel.
unsafe impl Send for SystemSessionMonitor {}
// SAFETY: as above; shared access only reads `state`, which is itself thread-safe.
unsafe impl Sync for SystemSessionMonitor {}

impl SystemSessionMonitor {
    pub fn start() -> ServiceResult<Self> {
        let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
        // SAFETY: writes the current hint to a local.
        let initial_online = unsafe { GetNetworkConnectivityHint(&mut hint) } == WIN32_ERROR(0);
        let state = Arc::new(SessionState::new(session_locked(), !initial_online || online(hint.ConnectivityLevel)));

        let (ready, started) = mpsc::channel::<ServiceResult<u32>>();
        let window_state = state.clone();
        std::thread::Builder::new()
            .name("perry-session-monitor".into())
            .spawn(move || Self::run(window_state, ready))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        let thread = started.recv().map_err(|_| ServiceError::Failed("the session monitor thread ended".into()))??;

        let context = Arc::into_raw(state.clone());
        let mut network = HANDLE::default();
        // SAFETY: `context` stays valid until Drop cancels the notification; `network` receives the handle.
        let status = unsafe {
            NotifyNetworkConnectivityHintChange(Some(connectivity_changed), Some(context.cast()), false, &mut network)
        };
        if status != WIN32_ERROR(0) {
            // SAFETY: the notification was not registered, so nothing else holds `context`.
            drop(unsafe { Arc::from_raw(context) });
            // SAFETY: posts WM_QUIT to the thread started above.
            let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            return Err(ServiceError::Failed(format!("NotifyNetworkConnectivityHintChange failed with {}", status.0)));
        }
        Ok(Self { state, thread, network, context })
    }

    fn run(state: Arc<SessionState>, ready: mpsc::Sender<ServiceResult<u32>>) {
        WINDOW_STATE.with(|slot| *slot.borrow_mut() = Some(state));
        // SAFETY: the class and window use a static name and a procedure that lives for the program; the window is
        // message-only, so it is never shown, and it is destroyed when the loop ends.
        let window = unsafe {
            let instance = match GetModuleHandleW(None) {
                Ok(module) => module.into(),
                Err(error) => {
                    let _ = ready.send(Err(win32(error)));
                    return;
                }
            };
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_procedure),
                hInstance: instance,
                lpszClassName: w!("PerrySessionMonitor"),
                ..Default::default()
            };
            RegisterClassW(&class);
            match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("PerrySessionMonitor"),
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            ) {
                Ok(window) => window,
                Err(error) => {
                    let _ = ready.send(Err(win32(error)));
                    return;
                }
            }
        };
        // SAFETY: `window` is the live window created above.
        let registered = unsafe {
            WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION).and_then(|()| {
                RegisterPowerSettingNotification(
                    HANDLE(window.0),
                    &GUID_CONSOLE_DISPLAY_STATE,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
                .map(|_| ())
            })
        };
        if let Err(error) = registered {
            // SAFETY: destroys the window this thread created.
            let _ = unsafe { DestroyWindow(window) };
            let _ = ready.send(Err(win32(error)));
            return;
        }
        // SAFETY: returns this thread's id.
        let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
        let mut message = MSG::default();
        // SAFETY: a standard message loop on the thread that owns `window`; it ends on WM_QUIT or an error.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                DispatchMessageW(&message);
            }
            let _ = DestroyWindow(window);
        }
    }
}

impl Drop for SystemSessionMonitor {
    fn drop(&mut self) {
        // SAFETY: cancels the notification registered in `start`; once it returns no callback runs, so the `Arc`
        // behind `context` can be released. Then the window thread is asked to quit.
        unsafe {
            let _ = CancelMibChangeNotify2(self.network);
            drop(Arc::from_raw(self.context));
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

impl SessionMonitor for SystemSessionMonitor {
    fn is_locked(&self) -> bool {
        self.state.locked()
    }

    fn is_online(&self) -> bool {
        self.state.online()
    }

    fn events(&self) -> Events<SessionEvent> {
        self.state.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use ::windows::Win32::Networking::WinSock::{
        NetworkConnectivityLevelHintInternetAccess, NetworkConnectivityLevelHintLocalAccess,
    };

    use super::*;

    #[test]
    fn window_messages_map_to_session_events() {
        assert_eq!(window_event(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, None), Some(SessionEvent::Locked));
        assert_eq!(window_event(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, None), Some(SessionEvent::Unlocked));
        assert_eq!(window_event(WM_WTSSESSION_CHANGE, 1, None), None);
        assert_eq!(window_event(WM_POWERBROADCAST, PBT_APMSUSPEND as usize, None), Some(SessionEvent::WillSleep));
        assert_eq!(window_event(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, None), Some(SessionEvent::DidWake));
        let change = PBT_POWERSETTINGCHANGE as usize;
        assert_eq!(window_event(WM_POWERBROADCAST, change, Some(0)), Some(SessionEvent::ScreensSlept));
        assert_eq!(window_event(WM_POWERBROADCAST, change, Some(1)), Some(SessionEvent::ScreensWoke));
        assert_eq!(window_event(WM_POWERBROADCAST, change, Some(2)), None);
        assert_eq!(window_event(WM_POWERBROADCAST, change, None), None);
    }

    #[test]
    fn connectivity_and_session_flags_map_to_state() {
        assert!(!online(NetworkConnectivityLevelHintNone));
        assert!(online(NetworkConnectivityLevelHintLocalAccess));
        assert!(online(NetworkConnectivityLevelHintInternetAccess));
        assert_eq!(locked_from_session_flags(0), Some(true));
        assert_eq!(locked_from_session_flags(1), Some(false));
        assert_eq!(locked_from_session_flags(-1), None);
    }
}
