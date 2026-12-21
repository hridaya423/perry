pub mod bridge;
pub mod click_advance;
pub mod controls;
pub mod coordinator;
pub mod cursor;
pub mod drill;
pub mod finalizer;
pub mod ports;
pub mod tree_reader;
pub mod voice_commands;
pub mod worker_session;

/// Where this module deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/ScreenGuideTreeReader.swift:82",
        "The tree reader reads the target window only. The menu bar is not merged in, because Windows and Linux menus live inside the window's own tree.",
    ),
    (
        "App/ScreenGuideTreeReader.swift:42",
        "`await_ui_change` has no change signal from the worker; it sleeps up to 250 ms and reports no change, the trait's default.",
    ),
];
