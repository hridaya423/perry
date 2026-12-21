pub const DIVERGENCES: &[(&str, &str)] = &[
    ("App/ScreenDriverModels.swift:11", "Code identity: the Authenticode signer is the team and the file stem the identifier on Windows; Linux binaries are unsigned."),
    ("App/ScreenWorkerService.swift:11", "ScreenWorkerError gains Driver(ScreenDriverError) and Cancelled, because Rust has one error type per call where Swift throws either error."),
    ("App/ScreenWorkerService.swift:341", "After operationDidNotStop the uncooperative operation's task is aborted when its handle drops."),
    ("App/ScreenWorkerService.swift:397", "Workspace paths are normalized lexically and the longest existing prefix canonicalized, so a path that does not exist yet still resolves its symlinked parent."),
    ("App/CuaDriverClient.swift:572", "The shell-window table has per-system entries: com.apple.WindowManager, explorer.exe titled Program Manager, and the GNOME and KDE shells; none of them is ever a target."),
    ("App/CuaDriverClient.swift:194", "A capture, a password-field check and a text insertion re-list the window first and refuse one whose title turned protected after it was resolved; cua-driver's window state carries no title to check."),
    ("App/CuaDriverClient.swift:259", "A field cua-driver reports secure, or a window that shows any password field, refuses typing with secureFieldNeedsTheUser; Swift's cua client typed the text into it."),
    ("App/ScreenWorkerService.swift:158", "A bundle without a cua-driver Perry may run gives workers whose driver is unavailable, as in Swift; the AT-SPI bridge check that once forced cua-driver alone is gone with agent-desktop."),
];

#[test]
fn every_divergence_cites_a_swift_line() {
    for (citation, why) in DIVERGENCES {
        let (path, line) = citation.rsplit_once(':').expect("path:line");
        assert!(path.ends_with(".swift") && path.starts_with("App/"), "{citation}");
        assert!(line.parse::<usize>().is_ok_and(|line| line > 0), "{citation}");
        assert!(!why.is_empty());
    }
}
