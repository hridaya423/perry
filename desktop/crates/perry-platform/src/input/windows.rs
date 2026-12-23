use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use ::windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use ::windows::Win32::System::SystemInformation::GetTickCount;
use ::windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, GetKeyState, GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, LASTINPUTINFO, SendInput, VIRTUAL_KEY, VK_CAPITAL,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GA_ROOT, GetAncestor, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowThreadProcessId, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_UP, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SM_CXDOUBLECLK, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WM_USER, WindowFromPoint,
};

use super::tracker::{ClickCounter, Fanout, KeyTracker, flags_of, is_altgr_control, is_modifier_key};
use super::{InputEvent, InputKind, InputMonitor, PointerEvent, PointerEventKind, monotonic};
use crate::displays::layout::DesktopLayout;
use crate::displays::windows::{PhysicalPixels, desktop_layout};
use crate::geometry::Point;
use crate::hotkeys::keymap::{mac_to_windows_vk, windows_vk_to_mac};
use crate::service::{Events, ServiceError, ServiceResult};

/// `dwExtraInfo` of the input this monitor injects, so its own hook lets it pass.
const MARKER: usize = 0x5045_5252;
/// VK 0xE8 has no meaning on any layout; AutoHotkey's default menu mask key.
const MASK_KEY: u16 = 0xE8;
const VK_RETURN: u32 = 0x0D;
const MAC_KEYPAD_ENTER: u16 = 0x4C;
const WAKE: u32 = WM_APP + 0x50;
const TICK_MS: u32 = 1000;
/// The hook sees every raw move, up to 1000 a second; AppKit coalesces motion to the display's
/// refresh, so the spatial monitor's 240-point stroke holds seconds of drawing, not a quarter of one.
const MOTION_INTERVAL: f64 = 1.0 / 120.0;
/// Input the system saw that neither hook has seen this long after it means
/// Windows removed the hooks (`LowLevelHooksTimeout`), which it does without notice.
const LOST_AFTER_MS: u32 = 2000;

#[derive(Debug, Default)]
struct Shared {
    keys: Fanout<InputEvent>,
    pointer: Fanout<InputEvent>,
    capture: AtomicBool,
    location: Mutex<Option<Point>>,
    waiting: Mutex<Vec<mpsc::Sender<ServiceResult<()>>>>,
}

struct Hooks {
    shared: Arc<Shared>,
    keys: KeyTracker,
    clicks: ClickCounter,
    last_click: u32,
    last_motion: f64,
    left_down: bool,
    swallowed: [bool; 256],
    layout: DesktopLayout,
    keyboard: Option<HHOOK>,
    mouse: Option<HHOOK>,
    last_seen: u32,
    unseen_since: Option<u32>,
}

thread_local! {
    static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

fn now_ms() -> u32 {
    // SAFETY: reads the system tick count.
    unsafe { GetTickCount() }
}

fn key_input(virtual_key: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(virtual_key), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MARKER },
        },
    }
}

impl Hooks {
    fn key(&mut self, info: &KBDLLHOOKSTRUCT) -> bool {
        if info.dwExtraInfo == MARKER {
            return false;
        }
        self.last_seen = now_ms();
        let virtual_key = info.vkCode;
        if is_altgr_control(virtual_key, info.scanCode) {
            return false;
        }
        let pressed = info.flags.0 & LLKHF_UP.0 == 0;
        let extended = info.flags.0 & LLKHF_EXTENDED.0 != 0;
        let key_code = if virtual_key == VK_RETURN && extended {
            Some(MAC_KEYPAD_ENTER)
        } else {
            u16::try_from(virtual_key).ok().and_then(windows_vk_to_mac).and_then(|mac| u16::try_from(mac).ok())
        };
        let slot = (virtual_key & 0xFF) as usize;
        let capturing = self.shared.capture.load(Ordering::Relaxed);
        let swallow = !key_code.is_some_and(is_modifier_key) && if pressed { capturing } else { self.swallowed[slot] };
        self.swallowed[slot] = pressed && swallow;
        let tracked = self.keys.key(key_code, pressed, swallow, monotonic());
        if let Some(event) = tracked.event {
            self.shared.keys.send(InputEvent::Key(event));
        }
        if tracked.mask_menu && !swallow {
            let scan = (info.scanCode & 0xFF) as u16;
            let release = KEYEVENTF_KEYUP | if extended { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
            let inputs = [
                key_input(MASK_KEY, 0, KEYBD_EVENT_FLAGS(0)),
                key_input(MASK_KEY, 0, KEYEVENTF_KEYUP),
                key_input(virtual_key as u16, scan, release),
            ];
            // SAFETY: three keyboard INPUTs built above, with the size Windows expects.
            let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
            self.last_seen = now_ms();
            return sent as usize == inputs.len();
        }
        swallow
    }

    fn pointer(&mut self, message: u32, info: &MSLLHOOKSTRUCT) {
        if info.dwExtraInfo == MARKER {
            return;
        }
        self.last_seen = now_ms();
        let location = self.layout.to_logical_point(Point::new(f64::from(info.pt.x), f64::from(info.pt.y)));
        *self.shared.location.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(location);
        let timestamp = monotonic();
        let press = |hooks: &mut Self, button: u8| {
            // SAFETY: reads system settings.
            let (interval, slop) = unsafe { (GetDoubleClickTime(), GetSystemMetrics(SM_CXDOUBLECLK)) };
            hooks.last_click =
                hooks.clicks.press(button, location, timestamp, f64::from(interval) / 1000.0, f64::from(slop) / 2.0);
            hooks.last_click
        };
        let (kind, click_count) = match message {
            WM_MOUSEMOVE if self.left_down => (PointerEventKind::LeftDragged, 0),
            WM_MOUSEMOVE => (PointerEventKind::Moved, 0),
            WM_LBUTTONDOWN => {
                self.left_down = true;
                (PointerEventKind::LeftDown, press(self, 1))
            }
            WM_LBUTTONUP => {
                self.left_down = false;
                (PointerEventKind::LeftUp, self.last_click)
            }
            WM_RBUTTONDOWN => (PointerEventKind::RightDown, press(self, 3)),
            WM_RBUTTONUP => (PointerEventKind::RightUp, self.last_click),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => (PointerEventKind::Scroll, 0),
            _ => return,
        };
        if matches!(kind, PointerEventKind::Moved | PointerEventKind::LeftDragged) {
            if timestamp - self.last_motion < MOTION_INTERVAL {
                return;
            }
            self.last_motion = timestamp;
        }
        // SAFETY: reads the system's key state at this event.
        let modifiers = unsafe {
            flags_of(
                |mac| mac_to_windows_vk(i64::from(mac)).is_some_and(|vk| GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000 != 0),
                GetKeyState(i32::from(VK_CAPITAL.0)) & 1 != 0,
            )
        };
        let on_own_window =
            kind != PointerEventKind::Moved && kind != PointerEventKind::LeftDragged && own_window_at(info.pt);
        self.shared.pointer.send(InputEvent::Pointer(PointerEvent {
            kind,
            location,
            modifiers,
            click_count,
            timestamp,
            on_own_window,
        }));
    }

    fn lost(&mut self) -> bool {
        if self.keyboard.is_none() || self.mouse.is_none() {
            return false;
        }
        let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: `info` is a LASTINPUTINFO with its size set.
        if !unsafe { GetLastInputInfo(&mut info) }.as_bool() || info.dwTime.wrapping_sub(self.last_seen) as i32 <= 0 {
            self.unseen_since = None;
            return false;
        }
        let since = *self.unseen_since.get_or_insert(info.dwTime);
        now_ms().wrapping_sub(since) as i32 > LOST_AFTER_MS as i32
    }

    fn unhook(&mut self) {
        for hook in [self.keyboard.take(), self.mouse.take()].into_iter().flatten() {
            // SAFETY: a hook this thread installed and has not removed.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
    }

    fn maintain(&mut self) -> ServiceResult<()> {
        if self.lost() {
            self.unseen_since = None;
            self.unhook();
            self.keys.reset();
            self.swallowed = [false; 256];
            self.left_down = false;
            self.shared.keys.close();
            self.shared.pointer.close();
        }
        let mut result = Ok(());
        match (self.shared.keys.live(), self.keyboard) {
            (true, None) => {
                // SAFETY: a global low-level hook needs no module; its procedure lives for the program.
                match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), None, 0) } {
                    Ok(hook) => {
                        self.keyboard = Some(hook);
                        // SAFETY: reads the toggle state of Caps Lock.
                        self.keys.set_caps_lock(unsafe { GetKeyState(i32::from(VK_CAPITAL.0)) } & 1 != 0);
                        self.last_seen = now_ms();
                    }
                    Err(error) => result = Err(ServiceError::Failed(format!("the keyboard hook: {error}"))),
                }
            }
            (false, Some(hook)) => {
                self.keyboard = None;
                self.keys.reset();
                // SAFETY: a hook this thread installed.
                let _ = unsafe { UnhookWindowsHookEx(hook) };
            }
            _ => {}
        }
        match (self.shared.pointer.live(), self.mouse) {
            (true, None) => {
                // SAFETY: as for the keyboard hook.
                match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) } {
                    Ok(hook) => {
                        self.mouse = Some(hook);
                        self.last_seen = now_ms();
                    }
                    Err(error) => result = Err(ServiceError::Failed(format!("the mouse hook: {error}"))),
                }
            }
            (false, Some(hook)) => {
                self.mouse = None;
                // SAFETY: a hook this thread installed.
                let _ = unsafe { UnhookWindowsHookEx(hook) };
            }
            _ => {}
        }
        if self.mouse.is_some() {
            self.layout = desktop_layout();
        }
        result
    }
}

/// `SendInput` in `Hooks::key` runs this procedure again on the same thread before it returns;
/// that nested call, for Perry's own masking keys, passes the event on untouched.
unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, `lparam` points to a KBDLLHOOKSTRUCT that lives for this call.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let swallow = HOOKS.with(|hooks| {
            hooks.try_borrow_mut().is_ok_and(|mut hooks| hooks.as_mut().is_some_and(|hooks| hooks.key(info)))
        });
        if swallow {
            return LRESULT(1);
        }
    }
    // SAFETY: passes the event on unchanged.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, `lparam` points to an MSLLHOOKSTRUCT that lives for this call.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        HOOKS.with(|hooks| {
            if let Ok(mut hooks) = hooks.try_borrow_mut()
                && let Some(hooks) = hooks.as_mut()
            {
                hooks.pointer(wparam.0 as u32, info);
            }
        });
    }
    // SAFETY: passes the event on unchanged.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn maintain_and_answer(shared: &Shared) {
    let result = HOOKS.with(|hooks| hooks.borrow_mut().as_mut().map_or(Ok(()), Hooks::maintain));
    for waiter in shared.waiting.lock().unwrap_or_else(|poison| poison.into_inner()).drain(..) {
        let _ = waiter.send(result.clone());
    }
}

fn run(shared: Arc<Shared>, ready: mpsc::Sender<u32>) {
    let _physical = PhysicalPixels::enter();
    HOOKS.with(|hooks| {
        *hooks.borrow_mut() = Some(Hooks {
            shared: shared.clone(),
            keys: KeyTracker::default(),
            clicks: ClickCounter::default(),
            last_click: 0,
            last_motion: f64::NEG_INFINITY,
            left_down: false,
            swallowed: [false; 256],
            layout: DesktopLayout::default(),
            keyboard: None,
            mouse: None,
            last_seen: now_ms(),
            unseen_since: None,
        })
    });
    let mut message = MSG::default();
    // SAFETY: creates this thread's message queue before its id is handed out, and a timer on it.
    let thread = unsafe {
        let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
        SetTimer(None, 0, TICK_MS, None);
        GetCurrentThreadId()
    };
    let _ = ready.send(thread);
    // SAFETY: a message loop on the thread that owns the hooks; low-level hook procedures run inside GetMessageW.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        match message.message {
            WAKE | WM_TIMER => maintain_and_answer(&shared),
            // SAFETY: a message this thread received.
            _ => unsafe {
                DispatchMessageW(&message);
            },
        }
    }
    HOOKS.with(|hooks| {
        if let Some(mut hooks) = hooks.borrow_mut().take() {
            hooks.unhook();
        }
    });
}

/// `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on a thread of their own with a
/// message loop. Each hook is installed while it has a subscriber. The hook
/// procedures only update the held keys and hand events to channels.
///
/// - The left Ctrl that AltGr sends is dropped, so AltGr reads as right Alt
///   (right Option) alone and never as Ctrl+Alt.
/// - Releasing Alt or Win after a chord of Ctrl, Alt and Win with no key
///   (a hold-to-talk or circle gesture) would open the menu bar or Start;
///   the release is masked with VK 0xE8 first, as is the release of a lone
///   Alt held past 0.25 s. A lone Alt tap and Shift+Alt (the input language
///   switch) are left alone.
/// - While keys are captured, keys other than modifiers are swallowed after
///   delivery, and so is the release of each key swallowed going down.
/// - When the system shows input the hooks did not see, the hooks are taken
///   as removed: every stream ends, as the Mac's disabled tap reports, and
///   subscribing again installs them afresh.
pub struct SystemInputMonitor {
    shared: Arc<Shared>,
    thread: u32,
}

impl SystemInputMonitor {
    pub fn start() -> ServiceResult<Self> {
        let shared = Arc::new(Shared::default());
        let (ready, started) = mpsc::channel();
        let hook_shared = shared.clone();
        std::thread::Builder::new()
            .name("perry-input".into())
            .spawn(move || run(hook_shared, ready))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        let thread = started.recv().map_err(|_| ServiceError::Failed("the input thread ended".into()))?;
        Ok(Self { shared, thread })
    }

    fn wake(&self) -> ServiceResult<()> {
        let (answer, answered) = mpsc::channel();
        self.shared.waiting.lock().unwrap_or_else(|poison| poison.into_inner()).push(answer);
        // SAFETY: posts to the input thread started in `start`.
        unsafe { PostThreadMessageW(self.thread, WAKE, WPARAM(0), LPARAM(0)) }
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        answered.recv().map_err(|_| ServiceError::Failed("the input thread ended".into()))?
    }
}

impl Drop for SystemInputMonitor {
    fn drop(&mut self) {
        // SAFETY: asks the input thread to leave its loop, which removes the hooks.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

impl InputMonitor for SystemInputMonitor {
    fn subscribe(&self, kind: InputKind) -> ServiceResult<Events<InputEvent>> {
        let events = match kind {
            InputKind::Keys => self.shared.keys.subscribe(),
            InputKind::Pointer => self.shared.pointer.subscribe(),
        };
        self.wake()?;
        Ok(events)
    }

    fn pointer_location(&self) -> Option<Point> {
        let _physical = PhysicalPixels::enter();
        let mut point = POINT::default();
        // SAFETY: writes the cursor position into a local.
        unsafe { GetCursorPos(&mut point) }.ok()?;
        Some(desktop_layout().to_logical_point(Point::new(f64::from(point.x), f64::from(point.y))))
    }

    fn capture_keys(&self, capture: bool) -> ServiceResult<()> {
        self.shared.capture.store(capture, Ordering::Relaxed);
        Ok(())
    }
}

fn own_window_at(point: POINT) -> bool {
    // SAFETY: plain window queries on a screen point; a null window reads as no process.
    unsafe {
        let top = GetAncestor(WindowFromPoint(point), GA_ROOT);
        let mut process_id = 0;
        GetWindowThreadProcessId(top, Some(&mut process_id));
        process_id != 0 && process_id == GetCurrentProcessId()
    }
}
