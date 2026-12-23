use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window as XWindow};
use x11rb::rust_connection::RustConnection;

use super::rules::{desktop_entry_value, linux_desktop_id, parse_wm_class};
use super::{AppIcon, AppRef, WindowIdentity};
use crate::displays::layout::{DesktopLayout, Monitor, x11_scale};
use crate::geometry::Rect;
use crate::service::{ServiceError, ServiceResult};

x11rb::atom_manager! {
    pub(crate) Atoms: AtomsCookie {
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WORKAREA,
        _NET_CURRENT_DESKTOP,
        _NET_FRAME_EXTENTS,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_CM_S0,
        _GTK_APPLICATION_ID,
        UTF8_STRING,
        CLIPBOARD,
        TARGETS,
        INCR,
        PERRY_SELECTION,
        RESOURCE_MANAGER,
    }
}

pub(crate) struct X11 {
    pub(crate) connection: RustConnection,
    pub(crate) root: XWindow,
    pub(crate) atoms: Atoms,
}

pub(crate) fn x11_error(error: impl std::fmt::Display) -> ServiceError {
    ServiceError::Failed(format!("X11: {error}"))
}

impl X11 {
    pub(crate) fn connect() -> ServiceResult<Self> {
        let (connection, screen) = RustConnection::connect(None)
            .map_err(|error| ServiceError::NotAvailable(format!("no X11 display: {error}")))?;
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection).map_err(x11_error)?.reply().map_err(x11_error)?;
        Ok(Self { connection, root, atoms })
    }

    pub(crate) fn property(&self, window: XWindow, property: u32, kind: impl Into<u32>) -> Option<Vec<u8>> {
        let reply = self.connection.get_property(false, window, property, kind, 0, u32::MAX / 4).ok()?.reply().ok()?;
        (reply.format != 0).then_some(reply.value)
    }

    pub(crate) fn cardinals(&self, window: XWindow, property: u32, kind: impl Into<u32>) -> Vec<u32> {
        let Ok(Ok(reply)) =
            self.connection.get_property(false, window, property, kind, 0, u32::MAX / 4).map(|cookie| cookie.reply())
        else {
            return Vec::new();
        };
        reply.value32().map(Iterator::collect).unwrap_or_default()
    }

    pub(crate) fn text(&self, window: XWindow, property: u32) -> Option<String> {
        let bytes = self.property(window, property, AtomEnum::ANY)?;
        Some(String::from_utf8_lossy(&bytes).trim_end_matches('\0').to_owned())
    }

    pub(crate) fn title(&self, window: XWindow) -> String {
        self.text(window, self.atoms._NET_WM_NAME)
            .filter(|title| !title.is_empty())
            .or_else(|| self.text(window, AtomEnum::WM_NAME.into()))
            .unwrap_or_default()
    }

    pub(crate) fn process_id(&self, window: XWindow) -> u32 {
        self.cardinals(window, self.atoms._NET_WM_PID, AtomEnum::CARDINAL).first().copied().unwrap_or(0)
    }

    /// Client windows bottom to top.
    pub(crate) fn stacking(&self) -> Vec<XWindow> {
        let stacked = self.cardinals(self.root, self.atoms._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW);
        if stacked.is_empty() {
            self.cardinals(self.root, self.atoms._NET_CLIENT_LIST, AtomEnum::WINDOW)
        } else {
            stacked
        }
    }

    pub(crate) fn active_window(&self) -> Option<XWindow> {
        self.cardinals(self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW)
            .first()
            .copied()
            .filter(|window| *window != 0)
    }

    pub(crate) fn listed(&self, window: XWindow) -> bool {
        let types = self.cardinals(window, self.atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
        !types
            .iter()
            .any(|kind| *kind == self.atoms._NET_WM_WINDOW_TYPE_DOCK || *kind == self.atoms._NET_WM_WINDOW_TYPE_DESKTOP)
    }

    pub(crate) fn hidden(&self, window: XWindow) -> bool {
        self.cardinals(window, self.atoms._NET_WM_STATE, AtomEnum::ATOM).contains(&self.atoms._NET_WM_STATE_HIDDEN)
    }

    /// The window's frame in root pixels, decorations included.
    pub(crate) fn frame(&self, window: XWindow) -> Option<Rect> {
        let geometry = self.connection.get_geometry(window).ok()?.reply().ok()?;
        let origin = self.connection.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
        let extents = self.cardinals(window, self.atoms._NET_FRAME_EXTENTS, AtomEnum::CARDINAL);
        let [left, right, top, bottom] = <[u32; 4]>::try_from(extents.as_slice()).unwrap_or([0; 4]).map(f64::from);
        Some(Rect::new(
            f64::from(origin.dst_x) - left,
            f64::from(origin.dst_y) - top,
            f64::from(geometry.width) + left + right,
            f64::from(geometry.height) + top + bottom,
        ))
    }

    /// The child of the root that holds `window`: the window manager's frame, or the window itself.
    pub(crate) fn top_level(&self, window: XWindow) -> XWindow {
        let mut current = window;
        for _ in 0..16 {
            let Some(tree) = self.connection.query_tree(current).ok().and_then(|cookie| cookie.reply().ok()) else {
                return current;
            };
            if tree.parent == self.root || tree.parent == 0 {
                return current;
            }
            current = tree.parent;
        }
        current
    }

    pub(crate) fn has_compositor(&self) -> bool {
        self.connection
            .get_selection_owner(self.atoms._NET_WM_CM_S0)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.owner != 0)
    }

    pub(crate) fn layout(&self) -> DesktopLayout {
        let resources = self.text(self.root, self.atoms.RESOURCE_MANAGER);
        let scale = x11_scale(resources.as_deref(), std::env::var("GDK_SCALE").ok().as_deref());
        let desktop = self
            .cardinals(self.root, self.atoms._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL)
            .first()
            .copied()
            .unwrap_or(0);
        let areas = self.cardinals(self.root, self.atoms._NET_WORKAREA, AtomEnum::CARDINAL);
        let work_area = areas
            .as_chunks::<4>()
            .0
            .get(desktop as usize)
            .map(|area| Rect::new(f64::from(area[0]), f64::from(area[1]), f64::from(area[2]), f64::from(area[3])));
        let monitors = self
            .connection
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.monitors)
            .unwrap_or_default();
        let monitors: Vec<Monitor> = monitors
            .into_iter()
            .map(|monitor| {
                let frame = Rect::new(
                    f64::from(monitor.x),
                    f64::from(monitor.y),
                    f64::from(monitor.width),
                    f64::from(monitor.height),
                );
                let id = self
                    .connection
                    .get_atom_name(monitor.name)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
                    .unwrap_or_else(|| monitor.name.to_string());
                Monitor {
                    id,
                    frame,
                    work_area: intersect(frame, work_area.unwrap_or(frame)),
                    scale,
                    primary: monitor.primary,
                }
            })
            .collect();
        if monitors.is_empty() {
            let screen = &self.connection.setup().roots[0];
            let frame = Rect::new(0.0, 0.0, f64::from(screen.width_in_pixels), f64::from(screen.height_in_pixels));
            return DesktopLayout::new(vec![Monitor {
                id: "screen".into(),
                frame,
                work_area: intersect(frame, work_area.unwrap_or(frame)),
                scale,
                primary: true,
            }]);
        }
        DesktopLayout::new(monitors)
    }

    pub(crate) fn identity(&self, window: XWindow) -> (WindowIdentity, AppRef) {
        let (instance, class) = self
            .property(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING)
            .map(|bytes| parse_wm_class(&bytes))
            .unwrap_or_default();
        let gtk_id = self.text(window, self.atoms._GTK_APPLICATION_ID);
        let process_id = self.process_id(window);
        let title = self.title(window);
        app_identity(process_id, &[gtk_id.as_deref(), instance.as_deref(), class.as_deref()], class.as_deref(), &title)
    }
}

pub(crate) fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a.min_x().max(b.min_x());
    let y = a.min_y().max(b.min_y());
    let width = (a.max_x().min(b.max_x()) - x).max(0.0);
    let height = (a.max_y().min(b.max_y()) - y).max(0.0);
    if width == 0.0 || height == 0.0 { a } else { Rect::new(x, y, width, height) }
}

/// The short command name of a process.
pub(crate) fn command_name(process_id: u32) -> Option<String> {
    (process_id != 0)
        .then(|| std::fs::read_to_string(format!("/proc/{process_id}/comm")).ok())
        .flatten()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// The desktop file a launcher recorded in the process environment (`GIO_LAUNCHED_DESKTOP_FILE`).
fn launched_desktop_file(process_id: u32) -> Option<String> {
    let environment = std::fs::read(format!("/proc/{process_id}/environ")).ok()?;
    environment.split(|&byte| byte == 0).find_map(|entry| {
        let entry = std::str::from_utf8(entry).ok()?;
        let path = entry.strip_prefix("GIO_LAUNCHED_DESKTOP_FILE=")?;
        Some(path.rsplit('/').next()?.to_owned())
    })
}

struct DesktopFiles {
    loaded: Instant,
    files: Vec<(String, String)>,
}

static DESKTOP_FILES: Mutex<Option<DesktopFiles>> = Mutex::new(None);

fn application_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(system.split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from))
        .map(|dir| dir.join("applications"))
        .collect()
}

fn scan(dir: &std::path::Path, prefix: &str, files: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            scan(&path, &format!("{prefix}{name}-"), files);
        } else if name.ends_with(".desktop") {
            let id = format!("{prefix}{name}");
            if !files.iter().any(|(known, _)| *known == id)
                && let Ok(contents) = std::fs::read_to_string(&path)
            {
                files.push((id, contents));
            }
        }
    }
}

/// The installed desktop file with this ID, from the first data directory that has it.
pub(crate) fn desktop_file_path(id: &str) -> Option<PathBuf> {
    application_dirs().into_iter().map(|dir| dir.join(id)).find(|path| path.is_file())
}

/// Installed desktop files as `(desktop file ID, contents)`, rescanned at most every 30 seconds.
fn with_desktop_files<T>(read: impl FnOnce(&[(String, String)]) -> T) -> T {
    let mut cache = DESKTOP_FILES.lock().unwrap_or_else(|poison| poison.into_inner());
    if cache.as_ref().is_none_or(|cache| cache.loaded.elapsed() > Duration::from_secs(30)) {
        let mut files = Vec::new();
        for dir in application_dirs() {
            scan(&dir, "", &mut files);
        }
        *cache = Some(DesktopFiles { loaded: Instant::now(), files });
    }
    read(cache.as_ref().map(|cache| cache.files.as_slice()).unwrap_or_default())
}

/// The identity and app of a Linux window from whatever its toolkit and launcher tell:
/// the IDs it advertises, its `WM_CLASS` class and its process.
fn icon_bases() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    data_home
        .into_iter()
        .map(|dir| dir.join("icons"))
        .chain(home.map(|home| home.join(".icons")))
        .chain(system.split(':').filter(|dir| !dir.is_empty()).map(|dir| PathBuf::from(dir).join("icons")))
        .collect()
}

fn read_icon(path: &std::path::Path) -> Option<AppIcon> {
    let media_type = match path.extension()?.to_str()? {
        "png" => "image/png",
        "svg" => "image/svg+xml",
        _ => return None,
    };
    std::fs::read(path).ok().map(|bytes| AppIcon { bytes, media_type })
}

pub(crate) fn app_icon(id: &str) -> Option<AppIcon> {
    let id = if id.ends_with(".desktop") { id.to_owned() } else { format!("{id}.desktop") };
    let name = with_desktop_files(|files| {
        files
            .iter()
            .find(|(known, _)| *known == id)
            .and_then(|(_, contents)| desktop_entry_value(contents, "Icon"))
            .map(str::to_owned)
    })?;
    let path = std::path::Path::new(&name);
    if path.is_absolute() {
        return read_icon(path);
    }
    let sizes = ["48x48", "64x64", "32x32", "128x128", "256x256", "scalable"];
    for base in icon_bases() {
        let mut themes = vec![base.join("hicolor")];
        if let Ok(entries) = std::fs::read_dir(&base) {
            themes.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|theme| theme.is_dir() && !theme.ends_with("hicolor")),
            );
        }
        for theme in themes {
            for size in sizes {
                for extension in ["png", "svg"] {
                    if let Some(icon) = read_icon(&theme.join(size).join("apps").join(format!("{name}.{extension}"))) {
                        return Some(icon);
                    }
                }
            }
        }
    }
    ["png", "svg"]
        .iter()
        .find_map(|extension| read_icon(&PathBuf::from(format!("/usr/share/pixmaps/{name}.{extension}"))))
}

pub(crate) fn app_identity(
    process_id: u32,
    hints: &[Option<&str>],
    wm_class: Option<&str>,
    title: &str,
) -> (WindowIdentity, AppRef) {
    let command = command_name(process_id);
    let launched = (process_id != 0).then(|| launched_desktop_file(process_id)).flatten();
    let hint_ids: Vec<&str> = hints.iter().flatten().copied().chain(command.as_deref()).collect();
    let (desktop_id, desktop_name) = with_desktop_files(|files| {
        let id = launched.clone().or_else(|| {
            linux_desktop_id(&hint_ids, wm_class, files.iter().map(|(id, contents)| (id.as_str(), contents.as_str())))
        });
        let name = id.as_ref().and_then(|id| {
            files
                .iter()
                .find(|(known, _)| known == id)
                .and_then(|(_, contents)| desktop_entry_value(contents, "Name"))
                .map(str::to_owned)
        });
        (id, name)
    });
    let ids: Vec<&str> = desktop_id.as_deref().into_iter().chain(hint_ids.iter().copied()).collect();
    let identity = WindowIdentity::with_ids(ids.iter().copied(), title, process_id);
    let id = identity.app_ids.first().cloned().unwrap_or_default();
    let name = desktop_name.or_else(|| wm_class.map(str::to_owned)).unwrap_or_else(|| id.clone());
    (identity, AppRef { id, name, process_id })
}
