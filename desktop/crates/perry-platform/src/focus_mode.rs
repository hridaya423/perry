//! Do Not Disturb, in place of `INFocusStatusCenter`.

pub trait FocusMode: Send + Sync {
    fn is_quiet(&self) -> bool;
}

/// Whether the system asks apps to stay quiet. Windows: `SHQueryUserNotificationState` reports
/// busy, a full-screen Direct3D app, presentation mode or quiet time. Linux: the notification
/// server's `Inhibited` property (KDE and others), else GNOME's `show-banners` setting turned
/// off. Windows 11 Do Not Disturb has no public API, so it is not seen.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemFocusMode;

impl FocusMode for SystemFocusMode {
    fn is_quiet(&self) -> bool {
        imp::is_quiet()
    }
}

#[cfg(windows)]
pub(crate) mod imp {
    use ::windows::Win32::UI::Shell::{
        QUERY_USER_NOTIFICATION_STATE, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };

    pub(crate) fn quiet_state(state: QUERY_USER_NOTIFICATION_STATE) -> bool {
        [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME].contains(&state)
    }

    pub fn is_quiet() -> bool {
        // SAFETY: returns the state by value; no memory is shared.
        unsafe { SHQueryUserNotificationState() }.is_ok_and(quiet_state)
    }

    #[cfg(test)]
    mod tests {
        use ::windows::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_NOT_PRESENT};

        use super::*;

        #[test]
        fn busy_full_screen_presentation_and_quiet_time_are_quiet() {
            for state in [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME] {
                assert!(quiet_state(state), "{state:?}");
            }
            for state in [QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_NOT_PRESENT] {
                assert!(!quiet_state(state), "{state:?}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod imp {
    use zbus::blocking::Connection;

    use crate::session_monitor::linux::property;

    pub(crate) fn banners_off(gsettings_output: &str) -> bool {
        gsettings_output.trim() == "false"
    }

    fn notifications_inhibited() -> Option<bool> {
        let bus = Connection::session().ok()?;
        property::<bool>(
            &bus,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "Inhibited",
        )
        .ok()
    }

    fn gnome_banners_off() -> bool {
        std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.notifications", "show-banners"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .is_some_and(|output| banners_off(&String::from_utf8_lossy(&output.stdout)))
    }

    pub fn is_quiet() -> bool {
        notifications_inhibited().unwrap_or(false) || gnome_banners_off()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_banners_set_to_false_is_quiet() {
            assert!(banners_off("false\n"));
            assert!(!banners_off("true\n"));
            assert!(!banners_off(""));
            assert!(!banners_off("No such schema “org.gnome.desktop.notifications”"));
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) mod imp {
    pub fn is_quiet() -> bool {
        false
    }
}
