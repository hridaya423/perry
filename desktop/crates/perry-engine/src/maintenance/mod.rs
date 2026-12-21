pub mod coordinator;
pub mod diagnostics;
pub mod erasers;
pub mod erasure;
pub mod perf_log;
pub mod update_notice;

/// Where this module deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/DiagnosticsReporter.swift:19",
        "The report's build is “unknown”, its operating system is the platform name, and it has no Codex log tail because the engine does not know the Codex runtime home.",
    ),
    ("App/PerformanceSampleLog.swift:5", "`mark` writes the marker log only; there is no OSSignposter."),
    (
        "App/CompleteErasurePrompt.swift:8",
        "The erase card says “the PerryDemo folder from this computer” instead of “~/PerryDemo folder from this Mac”.",
    ),
    (
        "App/MaintenanceCoordinator.swift:66",
        "Quitting reports back through `MaintenanceHost::reply_to_termination`, which the engine turns into `Shell::quit`, instead of `NSApplication.reply(toApplicationShouldTerminate:)`.",
    ),
    (
        "App/PerryErasureErasers.swift:195",
        "The `Defaults` trait cannot list its keys, so prefix erasure reads the keys from the JSON defaults file at `EngineConfig::defaults_path`.",
    ),
];
