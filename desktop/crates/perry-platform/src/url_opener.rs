//! Opening links and system settings, in place of `NSWorkspace.open`.

use crate::service::{ServiceError, ServiceResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTarget {
    Microphone,
    ScreenCapture,
    Accessibility,
    InputMonitoring,
    Notifications,
}

pub trait UrlOpener: Send + Sync {
    fn open(&self, url: &str) -> ServiceResult<()>;
    fn open_settings(&self, target: SettingsTarget) -> ServiceResult<()>;
}

/// The schemes `open` hands to the system. Anything else (`file:`, a bare path, a custom
/// scheme) could start a program, so it is refused.
pub const OPENABLE_SCHEMES: [&str; 3] = ["https", "http", "mailto"];

/// Refuses a URL whose scheme is not one of `OPENABLE_SCHEMES`, or that holds whitespace or
/// control characters.
pub fn check_openable(url: &str) -> ServiceResult<()> {
    let refused = || ServiceError::Denied(format!("Perry opens only web and mail links, not {url:?}"));
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(refused());
    }
    let (scheme, rest) = url.split_once(':').ok_or_else(refused)?;
    if rest.is_empty() || !OPENABLE_SCHEMES.iter().any(|allowed| allowed.eq_ignore_ascii_case(scheme)) {
        return Err(refused());
    }
    Ok(())
}

/// Linux desktops whose settings app `open_settings` knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    Gnome,
    Kde,
    Other,
}

impl Desktop {
    /// From `XDG_CURRENT_DESKTOP`, a colon-separated list such as `ubuntu:GNOME`.
    pub fn from_current_desktop(value: &str) -> Self {
        let names: Vec<String> = value.split(':').map(str::to_ascii_lowercase).collect();
        if names.iter().any(|name| name == "gnome" || name == "unity") {
            Self::Gnome
        } else if names.iter().any(|name| name == "kde") {
            Self::Kde
        } else {
            Self::Other
        }
    }
}

/// The `ms-settings:` page for `target`, or `None` where Windows asks no permission for it.
pub fn windows_settings_uri(target: SettingsTarget) -> Option<&'static str> {
    match target {
        SettingsTarget::Microphone => Some("ms-settings:privacy-microphone"),
        SettingsTarget::ScreenCapture => Some("ms-settings:privacy-graphicsCaptureProgrammatic"),
        SettingsTarget::Notifications => Some("ms-settings:notifications"),
        SettingsTarget::Accessibility | SettingsTarget::InputMonitoring => None,
    }
}

/// The settings command for `target` on `desktop`, or `None` where that desktop has no such page.
pub fn linux_settings_command(target: SettingsTarget, desktop: Desktop) -> Option<&'static [&'static str]> {
    match (desktop, target) {
        (Desktop::Gnome, SettingsTarget::Microphone) => Some(&["gnome-control-center", "privacy", "microphone"]),
        (Desktop::Gnome, SettingsTarget::ScreenCapture) => Some(&["gnome-control-center", "privacy", "screen"]),
        (Desktop::Gnome, SettingsTarget::Notifications) => Some(&["gnome-control-center", "notifications"]),
        (Desktop::Gnome, SettingsTarget::Accessibility) => Some(&["gnome-control-center", "universal-access"]),
        (Desktop::Kde, SettingsTarget::Notifications) => Some(&["systemsettings", "kcm_notifications"]),
        (Desktop::Kde, SettingsTarget::Accessibility) => Some(&["systemsettings", "kcm_access"]),
        _ => None,
    }
}

fn no_page(target: SettingsTarget) -> ServiceError {
    ServiceError::NotAvailable(format!("this system has no settings page for {target:?}"))
}

/// Windows: `ShellExecuteW`, and `ms-settings:` pages. Linux: the desktop portal's `OpenURI`,
/// else `xdg-open`; settings through GNOME's or KDE's settings app. The browser or settings app
/// it starts belongs to the person, not to Perry, so it is started detached rather than through
/// the process-tree launcher, which would end it with Perry.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemUrlOpener;

impl UrlOpener for SystemUrlOpener {
    fn open(&self, url: &str) -> ServiceResult<()> {
        check_openable(url)?;
        imp::open(url)
    }

    fn open_settings(&self, target: SettingsTarget) -> ServiceResult<()> {
        imp::open_settings(target)
    }
}

#[cfg(windows)]
mod imp {
    use ::windows::Win32::UI::Shell::ShellExecuteW;
    use ::windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use ::windows::core::{HSTRING, w};

    use super::*;

    fn shell_open(target: &str) -> ServiceResult<()> {
        let target = HSTRING::from(target);
        // SAFETY: every string is NUL-terminated and lives across the call; no window handle is passed.
        let result = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
        if result.0 as isize > 32 {
            Ok(())
        } else {
            Err(ServiceError::Failed(format!("ShellExecuteW failed with {}", result.0 as isize)))
        }
    }

    pub fn open(url: &str) -> ServiceResult<()> {
        shell_open(url)
    }

    pub fn open_settings(target: SettingsTarget) -> ServiceResult<()> {
        shell_open(windows_settings_uri(target).ok_or_else(|| no_page(target))?)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::collections::HashMap;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    use zbus::blocking::Connection;
    use zbus::zvariant::{OwnedObjectPath, Value};

    use super::*;
    use crate::session_monitor::linux::dbus_error;

    fn detached(program: &str, arguments: &[&str]) -> ServiceResult<()> {
        let mut child = Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| ServiceError::NotAvailable(format!("{program}: {error}")))?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    fn portal(url: &str) -> ServiceResult<()> {
        let bus = Connection::session().map_err(dbus_error)?;
        let options: HashMap<&str, Value<'_>> = HashMap::new();
        let reply = bus
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.OpenURI"),
                "OpenURI",
                &("", url, options),
            )
            .map_err(dbus_error)?;
        reply.body().deserialize::<OwnedObjectPath>().map_err(dbus_error)?;
        Ok(())
    }

    fn has_handler(url: &str) -> bool {
        let scheme = url.split(':').next().unwrap_or_default();
        std::env::var_os("BROWSER").is_some_and(|browser| !browser.is_empty())
            || Command::new("xdg-mime")
                .args(["query", "default", &format!("x-scheme-handler/{scheme}")])
                .stderr(Stdio::null())
                .output()
                .map_or(true, |output| !output.status.success() || !output.stdout.trim_ascii().is_empty())
    }

    pub fn open(url: &str) -> ServiceResult<()> {
        if !has_handler(url) {
            return Err(ServiceError::NotAvailable("No browser is set up to open links.".into()));
        }
        match portal(url) {
            Err(ServiceError::NotAvailable(_)) => detached("xdg-open", &[url]),
            other => other,
        }
    }

    pub fn open_settings(target: SettingsTarget) -> ServiceResult<()> {
        let desktop = Desktop::from_current_desktop(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default());
        let command = linux_settings_command(target, desktop).ok_or_else(|| no_page(target))?;
        detached(command[0], &command[1..])
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;

    pub fn open(_url: &str) -> ServiceResult<()> {
        Err(ServiceError::NotAvailable("no URL opener on this system".into()))
    }

    pub fn open_settings(target: SettingsTarget) -> ServiceResult<()> {
        Err(no_page(target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_links_may_be_opened() {
        for url in ["https://perry.dev/whats-new", "HTTP://localhost:8080/", "mailto:hello@example.com"] {
            check_openable(url).unwrap();
        }
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            "/usr/bin/xterm",
            "ms-settings:privacy-microphone",
            "javascript:alert(1)",
            "dev.perry.perry://open",
            "https:",
            "https://example.com/a b",
            "https://example.com/\n",
            "",
        ] {
            assert!(matches!(check_openable(url), Err(ServiceError::Denied(_))), "{url}");
        }
        assert!(matches!(SystemUrlOpener.open("file:///etc/passwd"), Err(ServiceError::Denied(_))));
    }

    #[test]
    fn settings_pages_are_known_per_system() {
        assert_eq!(windows_settings_uri(SettingsTarget::Microphone), Some("ms-settings:privacy-microphone"));
        assert_eq!(
            windows_settings_uri(SettingsTarget::ScreenCapture),
            Some("ms-settings:privacy-graphicsCaptureProgrammatic")
        );
        assert_eq!(windows_settings_uri(SettingsTarget::Accessibility), None);
        assert_eq!(windows_settings_uri(SettingsTarget::InputMonitoring), None);
        assert_eq!(Desktop::from_current_desktop("ubuntu:GNOME"), Desktop::Gnome);
        assert_eq!(Desktop::from_current_desktop("KDE"), Desktop::Kde);
        assert_eq!(Desktop::from_current_desktop("XFCE"), Desktop::Other);
        assert_eq!(
            linux_settings_command(SettingsTarget::Notifications, Desktop::Gnome),
            Some(["gnome-control-center", "notifications"].as_slice())
        );
        assert_eq!(
            linux_settings_command(SettingsTarget::Notifications, Desktop::Kde),
            Some(["systemsettings", "kcm_notifications"].as_slice())
        );
        assert_eq!(linux_settings_command(SettingsTarget::Microphone, Desktop::Kde), None);
        assert_eq!(linux_settings_command(SettingsTarget::InputMonitoring, Desktop::Gnome), None);
        assert_eq!(linux_settings_command(SettingsTarget::Microphone, Desktop::Other), None);
    }
}
