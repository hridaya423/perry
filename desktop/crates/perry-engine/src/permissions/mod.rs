pub mod grant_monitor;
pub mod guide;
pub mod pane;
pub mod settings_window;

/// Where this module deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/Permissions/GrantMonitor.swift:56",
        "Windows and Linux apply a grant to the running process, so the live reading asks this process only and never reports NeedsRelaunch; no fresh `--check-permission` child is started.",
    ),
    (
        "App/Permissions/SettingsWindowTracker.swift:111",
        "Frames have a top-left origin, so the helper card docks at the settings window's bottom edge by subtracting from its maximum y.",
    ),
    (
        "App/Permissions/PermissionGuideCoordinator.swift:54",
        "Whether Perry can be granted from where it runs is the shell's `can_grant`, since app translocation and mounted volumes are macOS ideas.",
    ),
];
