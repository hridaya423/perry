#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
pub use linux::LinuxPermissionProbe;
#[cfg(windows)]
pub use windows::WindowsPermissionProbe;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionStatus {
    Granted,
    Denied,
    NotDetermined,
}

impl PermissionStatus {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Denied => "denied",
            Self::NotDetermined => "notDetermined",
        }
    }

    pub fn is_usable(self) -> bool {
        self == Self::Granted
    }
}

/// The settings behind one Windows privacy switch, as `ConsentStore` stores
/// them: `"Allow"`, `"Deny"`, or absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConsentSettings<'a> {
    /// `HKLM\...\ConsentStore\<capability>\Value`: the device-wide switch.
    pub device: Option<&'a str>,
    /// `HKCU\...\ConsentStore\<capability>\Value`: "Let apps access ...".
    pub user: Option<&'a str>,
    /// `HKCU\...\ConsentStore\<capability>\NonPackaged\Value`: "Let desktop apps access ...".
    pub desktop_apps: Option<&'a str>,
    /// `HKLM\SOFTWARE\Policies\Microsoft\Windows\AppPrivacy\LetAppsAccess<capability>`:
    /// 0 user in control, 1 force allow, 2 force deny.
    pub policy: Option<u32>,
}

impl ConsentSettings<'_> {
    /// What a desktop app such as Perry gets. Windows grants desktop apps
    /// access unless a switch says `Deny`; it never prompts them, so this is
    /// never `NotDetermined`.
    pub fn status(&self) -> PermissionStatus {
        match self.policy {
            Some(1) => return PermissionStatus::Granted,
            Some(2) => return PermissionStatus::Denied,
            _ => {}
        }
        let denied = [self.device, self.user, self.desktop_apps]
            .into_iter()
            .flatten()
            .any(|value| value.trim().eq_ignore_ascii_case("deny"));
        if denied { PermissionStatus::Denied } else { PermissionStatus::Granted }
    }
}

/// Windows facts that decide whether Perry can hear, see and drive the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsPermissions {
    pub microphone: PermissionStatus,
    /// Windows.Graphics.Capture is supported and the screen capture privacy
    /// switches allow it.
    pub screen_capture: PermissionStatus,
    pub process_elevated: bool,
    /// `None` when there is no foreground window or its process cannot be opened.
    pub foreground_window_elevated: Option<bool>,
}

impl WindowsPermissions {
    /// Windows' user interface privilege isolation drops input that a
    /// non-elevated process sends to an elevated window.
    pub fn can_send_input_to_foreground(&self) -> bool {
        self.process_elevated || self.foreground_window_elevated != Some(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionType {
    X11,
    Wayland,
    Tty,
    Unknown,
}

impl SessionType {
    /// From `XDG_SESSION_TYPE`, falling back to whether `WAYLAND_DISPLAY` or
    /// `DISPLAY` is set.
    pub fn detect(xdg_session_type: Option<&str>, wayland_display: bool, x11_display: bool) -> Self {
        match xdg_session_type.map(|value| value.trim().to_ascii_lowercase()).as_deref() {
            Some("wayland") => Self::Wayland,
            Some("x11") => Self::X11,
            Some("tty") => Self::Tty,
            _ if wayland_display => Self::Wayland,
            _ if x11_display => Self::X11,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Desktop {
    Gnome,
    Kde,
    Other,
    Unknown,
}

impl Desktop {
    /// From `XDG_CURRENT_DESKTOP`, a colon-separated list such as
    /// `ubuntu:GNOME`, falling back to `DESKTOP_SESSION`.
    pub fn detect(xdg_current_desktop: Option<&str>, desktop_session: Option<&str>) -> Self {
        let names = xdg_current_desktop.filter(|value| !value.trim().is_empty()).or(desktop_session);
        let Some(names) = names.filter(|value| !value.trim().is_empty()) else { return Self::Unknown };
        let names: Vec<String> = names.split(':').map(|name| name.trim().to_ascii_lowercase()).collect();
        if names.iter().any(|name| name == "kde" || name == "plasma" || name.starts_with("plasma")) {
            Self::Kde
        } else if names.iter().any(|name| name == "gnome" || name.starts_with("gnome-")) {
            Self::Gnome
        } else {
            Self::Other
        }
    }
}

/// Which xdg-desktop-portal interfaces the session offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PortalSupport {
    pub screen_cast: bool,
    pub remote_desktop: bool,
    pub global_shortcuts: bool,
}

impl PortalSupport {
    /// From the introspection XML of `/org/freedesktop/portal/desktop`.
    pub fn from_introspection(xml: &str) -> Self {
        let offers = |interface: &str| xml.contains(&format!("<interface name=\"{interface}\""));
        Self {
            screen_cast: offers("org.freedesktop.portal.ScreenCast"),
            remote_desktop: offers("org.freedesktop.portal.RemoteDesktop"),
            global_shortcuts: offers("org.freedesktop.portal.GlobalShortcuts"),
        }
    }
}

/// Linux facts that decide whether Perry can hear, see and drive the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinuxPermissions {
    pub session_type: SessionType,
    pub desktop: Desktop,
    /// The AT-SPI bus answers on the address `org.a11y.Bus` gives.
    pub accessibility_bus_running: bool,
    /// `org.a11y.Status.IsEnabled`: toolkits expose their trees only when set.
    pub accessibility_enabled: bool,
    pub portal: PortalSupport,
    pub pipewire_running: bool,
    /// A PulseAudio server, or PipeWire's PulseAudio socket, answers.
    pub pulse_audio_running: bool,
}

impl LinuxPermissions {
    pub fn accessibility(&self) -> bool {
        self.accessibility_bus_running && self.accessibility_enabled
    }

    /// X11 lets any client read the screen. Wayland needs the ScreenCast
    /// portal, which asks the user in a dialog, so it is `NotDetermined`.
    pub fn screen_recording(&self) -> PermissionStatus {
        match self.session_type {
            SessionType::X11 => PermissionStatus::Granted,
            SessionType::Wayland if self.portal.screen_cast => PermissionStatus::NotDetermined,
            _ => PermissionStatus::Denied,
        }
    }

    /// Whether Perry can see the hold-to-talk chord outside its own windows:
    /// always on X11, and through the GlobalShortcuts portal on Wayland.
    pub fn input_monitoring(&self) -> bool {
        match self.session_type {
            SessionType::X11 => true,
            SessionType::Wayland => self.portal.global_shortcuts,
            _ => false,
        }
    }

    /// Desktop Linux has no microphone permission outside a sandbox; the
    /// microphone works when an audio server runs.
    pub fn microphone(&self) -> PermissionStatus {
        if self.pipewire_running || self.pulse_audio_running {
            PermissionStatus::Granted
        } else {
            PermissionStatus::Denied
        }
    }
}

/// System-specific detail behind the five portable answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlatformPermissions {
    #[default]
    Unknown,
    Windows(WindowsPermissions),
    Linux(LinuxPermissions),
}

/// The operating-system permissions Perry needs to see and drive the screen.
pub trait PermissionProbe: Send + Sync {
    fn check_accessibility(&self) -> bool;
    fn check_screen_recording(&self) -> PermissionStatus;
    fn check_input_monitoring(&self) -> bool;
    fn check_microphone(&self) -> PermissionStatus;
    fn request_microphone(&self) -> bool;
    /// Facts the five answers above flatten, such as elevation on Windows or
    /// the Wayland portals on Linux.
    fn platform(&self) -> PlatformPermissions;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_denies_on_any_deny_and_follows_policy() {
        assert_eq!(ConsentSettings::default().status(), PermissionStatus::Granted);
        let allowed =
            ConsentSettings { device: Some("Allow"), user: Some("Allow"), desktop_apps: Some("Allow"), policy: None };
        assert_eq!(allowed.status(), PermissionStatus::Granted);
        assert_eq!(ConsentSettings { desktop_apps: Some("Deny"), ..allowed }.status(), PermissionStatus::Denied);
        assert_eq!(ConsentSettings { device: Some("deny"), ..allowed }.status(), PermissionStatus::Denied);
        assert_eq!(
            ConsentSettings { user: Some("Deny"), policy: Some(1), ..allowed }.status(),
            PermissionStatus::Granted
        );
        assert_eq!(ConsentSettings { policy: Some(2), ..allowed }.status(), PermissionStatus::Denied);
        assert_eq!(
            ConsentSettings { policy: Some(0), user: Some("Deny"), ..allowed }.status(),
            PermissionStatus::Denied
        );
    }

    #[test]
    fn elevated_foreground_blocks_input_only_from_a_non_elevated_process() {
        let windows = WindowsPermissions {
            microphone: PermissionStatus::Granted,
            screen_capture: PermissionStatus::Granted,
            process_elevated: false,
            foreground_window_elevated: Some(true),
        };
        assert!(!windows.can_send_input_to_foreground());
        assert!(WindowsPermissions { process_elevated: true, ..windows }.can_send_input_to_foreground());
        assert!(WindowsPermissions { foreground_window_elevated: None, ..windows }.can_send_input_to_foreground());
        assert!(
            WindowsPermissions { foreground_window_elevated: Some(false), ..windows }.can_send_input_to_foreground()
        );
    }

    #[test]
    fn session_type_prefers_xdg_session_type() {
        assert_eq!(SessionType::detect(Some("wayland"), false, true), SessionType::Wayland);
        assert_eq!(SessionType::detect(Some("X11"), true, false), SessionType::X11);
        assert_eq!(SessionType::detect(Some("tty"), false, false), SessionType::Tty);
        assert_eq!(SessionType::detect(None, true, true), SessionType::Wayland);
        assert_eq!(SessionType::detect(Some("unspecified"), false, true), SessionType::X11);
        assert_eq!(SessionType::detect(None, false, false), SessionType::Unknown);
    }

    #[test]
    fn desktop_reads_colon_separated_names() {
        assert_eq!(Desktop::detect(Some("ubuntu:GNOME"), None), Desktop::Gnome);
        assert_eq!(Desktop::detect(Some("GNOME-Classic:GNOME"), None), Desktop::Gnome);
        assert_eq!(Desktop::detect(Some("KDE"), None), Desktop::Kde);
        assert_eq!(Desktop::detect(None, Some("plasmawayland")), Desktop::Kde);
        assert_eq!(Desktop::detect(Some("X-Cinnamon"), Some("gnome")), Desktop::Other);
        assert_eq!(Desktop::detect(Some(""), Some("gnome")), Desktop::Gnome);
        assert_eq!(Desktop::detect(None, None), Desktop::Unknown);
    }

    #[test]
    fn portal_support_reads_interfaces_from_introspection() {
        let xml = r#"<node>
 <interface name="org.freedesktop.portal.ScreenCast"><property name="version" type="u" access="read"/></interface>
 <interface name="org.freedesktop.portal.GlobalShortcuts"></interface>
 <interface name="org.freedesktop.portal.RemoteDesktopX"></interface>
</node>"#;
        assert_eq!(
            PortalSupport::from_introspection(xml),
            PortalSupport { screen_cast: true, remote_desktop: false, global_shortcuts: true }
        );
        assert_eq!(PortalSupport::from_introspection("<node/>"), PortalSupport::default());
    }

    #[test]
    fn linux_answers_follow_session_and_services() {
        let x11 = LinuxPermissions {
            session_type: SessionType::X11,
            desktop: Desktop::Gnome,
            accessibility_bus_running: true,
            accessibility_enabled: true,
            portal: PortalSupport::default(),
            pipewire_running: false,
            pulse_audio_running: false,
        };
        assert!(x11.accessibility());
        assert!(!LinuxPermissions { accessibility_enabled: false, ..x11 }.accessibility());
        assert_eq!(x11.screen_recording(), PermissionStatus::Granted);
        assert!(x11.input_monitoring());
        assert_eq!(x11.microphone(), PermissionStatus::Denied);
        assert_eq!(LinuxPermissions { pipewire_running: true, ..x11 }.microphone(), PermissionStatus::Granted);

        let wayland = LinuxPermissions { session_type: SessionType::Wayland, ..x11 };
        assert_eq!(wayland.screen_recording(), PermissionStatus::Denied);
        assert!(!wayland.input_monitoring());
        let portal = PortalSupport { screen_cast: true, remote_desktop: true, global_shortcuts: true };
        let wayland = LinuxPermissions { portal, ..wayland };
        assert_eq!(wayland.screen_recording(), PermissionStatus::NotDetermined);
        assert!(wayland.input_monitoring());
        assert_eq!(
            LinuxPermissions { session_type: SessionType::Tty, ..wayland }.screen_recording(),
            PermissionStatus::Denied
        );
    }
}
