pub mod controller;
pub mod core;
pub mod features;
pub mod interaction;
pub mod launch_overrides;
pub mod menu;
pub mod notifier;
pub mod sound;
pub mod subsystems;

/// Where this module deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/Browser/BrowserTools.swift:285",
        "Chrome drops chrome:// URLs handed over on a Linux or Windows command line and opens a new tab, so when the remote debugging page has not shown after 1.5 s, browser.connect puts chrome://inspect/#remote-debugging on the clipboard, presses Ctrl+L, Ctrl+V and Return, puts the user's clipboard text back, and waits 5 s more. Chrome's address bar offers no accessible text action to type into. The browser is also activated after the open, as `configuration.activates` does on the Mac, because the opener does not always raise it. The Mac opens it by Apple event.",
    ),
    (
        "App/StatusMenuController.swift:63",
        "The tray menu has no Developer submenu. “Update Perry” checks, downloads and stages the update, then says it installs when Perry restarts, instead of Sparkle's own window.",
    ),
    (
        "App/SoundPlayer.swift:28",
        "Cues play through `Shell::play_cue`; the engine decides only whether to play, from the sounds preference and the platform's quiet state.",
    ),
    (
        "App/AppSubsystems.swift:31",
        "With no system language model, on-device requests go to the bundled local brain (`brain::local::on_device::LocalBrainModel`). It never joins the routing candidates, so the brain never offers a second, Apple-named copy of the local model.",
    ),
    (
        "App/AppSubsystems.swift:207",
        "Talk has no lab input (`TalkLabInput`, a DEBUG launch argument). Its realtime voice and dictation fallback match Swift.",
    ),
    (
        "App/CommandRouter.swift:120",
        "A guide request during an answer cancels the answer and starts the guide at once, instead of saving it and starting after the answer finishes.",
    ),
    (
        "App/DiagnosticsExporter.swift:29",
        "The report goes to `Shell::save_file`, which owns the save panel and the “Redacted diagnostics exported.” confirmation.",
    ),
];
