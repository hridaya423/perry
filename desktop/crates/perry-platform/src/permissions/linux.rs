use std::env;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::zvariant::OwnedValue;

use super::{
    Desktop, LinuxPermissions, PermissionProbe, PermissionStatus, PlatformPermissions, PortalSupport, SessionType,
};

const CALL_TIMEOUT: Duration = Duration::from_secs(5);

fn session_bus() -> Option<Connection> {
    zbus::blocking::connection::Builder::session().ok()?.method_timeout(CALL_TIMEOUT).build().ok()
}

fn accessibility_bus(session: &Connection) -> (bool, bool) {
    let address = session
        .call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &())
        .and_then(|reply| reply.body().deserialize::<String>());
    let running = address
        .ok()
        .and_then(|address| zbus::blocking::connection::Builder::address(address.as_str()).ok()?.build().ok())
        .is_some();
    let enabled = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.a11y.Status", "IsEnabled"),
        )
        .and_then(|reply| reply.body().deserialize::<OwnedValue>())
        .ok()
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false);
    (running, enabled)
}

fn portal(session: &Connection) -> PortalSupport {
    session
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.DBus.Introspectable"),
            "Introspect",
            &(),
        )
        .and_then(|reply| reply.body().deserialize::<String>())
        .map(|xml| PortalSupport::from_introspection(&xml))
        .unwrap_or_default()
}

fn runtime_dir() -> Option<PathBuf> {
    env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
}

fn answers(socket: Option<PathBuf>) -> bool {
    socket.is_some_and(|path| UnixStream::connect(path).is_ok())
}

fn pipewire_socket() -> Option<PathBuf> {
    let remote = env::var("PIPEWIRE_REMOTE").unwrap_or_else(|_| "pipewire-0".to_owned());
    let remote = PathBuf::from(remote);
    if remote.is_absolute() {
        return Some(remote);
    }
    Some(env::var_os("PIPEWIRE_RUNTIME_DIR").map(PathBuf::from).or_else(runtime_dir)?.join(remote))
}

fn pulse_socket() -> Option<PathBuf> {
    match env::var("PULSE_SERVER") {
        Ok(server) => server.split_whitespace().find_map(|entry| entry.strip_prefix("unix:")).map(PathBuf::from),
        Err(_) => Some(runtime_dir()?.join("pulse").join("native")),
    }
}

fn env_value(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

/// Permissions on Linux, read from the session: X11 or Wayland, the desktop,
/// the AT-SPI accessibility bus, the xdg-desktop-portal interfaces, and
/// whether PipeWire or PulseAudio runs. Each call reads the session afresh.
#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxPermissionProbe;

impl LinuxPermissionProbe {
    pub fn details(&self) -> LinuxPermissions {
        let session_type = SessionType::detect(
            env_value("XDG_SESSION_TYPE").as_deref(),
            env_value("WAYLAND_DISPLAY").is_some(),
            env_value("DISPLAY").is_some(),
        );
        let desktop =
            Desktop::detect(env_value("XDG_CURRENT_DESKTOP").as_deref(), env_value("DESKTOP_SESSION").as_deref());
        let session = session_bus();
        let (accessibility_bus_running, accessibility_enabled) =
            session.as_ref().map(accessibility_bus).unwrap_or((false, false));
        LinuxPermissions {
            session_type,
            desktop,
            accessibility_bus_running,
            accessibility_enabled,
            portal: session.as_ref().map(portal).unwrap_or_default(),
            pipewire_running: answers(pipewire_socket()),
            pulse_audio_running: answers(pulse_socket()),
        }
    }
}

impl PermissionProbe for LinuxPermissionProbe {
    fn check_accessibility(&self) -> bool {
        self.details().accessibility()
    }

    fn check_screen_recording(&self) -> PermissionStatus {
        self.details().screen_recording()
    }

    fn check_input_monitoring(&self) -> bool {
        self.details().input_monitoring()
    }

    fn check_microphone(&self) -> PermissionStatus {
        self.details().microphone()
    }

    fn request_microphone(&self) -> bool {
        self.check_microphone().is_usable()
    }

    fn platform(&self) -> PlatformPermissions {
        PlatformPermissions::Linux(self.details())
    }
}
