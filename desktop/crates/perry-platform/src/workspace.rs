//! Running apps and their windows, in place of `NSWorkspace` and
//! `CGWindowListCopyWindowInfo`.

use std::sync::Arc;

use crate::geometry::{Point, Rect};
use crate::service::{ServiceError, ServiceResult};

#[cfg(target_os = "linux")]
pub(crate) mod linux;
pub mod rules;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(target_os = "linux")]
pub(crate) mod x11;

#[cfg(target_os = "linux")]
pub use linux::SystemWorkspace;
#[cfg(windows)]
pub use windows::SystemWorkspace;

/// An app's icon file: its bytes and media type (`image/png` or `image/svg+xml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIcon {
    pub bytes: Vec<u8>,
    pub media_type: &'static str,
}

/// The icon of the app whose id is `id`: on Linux, the `Icon` of its desktop file looked up in
/// the XDG icon themes and pixmaps. `None` on Windows and when nothing is found.
#[cfg(target_os = "linux")]
pub fn app_icon(id: &str) -> Option<AppIcon> {
    x11::app_icon(id)
}

/// The icon of the app whose id is `id`; none is looked up off Linux.
#[cfg(not(target_os = "linux"))]
pub fn app_icon(_id: &str) -> Option<AppIcon> {
    None
}

/// Gives keyboard focus to this process's topmost window titled `title`, as a
/// click would: directly for an unmanaged window, else through the window
/// manager, which refuses an app's own focus request while another app is in
/// front. Wayland has no such request.
#[cfg(target_os = "linux")]
pub fn focus_own_window(title: &str) -> ServiceResult<()> {
    linux::focus_own_window(title)
}

/// Takes this process's unmapped X11 windows titled `title` out of the window
/// manager's hands (override-redirect), so no window manager frame covers them
/// and their input shape alone decides which clicks they take. Waits up to
/// 3 s for such a window: GTK creates it on the first show, and hiding it
/// again hands it back from the window manager. Wayland has no such windows.
#[cfg(target_os = "linux")]
pub fn unmanage_own_window(title: &str) -> ServiceResult<()> {
    linux::unmanage_own_window(title)
}

/// Gives keyboard focus to this process's window `handle` (an `HWND`), past
/// the foreground lock that refuses `SetForegroundWindow` from a background app.
#[cfg(windows)]
pub fn focus_own_window(handle: isize) -> ServiceResult<()> {
    windows::focus_own_window(handle)
}

/// An app. `id` is the macOS bundle ID, a Windows executable name or
/// AppUserModelID, or a Linux desktop file ID, as `perry_guide::app_identity` keys apps.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AppRef {
    pub id: String,
    pub name: String,
    pub process_id: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub id: u64,
    pub app: AppRef,
    pub title: String,
    pub frame: Rect,
    /// Front to back: 0 is frontmost.
    pub z: i64,
    pub is_on_screen: bool,
}

pub trait Workspace: Send + Sync {
    fn frontmost(&self) -> Option<AppRef>;
    fn running_apps(&self) -> Vec<AppRef>;
    fn windows(&self) -> Vec<Window>;
    fn window_at(&self, point: Point) -> Option<Window>;
    fn activate(&self, app: &AppRef) -> ServiceResult<()>;
    /// Opens `url` in the running `app` and brings it forward, as
    /// `NSWorkspace.open(_:withApplicationAt:configuration:)` with `activates`
    /// does (`App/Browser/BrowserTools.swift:285`). Only http and https
    /// URLs, and [`BROWSER_INSPECT_URL`] in a Chromium-family browser
    /// ([`check_url_for`]).
    fn open_url_in(&self, app: &AppRef, url: &str) -> ServiceResult<()>;
    /// This process, so callers can skip reactivating Perry itself.
    fn current_process_id(&self) -> u32;
}

/// The one non-web URL `open_url_in` opens: Chromium's remote debugging page,
/// which `browser.connect` opens (`App/Browser/BrowserTools.swift:257`).
pub const BROWSER_INSPECT_URL: &str = "chrome://inspect/#remote-debugging";

/// The Chromium-family browsers by app id: Windows executable names and Linux
/// desktop file IDs, as perry-engine's DevTools profile tables list them.
const CHROMIUM_FAMILY: [&str; 12] = [
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "vivaldi.exe",
    "google-chrome.desktop",
    "google-chrome-beta.desktop",
    "google-chrome-unstable.desktop",
    "chromium.desktop",
    "chromium-browser.desktop",
    "microsoft-edge.desktop",
    "brave-browser.desktop",
    "vivaldi-stable.desktop",
];

/// What `open_url_in` accepts: a web URL in any app, or exactly
/// [`BROWSER_INSPECT_URL`] in a Chromium-family browser.
pub fn check_url_for(app: &AppRef, url: &str) -> ServiceResult<()> {
    if url != BROWSER_INSPECT_URL {
        return check_web_url(url);
    }
    if CHROMIUM_FAMILY.iter().any(|id| id.eq_ignore_ascii_case(&app.id)) {
        Ok(())
    } else {
        Err(ServiceError::Denied(format!("{} is not a Chromium-family browser", app.name)))
    }
}

/// Refuses anything but an http or https URL, by the URL opener's rules.
pub fn check_web_url(url: &str) -> ServiceResult<()> {
    crate::url_opener::check_openable(url)?;
    let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
    if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
        Ok(())
    } else {
        Err(ServiceError::Denied(format!("Perry opens only web links in an app, not {url:?}")))
    }
}

/// Every name a window and its app are known by, as `perry_core::protected_apps`
/// defines an app identifier per system: on Windows the executable file name and
/// the window class; on Linux the desktop file ID, both `WM_CLASS` strings, the
/// Wayland `app_id` and the AT-SPI application name, whichever are known.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WindowIdentity {
    pub app_ids: Vec<String>,
    pub title: String,
    pub process_id: u32,
    /// The system would not say which program owns the window, as when
    /// Windows refuses to name a process's image. Such a window is refused.
    pub unidentified: bool,
}

impl WindowIdentity {
    fn push(&mut self, id: &str) {
        let id = id.trim();
        if !id.is_empty() && !self.app_ids.iter().any(|known| known.eq_ignore_ascii_case(id)) {
            self.app_ids.push(id.to_owned());
        }
    }

    pub fn with_ids<'a>(ids: impl IntoIterator<Item = &'a str>, title: &str, process_id: u32) -> Self {
        let mut identity = Self { app_ids: Vec::new(), title: title.to_owned(), process_id, unidentified: false };
        for id in ids {
            identity.push(id);
        }
        identity
    }
}

/// Answers whether Perry must not read or type into a window. The product
/// check is `perry_core::protected_apps::protected_check`, which the app's
/// composition root passes to every reader, capture and insertion service.
pub type ProtectedCheck = Arc<dyn Fn(&WindowIdentity) -> bool + Send + Sync>;

/// The refusal every reader in perry-platform returns for a protected window,
/// or for one whose owner cannot be told.
pub fn guard(identity: &WindowIdentity, protected: &ProtectedCheck) -> ServiceResult<()> {
    if identity.unidentified || protected(identity) {
        return Err(ServiceError::Denied("this window belongs to a protected app".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_open_in_an_app() {
        for url in ["https://example.com/", "HTTP://localhost:9222/json"] {
            assert_eq!(check_web_url(url), Ok(()), "{url}");
        }
        for url in ["mailto:a@example.com", "file:///etc/passwd", "chrome://inspect", "-foo", "https://a b", ""] {
            assert!(matches!(check_web_url(url), Err(ServiceError::Denied(_))), "{url}");
        }
    }

    #[test]
    fn only_the_inspect_page_opens_and_only_in_a_chromium_browser() {
        let app = |id: &str| AppRef { id: id.into(), name: id.into(), process_id: 1 };
        for browser in ["chrome.exe", "MSEdge.exe", "google-chrome.desktop", "brave-browser.desktop"] {
            assert_eq!(check_url_for(&app(browser), BROWSER_INSPECT_URL), Ok(()), "{browser}");
            assert_eq!(check_url_for(&app(browser), "https://example.com/"), Ok(()), "{browser}");
            for url in [
                "chrome://inspect/#devices",
                "chrome://inspect",
                "chrome://settings",
                "edge://inspect/#remote-debugging",
            ] {
                assert!(matches!(check_url_for(&app(browser), url), Err(ServiceError::Denied(_))), "{browser} {url}");
            }
        }
        for other in ["firefox.exe", "firefox.desktop", "notepad.exe"] {
            assert!(matches!(check_url_for(&app(other), BROWSER_INSPECT_URL), Err(ServiceError::Denied(_))), "{other}");
        }
    }
}
