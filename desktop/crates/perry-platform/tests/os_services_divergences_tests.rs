//! Deliberate differences between P4's operating-system services and the Mac app.

/// The Swift `path:line`, then what differs on Windows and Linux.
pub const DIVERGENCES: [(&str, &str); 15] = [
    (
        "App/LoginItem.swift:4",
        "Windows writes a value under HKCU\\...\\Run and Linux an XDG autostart entry, in place of SMAppService. There is no `requiresApproval` state; a Run value that Task Manager's Startup switch turned off, or that names another executable, reads as not enabled, and turning it on clears that switch.",
    ),
    (
        "App/SystemNotifier.swift:16",
        "Windows shows toasts through ToastNotificationManager under an AppUserModelID registered in HKCU; a toast clicked after Perry quit is not delivered (no COM activator). Linux posts through org.freedesktop.Notifications; buttons need a server with actions. A response is delivered only for a notification Perry posted and an action it offered.",
    ),
    (
        "App/SoundPlayer.swift:71",
        "Quiet hours: Windows reads SHQueryUserNotificationState (busy, full-screen Direct3D, presentation, quiet time); Windows 11 Do Not Disturb has no public API and is not seen. Linux reads the notification server's Inhibited property, else GNOME's show-banners.",
    ),
    (
        "App/Brain/MachineProfile.swift:14",
        "GPU memory is the largest dedicated memory of a DXGI hardware adapter on Windows and amdgpu's mem_info_vram_total on Linux; NVIDIA on Linux and integrated GPUs report none, so the engine uses three quarters of RAM as Metal's unified working set would.",
    ),
    (
        "App/Brain/MachineProfile.swift:41",
        "On battery: GetSystemPowerStatus on Windows; on Linux, no mains or USB supply online and a battery discharging. Thermal state: none on Windows (no unprivileged API); Linux maps /sys/class/thermal trip points (passive or hot reached: serious, critical reached: critical, within 10 C of passive: fair).",
    ),
    (
        "App/Brain/MachineProfile.swift:52",
        "Memory pressure is sampled (default every interval the caller gives) from available memory and, on Linux, PSI: critical under 5% available, warning under 10% or at 20% stalled. macOS's dispatch source uses the kernel's own thresholds.",
    ),
    (
        "App/SystemCalendar.swift:45",
        "Linux reads Evolution Data Server, which asks no permission, so the consent EventKit's prompt gives is recorded by Perry in an owner-only file; nothing is read before it exists. Windows has no system calendar and reports Unavailable (plan decision 7, open).",
    ),
    (
        "App/SystemCalendar.swift:51",
        "EDS returns recurring events unexpanded over D-Bus, so Perry expands RRULE itself: DAILY, WEEKLY, MONTHLY, YEARLY with INTERVAL, COUNT, UNTIL, BYDAY, BYMONTHDAY, BYMONTH, EXDATE and RECURRENCE-ID overrides. Any other rule part shows only the first occurrence. A TZID missing from /usr/share/zoneinfo (Outlook's Windows zone names) is read as the local zone.",
    ),
    (
        "App/Tools/PerryMCPSocket.swift:44",
        "Swift unlinks the socket path before binding, taking over a listener that is still running. Rust holds an exclusive flock on `<socket>.lock`, refuses an endpoint another listener holds, and replaces only a stale socket of the same user. Windows uses a per-user, per-session pipe with an owner-only DACL.",
    ),
    (
        "App/Tools/DocumentTools.swift:79",
        "PDF text comes from pdfium in the perry-pdf-text helper process, killed after 20 s and limited to 8 MiB of text, so a hostile file cannot crash or hang Perry. A failure names the time to the helper's first output and its last line of error output (the last 4 KiB are kept). pdfium's text can differ from PDFKit's in whitespace and reading order.",
    ),
    (
        "App/UpdateNoticeController.swift:76",
        "Velopack replaces Sparkle. Sparkle checks an EdDSA signature of the archive; Perry checks `<package>.sig`, the Ed25519 signature of the package's SHA-256, at download, and applies only a file that still has that digest. Delta packages, downgrades and feed names that are not plain file names are never used, and Velopack's automatic apply at startup is off. After the signature, the package's own manifest must name the installed app ID, the channel followed and this system, carry the version the feed listed, and be newer than the running app, so an unsigned feed cannot roll Perry back to an older signed package. Every request times out after 10 minutes. The signed message is still the bare SHA-256, as before; version, channel and system are bound through the signed package's manifest instead.",
    ),
    (
        "App/Info.plist:28",
        "The dev.perry.perry scheme is registered per user at run time (HKCU\\Software\\Classes, or a .desktop file and mimeapps.list), and a link reaches Perry as a launch argument, forwarded through SingleInstance, instead of an Apple Event.",
    ),
    (
        "App/Permissions/PrivacyPane.swift:19",
        "Settings pages: ms-settings: on Windows, gnome-control-center or systemsettings on Linux. Windows asks no permission for accessibility or input monitoring and KDE has no microphone page, so those report NotAvailable.",
    ),
    (
        "App/Brain/BrainController.swift:105",
        "NSWorkspace.open opens any URL. UrlOpener opens only https, http and mailto, because ShellExecute and xdg-open start programs for file paths and custom schemes.",
    ),
    (
        "App/RuntimeExecutableVerifier.swift:117",
        "Windows checks the embedded Authenticode signature and chain with WinVerifyTrust, without online revocation, and reports the leaf certificate's display name; catalog-signed system files read as unsigned. Linux has no code signing, so only SHA-256 pins can be checked.",
    ),
];

#[test]
fn every_divergence_cites_a_swift_line_that_exists() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    assert!(repo.join("App").is_dir(), "the Swift tree must sit beside desktop/ (test-on-pc.sh ships it)");
    for (citation, text) in DIVERGENCES {
        let (file, line) = citation.split_once(':').unwrap();
        let source = std::fs::read_to_string(repo.join(file)).unwrap_or_else(|_| panic!("{citation} does not exist"));
        assert!(source.lines().count() >= line.parse().unwrap(), "{citation} does not exist");
        assert!(!text.is_empty());
    }
}
