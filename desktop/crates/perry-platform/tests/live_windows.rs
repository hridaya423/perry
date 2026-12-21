//! Live tests against the real Windows services. `live/run.sh windows` runs
//! them in the logged-in session through a scheduled task, because Credential
//! Manager refuses an SSH logon session.
#![cfg(windows)]

use std::process::Command;

use perry_platform::SecretStore;
use perry_platform::hotkeys::reserved::{WindowsHotkeyPolicy, windows_reserved};
use perry_platform::hotkeys::{COMMAND, OPTION, SymbolicHotkey, SystemHotkeys, WindowsSystemHotkeys};
use perry_platform::permissions::{ConsentSettings, PermissionProbe, PlatformPermissions, WindowsPermissionProbe};
use perry_platform::secrets::{CredentialManagerStore, credential_target};

fn run(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output().unwrap_or_else(|error| panic!("{program}: {error}"));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn reg_value(key: &str, value: &str) -> Option<String> {
    let output = run("reg.exe", &["query", key, "/v", value]);
    output.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        (fields.next()? == value).then(|| fields.skip(1).collect::<Vec<_>>().join(" "))
    })
}

#[test]
#[ignore = "live: needs Credential Manager in the logged-in session"]
fn live_credential_manager_round_trip() {
    let overflow = tempfile::tempdir().unwrap();
    let store = CredentialManagerStore::with_overflow_dir(overflow.path());
    let service = format!("dev.perry.live-test/{}", uuid::Uuid::new_v4().simple());

    if let Err(error) = store.save(&service, "openai", b"first") {
        panic!("Credential Manager refused a write ({error}); run this test in the logged-in session");
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let target = credential_target(&service, "openai");
        let listed = run("cmdkey.exe", &[&format!("/list:{target}")]);
        assert!(listed.contains(&target) && !listed.contains("* NONE *"), "cmdkey sees the item: {listed}");
        store.save(&service, "openai", b"second").unwrap();
        assert_eq!(store.read(&service, "openai").unwrap().as_deref(), Some(&b"second"[..]));
        assert_eq!(store.read(&service, "missing").unwrap(), None);

        let large: Vec<u8> = (0..10_000u32).map(|index| (index % 251) as u8).collect();
        store.save(&service, "large", &large).unwrap();
        let files: Vec<_> = std::fs::read_dir(overflow.path()).unwrap().map(|entry| entry.unwrap().path()).collect();
        assert_eq!(files.len(), 1, "one DPAPI overflow file");
        let sealed = std::fs::read(&files[0]).unwrap();
        assert!(!sealed.windows(64).any(|window| window == &large[..64]), "overflow file is sealed");
        assert_eq!(store.read(&service, "large").unwrap(), Some(large.clone()));
        store.save(&service, "large", b"small again").unwrap();
        assert_eq!(std::fs::read_dir(overflow.path()).unwrap().count(), 0, "replaced overflow file removed");
        assert_eq!(store.read(&service, "large").unwrap().as_deref(), Some(&b"small again"[..]));
        let limit = vec![7u8; 2_560];
        store.save(&service, "large", &limit).unwrap();
        assert_eq!(std::fs::read_dir(overflow.path()).unwrap().count(), 0, "2,560 bytes stay in the credential");
        assert_eq!(store.read(&service, "large").unwrap(), Some(limit));
        let over = vec![7u8; 2_561];
        store.save(&service, "large", &over).unwrap();
        assert_eq!(std::fs::read_dir(overflow.path()).unwrap().count(), 1, "2,561 bytes go to a DPAPI file");
        assert_eq!(store.read(&service, "large").unwrap(), Some(over));
        store.save(&service, "large", &large).unwrap();
        assert_eq!(std::fs::read_dir(overflow.path()).unwrap().count(), 1, "the replaced DPAPI file is removed");

        let mut accounts = store.accounts(&service).unwrap();
        accounts.sort();
        assert_eq!(accounts, vec!["large", "openai"]);
        assert!(store.accounts(&format!("{service}/large")).unwrap().is_empty());

        store.delete(&service, "openai").unwrap();
        store.delete(&service, "openai").unwrap();
        store.delete(&service, "large").unwrap();
        assert_eq!(std::fs::read_dir(overflow.path()).unwrap().count(), 0, "deleted overflow file removed");
        assert_eq!(store.read(&service, "openai").unwrap(), None);
        assert!(store.accounts(&service).unwrap().is_empty());
        assert!(run("cmdkey.exe", &[&format!("/list:{target}")]).contains("* NONE *"), "cmdkey no longer sees it");
    }));
    let _ = store.delete(&service, "openai");
    let _ = store.delete(&service, "large");
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[test]
#[ignore = "live: needs the logged-in session"]
fn live_windows_permissions_match_the_system() {
    let probe = WindowsPermissionProbe;
    let PlatformPermissions::Windows(details) = probe.platform() else { panic!("not Windows details") };

    let high_integrity = run("whoami.exe", &["/groups"]).contains("S-1-16-12288");
    assert_eq!(details.process_elevated, high_integrity, "elevation matches whoami /groups");
    assert!(details.foreground_window_elevated.is_some(), "the logged-in session has a foreground window");

    let consent = r"HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let device = reg_value(&consent.replace("HKCU", "HKLM"), "Value");
    let user = reg_value(consent, "Value");
    let desktop_apps = reg_value(&format!(r"{consent}\NonPackaged"), "Value");
    let policy = reg_value(r"HKLM\SOFTWARE\Policies\Microsoft\Windows\AppPrivacy", "LetAppsAccessMicrophone")
        .and_then(|value| u32::from_str_radix(value.trim_start_matches("0x"), 16).ok());
    let expected = ConsentSettings {
        device: device.as_deref(),
        user: user.as_deref(),
        desktop_apps: desktop_apps.as_deref(),
        policy,
    }
    .status();
    assert_eq!(details.microphone, expected, "microphone matches reg.exe");
    assert_eq!(probe.check_microphone(), expected);
    assert!(probe.check_accessibility());
    eprintln!("windows permissions: {details:?}; microphone settings {device:?} {user:?} {desktop_apps:?} {policy:?}");
}

#[test]
#[ignore = "live: reads the user's registry"]
fn live_windows_hotkeys_follow_explorer_policies() {
    let reserved = WindowsSystemHotkeys.reserved();
    let policies = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    let advanced = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    let disabled = reg_value(advanced, "DisabledHotkeys").unwrap_or_default();
    let no_win_keys = reg_value(policies, "NoWinKeys").is_some_and(|value| value == "0x1");
    assert_eq!(reserved, windows_reserved(WindowsHotkeyPolicy { no_win_keys, disabled_hotkeys: &disabled }));
    assert!(reserved.contains(&SymbolicHotkey { key_code: 0x25, modifiers: COMMAND }), "Win+L");
    assert!(reserved.contains(&SymbolicHotkey { key_code: 0x30, modifiers: OPTION }), "Alt+Tab");
}
