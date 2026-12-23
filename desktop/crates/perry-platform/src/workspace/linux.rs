use std::thread::sleep;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, EventMask, InputFocus, MapState,
};

use super::rules::{LinuxSession, atspi_window_id, linux_session};
use super::x11::{X11, app_identity, x11_error};
use super::{AppRef, Window, WindowIdentity, Workspace, check_url_for};
use crate::accessibility::atspi::{Atspi, Node};
use crate::accessibility::roles::atspi_state;
use crate::geometry::{Point, Rect};
use crate::service::{ServiceError, ServiceResult};

fn detached(program: &str, arguments: &[&str]) -> ServiceResult<()> {
    use std::os::unix::process::CommandExt;
    let mut child = std::process::Command::new(program)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|error| ServiceError::NotAvailable(format!("{program}: {error}")))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub(crate) fn current_session() -> Option<LinuxSession> {
    linux_session(
        std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
        std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
        std::env::var("DISPLAY").ok().as_deref(),
    )
}

/// The identity and app of an AT-SPI application, for Wayland where windows have no other identity.
pub(crate) fn atspi_identity(atspi: &Atspi, application: &Node, title: &str) -> (WindowIdentity, AppRef) {
    let name = atspi.name(application);
    let process_id = atspi.process_id(application);
    app_identity(process_id, &[Some(name.as_str())], None, title)
}

enum Backend {
    X11(Box<X11>),
    Wayland(Atspi),
}

/// X11: EWMH client lists, `_NET_ACTIVE_WINDOW` and `_NET_WM_PID`, with apps
/// named by desktop file ID. Wayland: the AT-SPI application list, which has
/// no stacking order and frames the compositor may not report; bringing another
/// app forward is not allowed there.
pub struct SystemWorkspace {
    backend: Backend,
}

impl SystemWorkspace {
    pub fn connect() -> ServiceResult<Self> {
        let backend = match current_session() {
            Some(LinuxSession::X11) => Backend::X11(Box::new(X11::connect()?)),
            Some(LinuxSession::Wayland) => Backend::Wayland(Atspi::connect()?),
            None => return Err(ServiceError::NotAvailable("no X11 or Wayland display".into())),
        };
        Ok(Self { backend })
    }
}

fn x11_windows(x11: &X11) -> Vec<Window> {
    let layout = x11.layout();
    x11.stacking()
        .into_iter()
        .rev()
        .filter(|window| x11.listed(*window))
        .enumerate()
        .filter_map(|(z, window)| {
            let frame = x11.frame(window)?;
            let (_, app) = x11.identity(window);
            Some(Window {
                id: u64::from(window),
                app,
                title: x11.title(window),
                frame: layout.to_logical_rect(frame),
                z: z as i64,
                is_on_screen: !x11.hidden(window),
            })
        })
        .collect()
}

fn wayland_windows(atspi: &Atspi) -> Vec<Window> {
    let mut windows: Vec<Window> = Vec::new();
    for application in atspi.applications() {
        for frame in atspi.frames(&application) {
            let title = atspi.name(&frame);
            let (_, app) = atspi_identity(atspi, &application, &title);
            let states = atspi.states(&frame);
            windows.push(Window {
                id: atspi_window_id(&frame.bus, frame.path.as_str()),
                app,
                title,
                frame: atspi.extents(&frame).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)),
                z: if states.contains(atspi_state::ACTIVE) { 0 } else { 1 },
                is_on_screen: states.contains(atspi_state::SHOWING),
            });
        }
    }
    windows.sort_by_key(|window| window.z);
    for (z, window) in windows.iter_mut().enumerate() {
        window.z = z as i64;
    }
    windows
}

fn unique_apps(windows: Vec<Window>) -> Vec<AppRef> {
    let mut apps: Vec<AppRef> = Vec::new();
    for window in windows {
        if !apps.iter().any(|app| app.process_id == window.app.process_id && app.id == window.app.id) {
            apps.push(window.app);
        }
    }
    apps
}

fn x11_activate(x11: &X11, app: &AppRef) -> ServiceResult<()> {
    let target = x11
        .stacking()
        .into_iter()
        .rev()
        .find(|window| {
            let (_, candidate) = x11.identity(*window);
            if app.process_id != 0 { candidate.process_id == app.process_id } else { candidate.id == app.id }
        })
        .ok_or_else(|| ServiceError::Failed(format!("{} has no window to bring forward", app.name)))?;
    x11_focus(x11, target, &app.name, |x11| x11.active_window() == Some(target))
}

/// Window managers answer a pager's `_NET_ACTIVE_WINDOW` (source 2) even
/// while another app holds focus; they refuse an app's own request then. The
/// request is resent until `landed`, since a window manager reads the
/// window's input hint when the request arrives.
fn x11_focus(x11: &X11, target: u32, name: &str, landed: impl Fn(&X11) -> bool) -> ServiceResult<()> {
    let deadline = Instant::now() + Duration::from_millis(800);
    while Instant::now() < deadline {
        let message = ClientMessageEvent::new(32, target, x11.atoms._NET_ACTIVE_WINDOW, [2u32, 0, 0, 0, 0]);
        x11.connection
            .send_event(false, x11.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, message)
            .map_err(x11_error)?;
        x11.connection.flush().map_err(x11_error)?;
        let retry = Instant::now() + Duration::from_millis(100);
        while Instant::now() < retry {
            if landed(x11) {
                return Ok(());
            }
            sleep(Duration::from_millis(20));
        }
    }
    Err(ServiceError::Failed(format!("the window manager did not bring {name} forward")))
}

fn input_focus_within(x11: &X11, target: u32) -> bool {
    let Some(mut window) =
        x11.connection.get_input_focus().ok().and_then(|cookie| cookie.reply().ok()).map(|reply| reply.focus)
    else {
        return false;
    };
    while window != 0 && window != x11.root {
        if window == target {
            return true;
        }
        let Some(parent) =
            x11.connection.query_tree(window).ok().and_then(|cookie| cookie.reply().ok()).map(|tree| tree.parent)
        else {
            return false;
        };
        window = parent;
    }
    false
}

fn x11_session() -> ServiceResult<X11> {
    if current_session() != Some(LinuxSession::X11) {
        return Err(ServiceError::NotAvailable("Wayland has no unmanaged windows or app focus requests".into()));
    }
    X11::connect()
}

fn own_root_windows(x11: &X11, title: &str) -> Vec<(u32, MapState, bool)> {
    let own = std::process::id();
    let Some(tree) = x11.connection.query_tree(x11.root).ok().and_then(|cookie| cookie.reply().ok()) else {
        return Vec::new();
    };
    tree.children
        .into_iter()
        .rev()
        .filter(|window| x11.process_id(*window) == own && x11.title(*window) == title)
        .filter_map(|window| {
            let attributes = x11.connection.get_window_attributes(window).ok()?.reply().ok()?;
            Some((window, attributes.map_state, attributes.override_redirect))
        })
        .collect()
}

pub(crate) fn unmanage_own_window(title: &str) -> ServiceResult<()> {
    let x11 = x11_session()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let unmapped: Vec<u32> = own_root_windows(&x11, title)
            .into_iter()
            .filter(|(_, state, override_redirect)| *state == MapState::UNMAPPED && !override_redirect)
            .map(|(window, _, _)| window)
            .collect();
        if !unmapped.is_empty() {
            for window in unmapped {
                x11.connection
                    .change_window_attributes(window, &ChangeWindowAttributesAux::new().override_redirect(1))
                    .map_err(x11_error)?
                    .check()
                    .map_err(x11_error)?;
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ServiceError::Failed(format!("Perry has no unmapped window titled {title}")));
        }
        sleep(Duration::from_millis(20));
    }
}

fn own_focused_window(x11: &X11) -> Option<u32> {
    let own = std::process::id();
    let mut window = x11.connection.get_input_focus().ok()?.reply().ok()?.focus;
    while window > 1 && window != x11.root {
        if x11.process_id(window) == own {
            return Some(window);
        }
        window = x11.connection.query_tree(window).ok()?.reply().ok()?.parent;
    }
    None
}

/// An unmanaged window takes focus with `SetInputFocus`, since no window
/// manager answers for it; a managed one goes through the window manager.
pub(crate) fn focus_own_window(title: &str) -> ServiceResult<()> {
    let x11 = x11_session()?;
    let unmanaged = own_root_windows(&x11, title)
        .into_iter()
        .find(|(_, state, override_redirect)| *state == MapState::VIEWABLE && *override_redirect)
        .map(|(window, _, _)| window);
    if let Some(target) = unmanaged {
        let deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < deadline {
            x11.connection
                .set_input_focus(InputFocus::PARENT, target, x11rb::CURRENT_TIME)
                .map_err(x11_error)?
                .check()
                .map_err(x11_error)?;
            let retry = Instant::now() + Duration::from_millis(100);
            while Instant::now() < retry {
                if input_focus_within(&x11, target) {
                    return Ok(());
                }
                sleep(Duration::from_millis(20));
            }
        }
        return Err(ServiceError::Failed(format!("{title} did not keep keyboard focus")));
    }
    let own = std::process::id();
    let target = x11
        .stacking()
        .into_iter()
        .rev()
        .find(|window| x11.process_id(*window) == own && x11.title(*window) == title)
        .ok_or_else(|| ServiceError::Failed(format!("Perry has no window titled {title}")))?;
    x11_focus(&x11, target, title, |x11| input_focus_within(x11, target))
}

impl Workspace for SystemWorkspace {
    fn frontmost(&self) -> Option<AppRef> {
        match &self.backend {
            Backend::X11(x11) => {
                own_focused_window(x11).or_else(|| x11.active_window()).map(|window| x11.identity(window).1)
            }
            Backend::Wayland(atspi) => atspi
                .active_frame()
                .map(|(application, frame)| atspi_identity(atspi, &application, &atspi.name(&frame)).1),
        }
    }

    fn running_apps(&self) -> Vec<AppRef> {
        unique_apps(self.windows())
    }

    fn windows(&self) -> Vec<Window> {
        match &self.backend {
            Backend::X11(x11) => x11_windows(x11),
            Backend::Wayland(atspi) => wayland_windows(atspi),
        }
    }

    /// `None` on Wayland, where window frames have no position on the desktop.
    fn window_at(&self, point: Point) -> Option<Window> {
        if matches!(self.backend, Backend::Wayland(_)) {
            return None;
        }
        self.windows().into_iter().find(|window| window.is_on_screen && window.frame.contains(point))
    }

    fn activate(&self, app: &AppRef) -> ServiceResult<()> {
        match &self.backend {
            Backend::X11(x11) => x11_activate(x11, app),
            Backend::Wayland(_) => {
                Err(ServiceError::NotAvailable("Wayland does not let Perry bring another app forward".into()))
            }
        }
    }

    /// Launches the app's desktop file with the URL through `gtk-launch`,
    /// which works for deb, Flatpak and Snap installs alike, or `gio launch`
    /// where GTK's tool is not installed; both run the entry's own `Exec`.
    /// Without either, or for an app with no desktop file ID, runs the
    /// process's own executable. A running browser hands the URL to its open
    /// instance. The process is detached: the browser outlives Perry.
    fn open_url_in(&self, app: &AppRef, url: &str) -> ServiceResult<()> {
        check_url_for(app, url)?;
        let launched = match app.id.strip_suffix(".desktop") {
            Some(id) => detached("gtk-launch", &[id, url]).or_else(|error| match error {
                ServiceError::NotAvailable(_) => match super::x11::desktop_file_path(&app.id) {
                    Some(path) => detached("gio", &["launch", &path.to_string_lossy(), url]),
                    None => Err(error),
                },
                error => Err(error),
            }),
            None => Err(ServiceError::NotAvailable(format!("{} has no desktop file", app.name))),
        };
        if let Err(ServiceError::NotAvailable(_)) = launched {
            let executable = std::fs::read_link(format!("/proc/{}/exe", app.process_id))
                .map_err(|_| ServiceError::NotAvailable(format!("{} is not running", app.name)))?;
            detached(&executable.to_string_lossy(), &[url])?;
        } else {
            launched?;
        }
        let _ = self.activate(app);
        Ok(())
    }

    fn current_process_id(&self) -> u32 {
        std::process::id()
    }
}
