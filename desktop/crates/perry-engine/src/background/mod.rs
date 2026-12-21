pub mod context_store;
pub mod control_scope;
pub mod controller;
pub mod launch_gate;
pub mod recovery_notice;

/// Where this module deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: &[(&str, &str)] = &[(
    "App/SystemNotifier.swift:52",
    "Windows and Linux ask no notification permission, so `request_authorization` reports true.",
)];
