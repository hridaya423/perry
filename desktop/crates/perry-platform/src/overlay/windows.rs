use std::sync::{Arc, mpsc};

use ::windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HTTRANSPARENT, HWND_TOPMOST, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, ULW_ALPHA, UPDATELAYEREDWINDOWINFO,
    UpdateLayeredWindowIndirect, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE, WM_APP, WM_NCHITTEST, WM_QUIT,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use ::windows::core::w;

use super::raster::{Patch, SoftwareCanvas};
use super::{DisplayList, OverlayBackend, OverlaySurface, OverlaySurfaces};
use crate::displays::windows::{PhysicalPixels, desktop_layout};
use crate::geometry::Rect;
use crate::service::{ServiceError, ServiceResult};

type Job = Box<dyn FnOnce() + Send>;

struct UiThread {
    jobs: mpsc::Sender<Job>,
    thread: u32,
}

fn failed(error: impl std::fmt::Display) -> ServiceError {
    ServiceError::Failed(format!("overlay window: {error}"))
}

impl UiThread {
    fn start() -> ServiceResult<Self> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let (ready, started) = mpsc::channel::<ServiceResult<u32>>();
        std::thread::Builder::new()
            .name("perry-overlay".into())
            .spawn(move || run(inbox, ready))
            .map_err(failed)?;
        let thread = started.recv().map_err(|_| failed("the overlay thread ended"))??;
        Ok(Self { jobs, thread })
    }

    fn call<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> ServiceResult<T> {
        let (reply, answer) = mpsc::channel();
        self.jobs
            .send(Box::new(move || {
                let _ = reply.send(job());
            }))
            .map_err(|_| failed("the overlay thread ended"))?;
        // SAFETY: wakes the overlay thread's message loop; the thread created its queue before reporting its id.
        unsafe { PostThreadMessageW(self.thread, WM_APP, WPARAM(0), LPARAM(0)) }.map_err(failed)?;
        answer.recv().map_err(|_| failed("the overlay thread ended"))
    }
}

impl Drop for UiThread {
    fn drop(&mut self) {
        // SAFETY: asks the overlay thread started in `start` to leave its loop.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn window_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    // SAFETY: forwards the message unchanged to the default procedure for this window.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn run(inbox: mpsc::Receiver<Job>, ready: mpsc::Sender<ServiceResult<u32>>) {
    let _physical = PhysicalPixels::enter();
    let mut message = MSG::default();
    // SAFETY: registers a class with a static name and a procedure that lives for the program, and creates this
    // thread's message queue so PostThreadMessageW can reach it before the first window exists.
    let registered = unsafe {
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        GetModuleHandleW(None).map(|module| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_procedure),
                hInstance: module.into(),
                lpszClassName: w!("PerryOverlay"),
                ..Default::default()
            };
            RegisterClassW(&class);
        })
    };
    if let Err(error) = registered {
        let _ = ready.send(Err(failed(error)));
        return;
    }
    // SAFETY: returns this thread's id.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    // SAFETY: a standard message loop on the thread that owns every overlay window; it ends on WM_QUIT or an error.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.hwnd.is_invalid() && message.message == WM_APP {
                while let Ok(job) = inbox.try_recv() {
                    job();
                }
                continue;
            }
            DispatchMessageW(&message);
        }
    }
}

/// Layered, click-through, topmost tool windows, one per monitor or panel,
/// in physical pixels under per-monitor DPI awareness v2, each drawn at its
/// monitor's scale and updated with `UpdateLayeredWindowIndirect` over the
/// changed rectangle only.
pub struct SystemOverlaySurfaces {
    thread: Arc<UiThread>,
}

impl SystemOverlaySurfaces {
    pub fn start() -> ServiceResult<Self> {
        Ok(Self { thread: Arc::new(UiThread::start()?) })
    }

    pub fn backend(&self) -> OverlayBackend {
        OverlayBackend::Windows
    }

    fn surface(&self, display_id: &str, panel: Option<Rect>) -> ServiceResult<Box<dyn OverlaySurface>> {
        let layout = desktop_layout();
        let (monitor, logical) = layout
            .monitors()
            .find(|(monitor, _)| monitor.id == display_id)
            .map(|(monitor, logical)| (monitor.clone(), logical))
            .ok_or_else(|| ServiceError::NotAvailable(format!("no display {display_id}")))?;
        let scale = monitor.scale;
        let (frame, pixels) = match panel {
            Some(panel) => (
                panel,
                Rect::new(
                    monitor.frame.x + ((panel.x - logical.x) * scale).round(),
                    monitor.frame.y + ((panel.y - logical.y) * scale).round(),
                    (panel.width * scale).ceil(),
                    (panel.height * scale).ceil(),
                ),
            ),
            None => (logical, monitor.frame),
        };
        let native = self.thread.call(move || Native::create(pixels))??;
        Ok(Box::new(WindowsSurface {
            thread: self.thread.clone(),
            native,
            frame,
            canvas: SoftwareCanvas::new(native.width as u32, native.height as u32, scale),
            presented: false,
            visible: false,
        }))
    }
}

impl OverlaySurfaces for SystemOverlaySurfaces {
    fn create(&self, display_id: &str) -> ServiceResult<Box<dyn OverlaySurface>> {
        self.surface(display_id, None)
    }

    fn create_panel(&self, display_id: &str, frame: Rect) -> ServiceResult<Box<dyn OverlaySurface>> {
        self.surface(display_id, Some(frame))
    }
}

#[derive(Debug, Clone, Copy)]
struct Native {
    window: isize,
    dc: isize,
    bitmap: isize,
    previous: isize,
    bits: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Native {
    fn create(pixels: Rect) -> ServiceResult<Self> {
        let (x, y) = (pixels.x as i32, pixels.y as i32);
        let (width, height) = (pixels.width.max(1.0) as i32, pixels.height.max(1.0) as i32);
        // SAFETY: runs on the overlay thread, which registered the class; every handle made here is kept in
        // `Native` and released in `destroy` on the same thread.
        unsafe {
            let module = GetModuleHandleW(None).map_err(failed)?;
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(
                    WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0,
                ),
                w!("PerryOverlay"),
                w!("Perry overlay"),
                WS_POPUP,
                x,
                y,
                width,
                height,
                None,
                None,
                Some(module.into()),
                None,
            )
            .map_err(failed)?;
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(dc);
                    let _ = DestroyWindow(window);
                    return Err(failed(error));
                }
            };
            let previous = SelectObject(dc, bitmap.into());
            Ok(Self {
                window: window.0 as isize,
                dc: dc.0 as isize,
                bitmap: bitmap.0 as isize,
                previous: previous.0 as isize,
                bits: bits as usize,
                x,
                y,
                width,
                height,
            })
        }
    }

    fn window(&self) -> HWND {
        HWND(self.window as *mut _)
    }

    fn present(&self, patch: Option<&Patch>, full: bool) -> ServiceResult<()> {
        if let Some(patch) = patch {
            let row = patch.at.width as usize * 4;
            let stride = self.width as usize * 4;
            for (i, source) in patch.bgra.chunks_exact(row).enumerate() {
                let start = (patch.at.y as usize + i) * stride + patch.at.x as usize * 4;
                // SAFETY: `bits` is the DIB section of `width` by `height` 32-bit pixels made in `create`; the
                // patch lies inside the canvas of the same size, so the row fits.
                unsafe {
                    std::ptr::copy_nonoverlapping(source.as_ptr(), (self.bits as *mut u8).add(start), row);
                }
            }
        }
        let position = POINT { x: self.x, y: self.y };
        let size = SIZE { cx: self.width, cy: self.height };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dirty = patch.filter(|_| !full).map(|p| RECT {
            left: p.at.x,
            top: p.at.y,
            right: p.at.x + p.at.width as i32,
            bottom: p.at.y + p.at.height as i32,
        });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: HDC::default(),
            pptDst: &position,
            psize: &size,
            hdcSrc: HDC(self.dc as *mut _),
            pptSrc: &origin,
            crKey: COLORREF(0),
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty.as_ref().map_or(std::ptr::null(), |r| r as *const RECT),
        };
        // SAFETY: every pointer in `info` refers to a local that outlives the call, and the source DC holds the
        // window-sized premultiplied DIB.
        let ok = unsafe { UpdateLayeredWindowIndirect(self.window(), &info) }.as_bool();
        if ok { Ok(()) } else { Err(failed(::windows::core::Error::from_thread())) }
    }

    fn show(&self, visible: bool) {
        // SAFETY: the window belongs to this thread; showing never activates it.
        unsafe {
            if visible {
                let _ = ShowWindow(self.window(), SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.window(),
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            } else {
                let _ = ShowWindow(self.window(), SW_HIDE);
            }
        }
    }

    fn exclude(&self, exclude: bool) -> ServiceResult<()> {
        let affinity = if exclude { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        // SAFETY: the window belongs to this process.
        unsafe { SetWindowDisplayAffinity(self.window(), affinity) }.map_err(failed)
    }

    fn destroy(&self) {
        // SAFETY: releases the handles made in `create`, on the thread that made them, once.
        unsafe {
            SelectObject(HDC(self.dc as *mut _), HGDIOBJ(self.previous as *mut _));
            let _ = DeleteObject(HBITMAP(self.bitmap as *mut _).into());
            let _ = DeleteDC(HDC(self.dc as *mut _));
            let _ = DestroyWindow(self.window());
        }
    }
}

struct WindowsSurface {
    thread: Arc<UiThread>,
    native: Native,
    frame: Rect,
    canvas: SoftwareCanvas,
    presented: bool,
    visible: bool,
}

impl WindowsSurface {
    fn present(&mut self, patch: Option<Patch>) -> ServiceResult<()> {
        let native = self.native;
        let full = !self.presented;
        self.presented = true;
        self.thread.call(move || native.present(patch.as_ref(), full))?
    }
}

impl OverlaySurface for WindowsSurface {
    fn frame(&self) -> Rect {
        self.frame
    }

    fn submit(&mut self, list: DisplayList) -> ServiceResult<()> {
        match self.canvas.render(&list) {
            Some(patch) => self.present(Some(patch)),
            None => Ok(()),
        }
    }

    fn set_visible(&mut self, visible: bool) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        if visible && !self.presented {
            let _ = self.present(None);
        }
        let native = self.native;
        let _ = self.thread.call(move || native.show(visible));
    }

    fn exclude_from_capture(&mut self, exclude: bool) -> ServiceResult<()> {
        let native = self.native;
        self.thread.call(move || native.exclude(exclude))?
    }
}

impl Drop for WindowsSurface {
    fn drop(&mut self) {
        let native = self.native;
        let _ = self.thread.call(move || native.destroy());
    }
}
