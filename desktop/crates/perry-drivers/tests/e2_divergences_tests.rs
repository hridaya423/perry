pub const DIVERGENCES: &[(&str, &str)] = &[
    ("App/CuaDriverClient.swift:148", "Readiness reads this system's check_permissions report: macOS keeps the Swift rule (host attribution, embedded, Accessibility and Screen Recording); Windows needs uia and post_message; Linux needs atspi and x11 or the enabled Wayland backend. The Swift rule never passes off macOS."),
    ("App/CuaDriverClient.swift:111", "The foreground-only table has per-system entries: com.apple.finder, explorer.exe, Nautilus and Dolphin, compared through normalized_app_id."),
    ("App/CuaDriverClient.swift:591", "The host and bundle comparisons go through normalized_app_id, so a Windows executable path matches by file name and case is ignored on every system."),
    ("App/CuaDriverClient.swift:568", "A window without a bundle ID takes one from the BundleIdentifier closure (perry-platform's Workspace) instead of NSRunningApplication."),
    ("App/CuaDriverClient.swift:316", "The inherited environment is a per-system list (Windows and Linux desktop names added)."),
    ("App/CuaDriverClient.swift:383", "The driver runs in perry-platform's ProcessTree (process group or job object) instead of a Foundation Process with an optional process group."),
    ("App/CuaDriverClient.swift:524", "Tear-down closes stdin and sends SIGTERM to the process group on Unix; Windows has no polite stop, so the closed stdin ends the driver and retirement kills the job."),
    ("App/CuaDriverClient.swift:289", "Retirement runs in a fresh cancel scope, so a cancelled caller still waits for the driver to stop, as the detached Swift task does."),
    ("App/CuaDriverClient.swift:109", "The 15 second request timeout is CuaClientOptions::request_timeout; tests shorten it to 2 seconds."),
    ("App/CuaWindowState.swift:148", "Secure roles have per-system entries: AXSecureTextField everywhere and AT-SPI password text on Linux. Windows reports a password box as Edit with is_password, and UIA never exposes its value."),
    ("App/Talk/LocalTalkObserver.swift:270", "Guide roles add the UIA control types cua-driver reports on Windows and the AT-SPI role names it reports on Linux."),
    ("App/CuaWindowState.swift:197", "Case-insensitive label matching lowercases both sides instead of caseInsensitiveCompare and localizedCaseInsensitiveContains."),
    ("App/CuaCapabilityManifest.swift:37", "An app is listed the way cua-driver matches it on this system: a bundle ID on macOS, an absolute .exe path on Windows, a desktop file ID plus its resolved Exec program on Linux, each identity its own entry (bundle_id: or executable:), since cua-driver refuses an entry that declares both."),
    ("App/CuaCapabilityManifest.swift:28", "Blocked apps are matched by TrustGuard (wildcards, Windows paths reduced to the file name), on the bundle ID and on the executable's file name."),
    ("App/CuaCapabilityManifest.swift:84", "Application folders are per system: Program Files and %LOCALAPPDATA%\\Programs on Windows, the XDG, Flatpak and Snap application folders on Linux."),
    ("App/CuaDriverConfiguration.swift:59", "The upstream identity is a CodeIdentity check: the Authenticode signer Cua AI, Inc. plus the pinned SHA-256 on Windows, the pinned SHA-256 alone on Linux. The Windows helper cua-driver-uia.exe beside the driver must match its pinned SHA-256 too, or, for a driver signed like the host, be signed by the host's team; otherwise discovery finds no driver."),
    ("App/RuntimeExecutableVerifier.swift:73", "Claude Code verifies on Windows by its Authenticode signer Anthropic, PBC through CodeIdentity; Linux binaries carry no signature, so Claude Code never verifies there."),
    ("App/RuntimeExecutableVerifier.swift:10", "The Codex pin is passed in by the caller (perry_engine::brain::runtimes::codex_binary_sha256, per system); with none, Codex never verifies."),
    ("App/CuaDriverClient.swift:64", "A task waits on each driver so it is reaped the moment it exits, as Foundation's Process does; a held tokio Child stays a zombie that kill(pid, 0) reports as running. On Windows the root's own exit is required too, because a job's process count drops before the process handle is signaled."),
    ("AppTests/CuaDriverClientTests.swift:1373", "The getpgid assertions run on Unix only; ProcessTree's Windows job is unnamed, so kill_group_leader cannot name its root. Retirement still must end both the parent and the child on every system."),
    ("AppTests/CuaDriverClientTests.swift:1565", "The fake-driver wait helpers allow 10 s on Windows instead of 3 s: a freshly linked executable is scanned before it runs, and starts took 2.5 to 3.3 s with the suite in parallel."),
];

#[test]
fn every_e2_divergence_cites_a_swift_line() {
    for (citation, why) in DIVERGENCES {
        let (path, line) = citation.rsplit_once(':').expect("path:line");
        assert!(path.ends_with(".swift") && (path.starts_with("App/") || path.starts_with("AppTests/")), "{citation}");
        assert!(line.parse::<usize>().is_ok_and(|line| line > 0), "{citation}");
        assert!(!why.is_empty());
    }
}
