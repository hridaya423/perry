use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use perry_contract::event::ShellEvent;
use perry_contract::ui::WindowKind;
use perry_platform::displays::layout::DesktopLayout;
use perry_platform::displays::{Displays, SystemDisplays};
use perry_platform::geometry::{Point, Rect};
use serde::Deserialize;
use tauri::{
    App, AppHandle, Manager, Monitor, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::bridge::label;
use crate::host::Host;

const POINTER_INTERVAL: Duration = Duration::from_millis(16);
/// `App/Notch/NotchLayout.swift:78-85`: the window is the size cap plus shadow padding.
const SHADOW_WIDTH: f64 = 96.0;
const SHADOW_HEIGHT: f64 = 48.0;
/// `SessionPanelPresenter.swift:88-92`: the content fades for 0.10 s, the close spring settles, then the window is ordered out.
const CLOSE_SETTLE: Duration = Duration::from_millis(450);
/// An unmanaged X11 notch is parked off screen rather than unmapped: WebKitGTK holds back frames for about 120 ms after a map, which made the wake slow.
const PARKED_Y: i32 = -16000;

#[derive(Debug, Default)]
struct Pointer {
    visible: bool,
    device_pixel_ratio: Option<f64>,
    hit: Vec<Rect>,
    passing_through: bool,
    last: Option<(i32, i32)>,
    frame: Option<Rect>,
    origin: Option<(i32, i32)>,
    monitor: Option<MonitorKey>,
    parked: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct MonitorKey {
    name: Option<String>,
    position: (i32, i32),
    scale: f64,
}

impl MonitorKey {
    fn of(monitor: &Monitor) -> Self {
        let position = monitor.position();
        Self { name: monitor.name().cloned(), position: (position.x, position.y), scale: monitor.scale_factor() }
    }
}

impl Pointer {
    /// The page's ratio belongs to the monitor it was reported on, so another monitor forgets it.
    fn settle_on(&mut self, monitor: MonitorKey) -> f64 {
        if self.monitor.as_ref().is_some_and(|last| *last != monitor) {
            self.device_pixel_ratio = None;
        }
        self.monitor = Some(monitor);
        self.ratio()
    }

    /// Physical pixels per CSS pixel: the page's report, else the monitor's scale.
    fn ratio(&self) -> f64 {
        self.device_pixel_ratio.or_else(|| self.monitor.as_ref().map(|monitor| monitor.scale)).unwrap_or(1.0)
    }
}

/// What the click-through pump needs: the shapes the page reports and whether the window shows.
#[derive(Default)]
pub struct Notch {
    pointer: Mutex<Pointer>,
    wake: Condvar,
    shows: AtomicU64,
    parks: AtomicBool,
    displays: Option<SystemDisplays>,
}

impl Notch {
    fn lock(&self) -> std::sync::MutexGuard<'_, Pointer> {
        self.pointer.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn layout(&self) -> Option<DesktopLayout> {
        let displays = self.displays.as_ref()?;
        #[cfg(windows)]
        return Some(displays.layout());
        #[cfg(not(windows))]
        displays.layout()
    }
}

/// A GTK window on Wayland itself: it cannot read the pointer outside its own surface.
fn native_wayland() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var("GDK_BACKEND").map_or(true, |backend| backend != "x11")
}

pub fn create(app: &App) -> tauri::Result<()> {
    let displays = SystemDisplays::start()
        .map_err(|error| eprintln!("perry: the notch cannot read the desktop layout: {error}"))
        .ok();
    let notch = Arc::new(Notch { displays, ..Notch::default() });
    app.manage(notch.clone());
    let window = WebviewWindowBuilder::new(app, label(WindowKind::Notch), WebviewUrl::App("index.html".into()))
        .title("Perry")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .focusable(false)
        .visible_on_all_workspaces(true);
    #[cfg(windows)]
    let window = window.additional_browser_args(WEBVIEW_ARGS);
    let window = window.build()?;
    #[cfg(target_os = "linux")]
    unmanage(&window, notch.clone());
    fit(app.handle(), &window, On::Pointer);
    if !native_wayland() {
        let handle = app.handle().clone();
        std::thread::Builder::new().name("perry-notch-pointer".into()).spawn(move || pump(&handle, &notch))?;
    }
    Ok(())
}

fn notch_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(label(WindowKind::Notch))
}

fn state(app: &AppHandle) -> Arc<Notch> {
    app.state::<Arc<Notch>>().inner().clone()
}

/// Which monitor the notch belongs on.
#[derive(Debug, Clone, Copy)]
enum On<'a> {
    /// The one under the pointer, as `SessionPanelPresenter` opens the panel there.
    Pointer,
    /// The display with this id.
    Screen(&'a str),
    /// The one that holds this rectangle, in the logical points of the whole desktop.
    Frame(Rect),
    /// The one it is on.
    Current,
}

fn containing(monitors: &[Monitor], x: f64, y: f64) -> Option<&Monitor> {
    monitors.iter().find(|monitor| {
        let (position, size) = (monitor.position(), monitor.size());
        x >= f64::from(position.x)
            && y >= f64::from(position.y)
            && x < f64::from(position.x) + f64::from(size.width)
            && y < f64::from(position.y) + f64::from(size.height)
    })
}

fn monitor(app: &AppHandle, on: On<'_>) -> Option<Monitor> {
    let monitors = app.available_monitors().ok()?;
    let notch = state(app);
    // Display ids are not monitor names on Linux (RandR output against GTK model), so the layout maps them.
    let at = |physical: Point| containing(&monitors, physical.x, physical.y);
    let chosen = match on {
        On::Pointer => None,
        On::Screen(id) => monitors.iter().find(|monitor| monitor.name().is_some_and(|name| name == id)).or_else(|| {
            let layout = notch.layout()?;
            let (found, _) = layout.monitors().find(|(monitor, _)| monitor.id == id)?;
            at(Point::new(found.frame.mid_x(), found.frame.mid_y()))
        }),
        On::Frame(frame) => {
            notch.layout().and_then(|layout| at(layout.to_physical_point(Point::new(frame.mid_x(), frame.mid_y()))))
        }
        On::Current => {
            let last = notch.lock().monitor.clone();
            last.and_then(|last| {
                monitors.iter().find(|monitor| {
                    let key = MonitorKey::of(monitor);
                    key.name == last.name && key.position == last.position
                })
            })
        }
    };
    if let Some(found) = chosen {
        return Some(found.clone());
    }
    if let Ok(pointer) = app.cursor_position()
        && let Some(found) = containing(&monitors, pointer.x, pointer.y)
    {
        return Some(found.clone());
    }
    app.primary_monitor().ok().flatten().or_else(|| monitors.into_iter().next())
}

/// Sizes and places the notch window at the top center of the monitor (plan
/// decision 1, option a). Sizes come from the page's `devicePixelRatio`, not
/// the monitor scale: Windows text scaling changes the page's zoom alone
/// (spike report, problem 4).
fn fit(app: &AppHandle, window: &WebviewWindow, on: On<'_>) {
    let Some(monitor) = monitor(app, on) else { return };
    let notch = state(app);
    let mut pointer = notch.lock();
    let ratio = pointer.settle_on(MonitorKey::of(&monitor));
    let (position, size) = (monitor.position(), monitor.size());
    let (width, height) = match pointer.frame {
        Some(frame) if frame.width > 0.0 => (frame.width, frame.height),
        _ => {
            let screen_width = f64::from(size.width) / ratio;
            let screen_height = f64::from(size.height) / ratio;
            (800f64.min(screen_width - 64.0) + SHADOW_WIDTH, (screen_height * 0.62).min(540.0) + SHADOW_HEIGHT)
        }
    };
    let physical = PhysicalSize::new((width * ratio).round() as u32, (height * ratio).round() as u32);
    let x = position.x + ((f64::from(size.width) - f64::from(physical.width)) / 2.0).round() as i32;
    pointer.last = None;
    pointer.origin = Some((x, position.y));
    let to = PhysicalPosition::new(x, if pointer.parked { PARKED_Y } else { position.y });
    drop(pointer);
    // Moved first: Windows rescales a window that crosses to a monitor with another DPI.
    let _ = window.set_position(to);
    let _ = window.set_size(physical);
    let _ = window.set_position(to);
}

pub fn show(app: &AppHandle, screen: Option<&str>, activate: bool, peek: bool) {
    let Some(window) = notch_window(app) else { return };
    let notch = state(app);
    notch.shows.fetch_add(1, Ordering::SeqCst);
    notch.lock().parked = false;
    let on = screen.map_or(On::Pointer, On::Screen);
    fit(app, &window, on);
    let _ = window.set_focusable(activate && !peek);
    let _ = window.show();
    fit(app, &window, on);
    {
        let mut pointer = notch.lock();
        if !pointer.visible {
            let ignore = !native_wayland() || pointer.hit.is_empty();
            let _ = window.set_ignore_cursor_events(ignore);
            pointer.passing_through = ignore;
            pointer.last = None;
        }
        pointer.visible = true;
    }
    if activate && !peek {
        let _ = window.set_focus();
        take_focus(&window);
    }
    notch.wake.notify_all();
    let _ = app.state::<Host>().post(ShellEvent::WindowShown { kind: WindowKind::Notch });
}

/// An X11 window manager frame ignores the notch's input shape until the
/// pointer crosses it, so the notch is kept unmanaged. GTK creates the X
/// window on the first show; the window is still transparent then.
#[cfg(target_os = "linux")]
fn unmanage(window: &WebviewWindow, notch: Arc<Notch>) {
    if native_wayland() {
        return;
    }
    let _ = window.show();
    let _ = window.hide();
    std::thread::spawn(move || {
        match perry_platform::workspace::unmanage_own_window("Perry") {
            Ok(()) => notch.parks.store(true, Ordering::SeqCst),
            Err(error) => eprintln!("perry: the notch window stays managed, so its frame may take clicks: {error}"),
        }
        perry_engine::maintenance::perf_log::mark("launch.unmanaged");
    });
}

#[cfg(target_os = "linux")]
fn take_focus(window: &WebviewWindow) {
    let notch = state(window.app_handle());
    let shown = notch.shows.load(Ordering::SeqCst);
    std::thread::spawn(move || {
        for _ in 0..10 {
            if notch.shows.load(Ordering::SeqCst) != shown || !notch.lock().visible {
                return;
            }
            if perry_platform::workspace::focus_own_window("Perry").is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        eprintln!("perry: the window manager did not give Perry keyboard focus");
    });
}

#[cfg(windows)]
fn take_focus(window: &WebviewWindow) {
    if let Ok(handle) = window.hwnd()
        && let Err(error) = perry_platform::workspace::focus_own_window(handle.0 as isize)
    {
        eprintln!("perry: {error}");
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn take_focus(_window: &WebviewWindow) {}

pub fn hide(app: &AppHandle) {
    let Some(window) = notch_window(app) else { return };
    let notch = state(app);
    let shown = notch.shows.load(Ordering::SeqCst);
    let _ = window.set_focusable(false);
    let _ = window.set_ignore_cursor_events(true);
    {
        let mut pointer = notch.lock();
        pointer.visible = false;
        pointer.passing_through = true;
    }
    let _ = app.state::<Host>().post(ShellEvent::WindowHidden { kind: WindowKind::Notch });
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CLOSE_SETTLE);
        // On the window thread, where `show` also runs, so a show cannot slip between check and park.
        let _ = app.run_on_main_thread(move || {
            if notch.shows.load(Ordering::SeqCst) != shown {
                return;
            }
            if notch.parks.load(Ordering::SeqCst) {
                notch.lock().parked = true;
                let _ = window.set_position(PhysicalPosition::new(0, PARKED_Y));
            } else {
                let _ = window.hide();
            }
        });
    });
}

pub fn place(app: &AppHandle, frame: Rect) {
    state(app).lock().frame = Some(frame);
    if let Some(window) = notch_window(app) {
        fit(app, &window, On::Frame(frame));
    }
}

/// Windows has no key-without-activation state for another process's
/// foreground; the window takes focus input but is not raised.
pub fn focus_without_activating(app: &AppHandle) {
    if let Some(window) = notch_window(app) {
        let _ = window.set_focusable(true);
    }
}

/// WebView2 flags shared by every window (one browser process serves them all). Background networking,
/// component updates and reliability pings woke the browser, GPU and network processes while Perry idled.
#[cfg(windows)]
const WEBVIEW_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion \
    --autoplay-policy=no-user-gesture-required --disable-background-networking --disable-component-update \
    --disable-domain-reliability --disable-breakpad --no-pings --metrics-recording-only";

pub fn open_permission_helper(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(label(WindowKind::PermissionHelper)) {
        let _ = window.show();
        return;
    }
    let builder =
        WebviewWindowBuilder::new(app, label(WindowKind::PermissionHelper), WebviewUrl::App("index.html".into()))
            .title("Perry")
            .inner_size(420.0, 200.0)
            .transparent(true)
            .decorations(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .shadow(true);
    #[cfg(windows)]
    let builder = builder.additional_browser_args(WEBVIEW_ARGS);
    let built = builder.build();
    match built {
        Ok(window) => {
            if let Some(monitor) = monitor(app, On::Pointer) {
                let (position, size) = (monitor.position(), monitor.size());
                let outer = window.outer_size().unwrap_or(PhysicalSize::new(420, 200));
                let x = position.x + (i64::from(size.width) - i64::from(outer.width)) as i32 / 2;
                let y = position.y + (f64::from(size.height) * 0.7) as i32;
                let _ = window.set_position(PhysicalPosition::new(x, y));
            }
            let _ = window.show();
            let _ = app.state::<Host>().post(ShellEvent::WindowShown { kind: WindowKind::PermissionHelper });
        }
        Err(error) => eprintln!("perry: the permission helper did not open: {error}"),
    }
}

#[derive(Debug, Deserialize)]
pub struct Metrics {
    device_pixel_ratio: f64,
    hit: Vec<Rect>,
}

/// A click on the open notch when another app has keyboard focus. The notch is
/// unmanaged on X11, so no window manager hands it focus on a click.
#[tauri::command]
pub fn perry_notch_focus(window: WebviewWindow) {
    let _ = window.set_focusable(true);
    let _ = window.set_focus();
    take_focus(&window);
}

/// The page reports its zoom and the rectangles that take the pointer, in CSS
/// pixels from the window's top left. Everything else passes clicks through.
#[tauri::command]
pub fn perry_notch_metrics(window: WebviewWindow, metrics: Metrics, host: State<'_, Host>) {
    let app = window.app_handle();
    let notch = state(app);
    let changed_ratio = {
        let mut pointer = notch.lock();
        let changed = pointer.device_pixel_ratio != Some(metrics.device_pixel_ratio);
        pointer.device_pixel_ratio = Some(metrics.device_pixel_ratio);
        pointer.hit = metrics.hit;
        pointer.last = None;
        if native_wayland() && pointer.visible {
            pointer.passing_through = pointer.hit.is_empty();
            let _ = window.set_ignore_cursor_events(pointer.passing_through);
        }
        changed
    };
    if changed_ratio {
        let _ = host.post(ShellEvent::ScaleChanged { device_pixel_ratio: metrics.device_pixel_ratio });
        fit(app, &window, On::Current);
    }
}

/// While the notch shows, follows the pointer to let clicks through outside
/// the drawn shape and to feed hover to the engine. Parks while hidden, so
/// nothing runs at rest; resting hover comes from the input monitor.
fn pump(app: &AppHandle, notch: &Notch) {
    let mut changes = notch.displays.as_ref().map(|displays| displays.events());
    let mut layout = None;
    loop {
        {
            let mut pointer = notch.lock();
            while !pointer.visible {
                pointer = notch.wake.wait(pointer).unwrap_or_else(|poison| poison.into_inner());
                layout = None;
            }
        }
        std::thread::sleep(POINTER_INTERVAL);
        let (Some(window), Ok(cursor)) = (notch_window(app), app.cursor_position()) else { continue };
        if let Some(changes) = &mut changes {
            while changes.try_recv().is_ok() {
                layout = None;
            }
        }
        let at = (cursor.x.round() as i32, cursor.y.round() as i32);
        let mut pointer = notch.lock();
        let Some((origin_x, origin_y)) = pointer.origin else { continue };
        if !pointer.visible || pointer.last == Some(at) {
            continue;
        }
        pointer.last = Some(at);
        let ratio = pointer.ratio();
        let local = Point { x: (cursor.x - f64::from(origin_x)) / ratio, y: (cursor.y - f64::from(origin_y)) / ratio };
        let inside = pointer.hit.iter().any(|rect| rect.contains(local));
        if inside == pointer.passing_through {
            pointer.passing_through = !inside;
            drop(pointer);
            let _ = window.set_ignore_cursor_events(!inside);
        } else {
            drop(pointer);
        }
        // The engine works in logical points; the cursor is read in physical pixels.
        let physical = Point { x: cursor.x, y: cursor.y };
        if layout.is_none() {
            layout = notch.layout();
        }
        let point = layout.as_ref().map_or(physical, |layout| layout.to_logical_point(physical));
        let _ = app.state::<Host>().post(ShellEvent::PointerMoved { screen: None, point });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor_key(name: &str, x: i32, scale: f64) -> MonitorKey {
        MonitorKey { name: Some(name.into()), position: (x, 0), scale }
    }

    #[test]
    fn another_monitor_forgets_the_page_s_ratio_until_the_page_reports_again() {
        let mut pointer = Pointer::default();
        assert_eq!(pointer.settle_on(monitor_key("left", 0, 1.0)), 1.0);
        pointer.device_pixel_ratio = Some(1.25);
        assert_eq!(pointer.settle_on(monitor_key("left", 0, 1.0)), 1.25);
        assert_eq!(pointer.settle_on(monitor_key("right", 1920, 1.5)), 1.5);
        assert_eq!(pointer.device_pixel_ratio, None);
        pointer.device_pixel_ratio = Some(1.875);
        assert_eq!(pointer.settle_on(monitor_key("right", 1920, 1.5)), 1.875);
        assert_eq!(pointer.settle_on(monitor_key("right", 1920, 2.0)), 2.0, "a rescaled monitor is another one");
    }

    #[test]
    fn a_ratio_reported_before_the_first_placement_is_kept() {
        let mut pointer = Pointer { device_pixel_ratio: Some(1.25), ..Pointer::default() };
        assert_eq!(pointer.settle_on(monitor_key("left", 0, 1.0)), 1.25);
    }
}
