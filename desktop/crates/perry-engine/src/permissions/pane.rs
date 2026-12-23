//! `PrivacyPane` names and the settings page each one opens on Windows and Linux.

use perry_platform::url_opener::SettingsTarget;

use crate::permissions::grant_monitor::PrivacyPane;

pub fn settings_target(pane: PrivacyPane) -> SettingsTarget {
    match pane {
        PrivacyPane::Accessibility => SettingsTarget::Accessibility,
        PrivacyPane::ScreenRecording => SettingsTarget::ScreenCapture,
        PrivacyPane::InputMonitoring => SettingsTarget::InputMonitoring,
        PrivacyPane::Microphone => SettingsTarget::Microphone,
    }
}

pub fn display_name(pane: PrivacyPane) -> &'static str {
    match pane {
        PrivacyPane::Accessibility => "Accessibility",
        PrivacyPane::ScreenRecording => "Screen capture",
        PrivacyPane::InputMonitoring => "Input Monitoring",
        PrivacyPane::Microphone => "Microphone",
    }
}
