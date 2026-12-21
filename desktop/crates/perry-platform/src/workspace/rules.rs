//! The pure decisions behind each system's workspace: which windows count as app
//! windows and what an app is called. Kept apart so both systems test them.

/// Window classes of the Windows shell itself (desktop, task bars), never an app window.
pub const WINDOWS_SHELL_CLASSES: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

/// The process that draws packaged apps' frames; the app's own process owns a `CoreWindow` child.
pub const WINDOWS_FRAME_HOST: &str = "ApplicationFrameHost.exe";

const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_APPWINDOW: u32 = 0x0004_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

/// Whether a top-level Windows window is one a person sees as an app window:
/// visible, not cloaked (other virtual desktops, suspended packaged apps), not a
/// tool or non-activating window unless it asks for the task bar, not the shell,
/// and not empty.
pub fn windows_listable(visible: bool, cloaked: bool, ex_style: u32, class: &str, width: f64, height: f64) -> bool {
    let tool = ex_style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0 && ex_style & WS_EX_APPWINDOW == 0;
    visible && !cloaked && !tool && width > 0.0 && height > 0.0 && !WINDOWS_SHELL_CLASSES.contains(&class)
}

/// The file name of an executable path, as `perry_core::protected_apps` keys Windows apps.
pub fn executable_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// An app's display name: the version resource's `FileDescription`, else the file name without `.exe`.
pub fn windows_app_name(description: Option<&str>, executable: &str) -> String {
    match description.map(str::trim).filter(|description| !description.is_empty()) {
        Some(description) => description.to_owned(),
        None => {
            let name = executable_name(executable);
            let stem = match name.len().checked_sub(4) {
                Some(cut) if name[cut..].eq_ignore_ascii_case(".exe") => &name[..cut],
                _ => name,
            };
            stem.to_owned()
        }
    }
}

/// `WM_CLASS` is two NUL-terminated strings: the instance name, then the class name.
pub fn parse_wm_class(bytes: &[u8]) -> (Option<String>, Option<String>) {
    let mut parts = bytes.split(|&byte| byte == 0).map(|part| String::from_utf8_lossy(part).trim().to_owned());
    let instance = parts.next().filter(|part| !part.is_empty());
    let class = parts.next().filter(|part| !part.is_empty());
    (instance, class)
}

/// The value of `key` in a desktop file's `[Desktop Entry]` group.
pub fn desktop_entry_value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    let mut in_entry = false;
    for line in contents.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim());
        }
    }
    None
}

/// The desktop file ID of an X11 or Wayland window, given the IDs its toolkit
/// advertises and the desktop files installed (`(file id, contents)`): a file
/// named after the GTK application ID, the Wayland `app_id` or the `WM_CLASS`
/// strings, else a file whose `StartupWMClass` is the window's class.
pub fn linux_desktop_id<'a>(
    hints: &[&str],
    wm_class: Option<&str>,
    installed: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<String> {
    let installed: Vec<(&str, &str)> = installed.into_iter().collect();
    for hint in hints.iter().filter(|hint| !hint.is_empty()) {
        let wanted = format!("{hint}.desktop");
        if let Some((id, _)) = installed.iter().find(|(id, _)| id.eq_ignore_ascii_case(&wanted)) {
            return Some((*id).to_owned());
        }
    }
    let wm_class = wm_class?;
    installed
        .iter()
        .find(|(_, contents)| {
            desktop_entry_value(contents, "StartupWMClass").is_some_and(|class| class.eq_ignore_ascii_case(wm_class))
        })
        .map(|(id, _)| (*id).to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxSession {
    X11,
    Wayland,
}

/// Which display server Perry talks to: Wayland when the session says so or a
/// Wayland socket is named, else X11 when a display is named.
pub fn linux_session(
    session_type: Option<&str>,
    wayland_display: Option<&str>,
    display: Option<&str>,
) -> Option<LinuxSession> {
    let named = |value: Option<&str>| value.is_some_and(|value| !value.trim().is_empty());
    match session_type.map(str::trim) {
        Some(kind) if kind.eq_ignore_ascii_case("wayland") => Some(LinuxSession::Wayland),
        Some(kind) if kind.eq_ignore_ascii_case("x11") && named(display) => Some(LinuxSession::X11),
        _ if named(wayland_display) => Some(LinuxSession::Wayland),
        _ if named(display) => Some(LinuxSession::X11),
        _ => None,
    }
}

/// A stable 64-bit window ID for an AT-SPI window, which has no numeric ID of its own (FNV-1a).
pub fn atspi_window_id(bus: &str, path: &str) -> u64 {
    bus.bytes()
        .chain([0])
        .chain(path.bytes())
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}
