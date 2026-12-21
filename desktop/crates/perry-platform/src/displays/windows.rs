use std::cell::RefCell;
use std::sync::{Arc, mpsc};

use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG, PostThreadMessageW,
    RegisterClassW, SPI_SETWORKAREA, WINDOW_EX_STYLE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_QUIT, WM_SETTINGCHANGE,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use ::windows::core::{BOOL, w};

use super::layout::{DesktopLayout, Monitor};
use super::{Display, DisplayEvent, Displays};
use crate::geometry::{Point, Rect};
use crate::service::{Events, ServiceError, ServiceResult};
use crate::session_monitor::Subscribers;

const MONITORINFOF_PRIMARY: u32 = 1;

/// Puts this thread in per-monitor DPI awareness v2 while it lives, so window
/// and monitor rectangles come back in physical pixels.
pub(crate) struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    pub(crate) fn enter() -> Self {
        // SAFETY: changes only this thread's awareness and returns the previous one, which drop restores.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: restores the awareness context this thread had before `enter`.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

pub(crate) fn rect(rect: RECT) -> Rect {
    Rect::new(
        f64::from(rect.left),
        f64::from(rect.top),
        f64::from(rect.right - rect.left),
        f64::from(rect.bottom - rect.top),
    )
}

unsafe extern "system" fn collect_monitor(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the address of the Vec that `monitors` passes and keeps alive during EnumDisplayMonitors.
    let handles = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    handles.push(monitor);
    BOOL(1)
}

fn monitor(handle: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: `info` is a MONITORINFOEXW with its size set, and the DPI outputs are locals.
    let ok = unsafe {
        GetMonitorInfoW(handle, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool()
            && GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
    };
    if !ok {
        return None;
    }
    let name_length = info.szDevice.iter().position(|&unit| unit == 0).unwrap_or(info.szDevice.len());
    Some(Monitor {
        id: String::from_utf16_lossy(&info.szDevice[..name_length]),
        frame: rect(info.monitorInfo.rcMonitor),
        work_area: rect(info.monitorInfo.rcWork),
        scale: f64::from(dpi_x) / 96.0,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// The monitors now attached, in physical pixels.
pub(crate) fn desktop_layout() -> DesktopLayout {
    let _physical = PhysicalPixels::enter();
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback writes only into `handles`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut handles as *mut _ as isize)) };
    DesktopLayout::new(handles.into_iter().filter_map(monitor).collect())
}

thread_local! {
    static SUBSCRIBERS: RefCell<Option<Arc<Subscribers<DisplayEvent>>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn window_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let changed = match message {
        WM_DISPLAYCHANGE | WM_DPICHANGED => true,
        WM_SETTINGCHANGE => wparam.0 as u32 == SPI_SETWORKAREA.0,
        _ => false,
    };
    if changed {
        SUBSCRIBERS.with(|slot| {
            if let Some(subscribers) = slot.borrow().as_ref() {
                subscribers.send(DisplayEvent::Changed);
            }
        });
    }
    // SAFETY: forwards the message unchanged to the default procedure for this window.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Monitors from `EnumDisplayMonitors` with per-monitor DPI v2, and changes
/// from `WM_DISPLAYCHANGE`, `WM_DPICHANGED` and work-area changes, which are
/// broadcast to top-level windows only; the window that receives them is
/// never shown.
pub struct SystemDisplays {
    subscribers: Arc<Subscribers<DisplayEvent>>,
    thread: u32,
}

impl SystemDisplays {
    pub fn start() -> ServiceResult<Self> {
        let subscribers = Arc::new(Subscribers::default());
        let (ready, started) = mpsc::channel::<ServiceResult<u32>>();
        let window_subscribers = subscribers.clone();
        std::thread::Builder::new()
            .name("perry-displays".into())
            .spawn(move || run(window_subscribers, ready))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        let thread = started.recv().map_err(|_| ServiceError::Failed("the displays thread ended".into()))??;
        Ok(Self { subscribers, thread })
    }

    pub fn layout(&self) -> DesktopLayout {
        desktop_layout()
    }
}

fn run(subscribers: Arc<Subscribers<DisplayEvent>>, ready: mpsc::Sender<ServiceResult<u32>>) {
    SUBSCRIBERS.with(|slot| *slot.borrow_mut() = Some(subscribers));
    // SAFETY: the class uses a static name and a procedure that lives for the program; the popup is created
    // without WS_VISIBLE and never shown, and it is destroyed when the loop ends.
    let window = unsafe {
        let instance = match GetModuleHandleW(None) {
            Ok(module) => module.into(),
            Err(error) => {
                let _ = ready.send(Err(ServiceError::Failed(error.to_string())));
                return;
            }
        };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: instance,
            lpszClassName: w!("PerryDisplays"),
            ..Default::default()
        };
        RegisterClassW(&class);
        match CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
            w!("PerryDisplays"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) {
            Ok(window) => window,
            Err(error) => {
                let _ = ready.send(Err(ServiceError::Failed(error.to_string())));
                return;
            }
        }
    };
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

impl Drop for SystemDisplays {
    fn drop(&mut self) {
        // SAFETY: asks the window thread started in `start` to leave its loop.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

impl Displays for SystemDisplays {
    fn list(&self) -> Vec<Display> {
        desktop_layout().displays()
    }

    fn screen_at(&self, point: Point) -> Option<Display> {
        desktop_layout().display_at(point)
    }

    fn events(&self) -> Events<DisplayEvent> {
        self.subscribers.subscribe()
    }
}
