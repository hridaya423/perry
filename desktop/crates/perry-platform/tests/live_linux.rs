//! Live tests against real Linux session services. `live/run.sh linux` starts
//! them (gnome-keyring, the AT-SPI bus, PipeWire) under `dbus-run-session`.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use perry_platform::SecretStore;
use perry_platform::SecretStoreError;
use perry_platform::hotkeys::{COMMAND, LinuxSystemHotkeys, OPTION, SymbolicHotkey, SystemHotkeys};
use perry_platform::permissions::{
    Desktop, LinuxPermissionProbe, PermissionProbe, PermissionStatus, PlatformPermissions, PortalSupport, SessionType,
};
use perry_platform::secrets::SecretServiceStore;

fn command_output(program: &str, arguments: &[&str]) -> (bool, String) {
    let output = Command::new(program).args(arguments).output().unwrap_or_else(|error| panic!("{program}: {error}"));
    (output.status.success(), String::from_utf8_lossy(&output.stdout).into_owned())
}

#[test]
#[ignore = "live: needs a Secret Service (gnome-keyring) on the session bus"]
fn live_secret_service_round_trip() {
    let store = match SecretServiceStore::connect() {
        Ok(store) => store,
        Err(error) => panic!("no Secret Service on the session bus ({error}); start gnome-keyring-daemon"),
    };
    let service = format!("dev.perry.live-test.{}", uuid::Uuid::new_v4().simple());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.save(&service, "openai", b"first").unwrap();
        let (found, value) = command_output("secret-tool", &["lookup", "service", &service, "account", "openai"]);
        assert!(found, "secret-tool finds the item");
        assert_eq!(value, "first");

        store.save(&service, "openai", b"second").unwrap();
        assert_eq!(store.read(&service, "openai").unwrap().as_deref(), Some(&b"second"[..]));
        let (_, search) = command_output("secret-tool", &["search", "--all", "service", &service, "account", "openai"]);
        assert_eq!(search.matches("[/").count(), 1, "overwrite replaced the item: {search}");
        assert_eq!(store.read(&service, "missing").unwrap(), None);

        let large: Vec<u8> = (0..20_000u32).map(|index| (index % 256) as u8).collect();
        store.save(&service, "large", &large).unwrap();
        assert_eq!(store.read(&service, "large").unwrap(), Some(large));
        store.save(&service, "empty", b"").unwrap();
        assert_eq!(store.read(&service, "empty").unwrap().as_deref(), Some(&b""[..]));

        let mut accounts = store.accounts(&service).unwrap();
        accounts.sort();
        assert_eq!(accounts, vec!["empty", "large", "openai"]);
        assert!(store.accounts(&format!("{service}.other")).unwrap().is_empty());

        for account in ["openai", "large", "empty"] {
            store.delete(&service, account).unwrap();
            store.delete(&service, account).unwrap();
            assert_eq!(store.read(&service, account).unwrap(), None);
        }
        assert!(store.accounts(&service).unwrap().is_empty());
        assert!(!command_output("secret-tool", &["lookup", "service", &service, "account", "openai"]).0);
    }));
    for account in ["openai", "large", "empty"] {
        let _ = store.delete(&service, account);
    }
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[test]
#[ignore = "live: needs a locked login keyring holding dev.perry.live-locked/a; live/run.sh sets it up"]
fn live_locked_keyring_is_never_read_without_unlock() {
    let store = SecretServiceStore::connect().expect("Secret Service on the session bus");
    let store = store.with_prompt_timeout(std::time::Duration::from_secs(5));
    let (_, locked) = command_output(
        "busctl",
        &[
            "--user",
            "get-property",
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets/collection/login",
            "org.freedesktop.Secret.Collection",
            "Locked",
        ],
    );
    assert_eq!(locked.trim(), "b true", "the login keyring starts locked");
    let started = std::time::Instant::now();
    let error = store.read("dev.perry.live-locked", "a").unwrap_err();
    assert!(
        error.status == SecretStoreError::USER_CANCELED || error.status == SecretStoreError::INTERACTION_NOT_ALLOWED,
        "{error}"
    );
    assert!(store.save("dev.perry.live-locked", "a", b"overwrite").is_err());
    let listing = store.accounts("dev.perry.live-locked").unwrap_err();
    assert_eq!(listing.status, error.status, "listing needs the unlock too: {listing}");
    eprintln!("locked read refused with {error} after {:?}", started.elapsed());
}

struct BareBus(Child);

impl Drop for BareBus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn bare_bus(dir: &std::path::Path) -> (BareBus, String) {
    let config = dir.join("bare-session.conf");
    std::fs::write(
        &config,
        format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>"#,
            dir.display()
        ),
    )
    .unwrap();
    let mut child = Command::new("dbus-daemon")
        .args(["--nofork", "--print-address", "--config-file"])
        .arg(&config)
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon is installed");
    let mut address = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
    (BareBus(child), address.trim().to_owned())
}

#[test]
#[ignore = "live: needs dbus-daemon"]
fn live_no_secret_service_is_a_distinct_error() {
    let dir = tempfile::tempdir().unwrap();
    let (_bus, address) = bare_bus(dir.path());
    assert!(address.starts_with("unix:"), "bare bus address: {address}");
    let error = SecretServiceStore::connect_to(&address).unwrap_err();
    assert_eq!(error.status, SecretStoreError::NOT_AVAILABLE, "{error}");
    assert!(error.is_unavailable());
    assert_eq!(error.to_string(), "no secret store is available in this session (status -25291)");

    let missing = dir.path().join("no-bus-here");
    let error = SecretServiceStore::connect_to(&format!("unix:path={}", missing.display())).unwrap_err();
    assert_eq!(error.status, SecretStoreError::NOT_AVAILABLE, "{error}");
}

fn set_accessibility(enabled: bool) {
    let value = if enabled { "true" } else { "false" };
    let (ok, _) = command_output(
        "busctl",
        &["--user", "set-property", "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Status", "IsEnabled", "b", value],
    );
    assert!(ok, "busctl set IsEnabled {value}");
}

#[test]
#[ignore = "live: needs the AT-SPI bus, PipeWire and the portal on the session bus"]
fn live_linux_permissions_match_the_session() {
    let probe = LinuxPermissionProbe;
    set_accessibility(true);
    let PlatformPermissions::Linux(enabled) = probe.platform() else { panic!("not Linux details") };
    set_accessibility(false);
    let PlatformPermissions::Linux(disabled) = probe.platform() else { panic!("not Linux details") };

    assert!(enabled.accessibility_bus_running, "AT-SPI bus is running: {enabled:?}");
    assert!(enabled.accessibility_enabled && enabled.accessibility());
    assert!(disabled.accessibility_bus_running && !disabled.accessibility_enabled && !disabled.accessibility());
    assert!(!probe.check_accessibility());

    assert_eq!(enabled.session_type, SessionType::Wayland, "from XDG_SESSION_TYPE");
    assert_eq!(enabled.desktop, Desktop::Gnome, "from XDG_CURRENT_DESKTOP");
    assert!(enabled.pipewire_running, "PipeWire answers on its socket");
    assert_eq!(probe.check_microphone(), PermissionStatus::Granted);

    let (ok, xml) = command_output(
        "busctl",
        &[
            "--user",
            "introspect",
            "--xml-interface",
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
        ],
    );
    assert!(ok, "xdg-desktop-portal answers");
    assert_eq!(enabled.portal, PortalSupport::from_introspection(&xml));
    let expected = if enabled.portal.screen_cast { PermissionStatus::NotDetermined } else { PermissionStatus::Denied };
    assert_eq!(probe.check_screen_recording(), expected);
    assert_eq!(probe.check_input_monitoring(), enabled.portal.global_shortcuts);
    eprintln!("linux permissions: {enabled:?}");
}

#[test]
#[ignore = "live: needs gsettings with GNOME's schemas and a writable dconf"]
fn live_gnome_hotkeys_follow_gsettings() {
    let close = |key: &str| {
        let (ok, _) = command_output("gsettings", &["set", "org.gnome.desktop.wm.keybindings", "close", key]);
        assert!(ok, "gsettings set close {key}");
    };
    let alt_f4 = SymbolicHotkey { key_code: 0x76, modifiers: OPTION };
    let super_f12 = SymbolicHotkey { key_code: 0x6F, modifiers: COMMAND };

    let defaults = LinuxSystemHotkeys.reserved();
    assert!(defaults.contains(&alt_f4), "GNOME's default close is Alt+F4");
    close("['<Super>F12']");
    let changed = LinuxSystemHotkeys.reserved();
    command_output("gsettings", &["reset", "org.gnome.desktop.wm.keybindings", "close"]);
    assert!(changed.contains(&super_f12), "the changed binding is read");
    assert!(!changed.contains(&alt_f4), "the old binding is gone");
    assert!(LinuxSystemHotkeys.reserved().contains(&alt_f4), "reset restores Alt+F4");
}
