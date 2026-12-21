#![cfg(windows)]

mod services_support;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use perry_platform::code_identity::{CodeIdentity, ExpectedIdentity, SystemCodeIdentity};
use perry_platform::deep_links::{DeepLinks, SystemDeepLinks};
use perry_platform::login_item::{LoginItem, SystemLoginItem};
use perry_platform::machine_probe::{MachineProbe, SystemMachineProbe, free_space, memory_pressure};
use perry_platform::notifier::{Notification, NotificationAction, Notifier, SystemNotifier};
use perry_platform::service::ServiceError;
use perry_platform::session_monitor::{SessionMonitor, SystemSessionMonitor};
use perry_platform::updater::Updater;
use perry_platform::url_opener::{SettingsTarget, SystemUrlOpener, UrlOpener};

const GIT: &str = r"C:\Program Files\Git\cmd\git.exe";

fn reg_query(key: &str, value: Option<&str>) -> Option<String> {
    let mut command = Command::new("reg");
    command.args(["query", &format!(r"HKCU\{key}")]);
    match value {
        Some(value) => command.args(["/v", value]),
        None => command.arg("/ve"),
    };
    let output = command.output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[test]
#[ignore = "live: the current user's registry"]
fn live_login_item_run_key_round_trip() {
    let name = format!("PerryLiveTest-{}", uuid::Uuid::new_v4());
    let item = SystemLoginItem::new(&name, Path::new(r"C:\Program Files\Perry Live\Perry.exe"));
    let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
    assert!(!item.enabled());
    item.set(true).unwrap();
    assert!(item.enabled());
    let stored = reg_query(run, Some(&name)).unwrap();
    assert!(stored.contains(r#""C:\Program Files\Perry Live\Perry.exe""#), "{stored}");
    let other = SystemLoginItem::new(&name, Path::new(r"C:\Other\Perry.exe"));
    assert!(!other.enabled());

    let approved = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    let disabled = Command::new("reg")
        .args(["add", approved, "/v", &name, "/t", "REG_BINARY", "/d", "030000000000000000000000", "/f"])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(disabled.success());
    assert!(!item.enabled());
    item.set(true).unwrap();
    assert!(item.enabled());

    item.set(false).unwrap();
    assert!(!item.enabled());
    assert_eq!(reg_query(run, Some(&name)), None);
}

#[test]
#[ignore = "live: the current user's registry"]
fn live_deep_link_scheme_registry_round_trip() {
    let scheme = format!("dev.perry.live{}", uuid::Uuid::new_v4().simple());
    let links = SystemDeepLinks::new("dev.perry.live", Path::new(r"C:\Program Files\Perry Live\Perry.exe"));
    links.register(&scheme).unwrap();
    let key = format!(r"Software\Classes\{scheme}");
    assert!(reg_query(&key, None).unwrap().contains("URL:Perry"));
    assert!(reg_query(&key, Some("URL Protocol")).is_some());
    let command = reg_query(&format!(r"{key}\shell\open\command"), None).unwrap();
    assert!(command.contains(r#""C:\Program Files\Perry Live\Perry.exe" "%1""#), "{command}");
    let mut incoming = links.incoming();
    links.deliver(&[format!("{scheme}://oauth?code=1"), "https://example.com".into()]);
    assert_eq!(incoming.try_recv().unwrap(), format!("{scheme}://oauth?code=1"));
    links.unregister(&scheme).unwrap();
    assert_eq!(reg_query(&key, None), None);
    assert!(matches!(links.register(r"x\..\..\Software"), Err(ServiceError::Denied(_))));
}

#[test]
#[ignore = "live: the logged-in session"]
fn live_session_monitor_reads_this_session() {
    let monitor = SystemSessionMonitor::start().unwrap();
    assert!(monitor.is_online(), "the PC is reached over the network, so it is online");
    let mut events = monitor.events();
    assert!(events.try_recv().is_err());
    drop(monitor);
}

#[test]
#[ignore = "live: this PC's hardware"]
fn live_machine_probe_reads_this_pc() {
    let probe = SystemMachineProbe;
    let total = probe.total_memory();
    assert!(total > 1 << 30, "{total}");
    let available = probe.available_memory().unwrap();
    assert!(available > 0 && available <= total);
    assert!(probe.cpu_brand().is_some_and(|brand| !brand.is_empty()));
    assert!(probe.cpu_count() >= 1);
    assert!(!probe.on_battery(), "the test PC is a desktop on mains power");
    assert_eq!(probe.thermal_state(), None);
    if let Some(gpu) = probe.gpu_memory() {
        assert!(gpu >= 256 << 20, "{gpu}");
    }
    let free = free_space(Path::new(r"D:\")).unwrap();
    assert!(free > 1 << 30, "{free}");
    assert!(free_space(Path::new(r"Q:\no\such\volume")).is_err());
    let mut levels = memory_pressure(Duration::from_millis(200)).unwrap();
    assert!(levels.blocking_recv().is_some());
}

#[test]
#[ignore = "live: Git for Windows' signed git.exe"]
fn live_code_identity_reads_an_authenticode_signer_and_refuses_a_tampered_copy() {
    let identity = SystemCodeIdentity.identity(Path::new(GIT)).unwrap();
    assert_eq!(identity.signer.as_deref(), Some("Johannes Schindelin"));
    let signer = ExpectedIdentity { signer: Some("Johannes Schindelin".into()), sha256: None };
    SystemCodeIdentity.verify(Path::new(GIT), &signer).unwrap();
    let anthropic = ExpectedIdentity { signer: Some("Anthropic, PBC".into()), sha256: None };
    assert!(matches!(SystemCodeIdentity.verify(Path::new(GIT), &anthropic), Err(ServiceError::Denied(_))));

    let directory = tempfile::tempdir().unwrap();
    let copy = directory.path().join("git.exe");
    std::fs::copy(GIT, &copy).unwrap();
    assert_eq!(SystemCodeIdentity.identity(&copy).unwrap().signer.as_deref(), Some("Johannes Schindelin"));
    let mut bytes = std::fs::read(&copy).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    std::fs::write(&copy, bytes).unwrap();
    assert!(matches!(SystemCodeIdentity.identity(&copy), Err(ServiceError::Denied(_))));
    assert!(matches!(SystemCodeIdentity.verify(&copy, &signer), Err(ServiceError::Denied(_))));
}

#[test]
#[ignore = "live: needs the pinned pdfium in PERRY_PDFIUM_DIR"]
fn live_pdf_text_reads_with_bundled_pdfium_and_survives_hostile_files() {
    services_support::check_pdf_text();
}

#[test]
#[ignore = "desktop: shows a toast; run only in an open desktop window"]
fn live_desktop_toast_shows_with_approve_and_deny() {
    let notifier = SystemNotifier::new("dev.perry.perry.live", "Perry").unwrap();
    let mut responses = notifier.responses();
    notifier
        .post(Notification {
            id: "live-1".into(),
            title: "Perry wants to continue".into(),
            body: "Click Approve within 60 seconds.".into(),
            actions: vec![
                NotificationAction { id: "perry.background.approve".into(), title: "Approve".into() },
                NotificationAction { id: "perry.background.deny".into(), title: "Deny".into() },
            ],
        })
        .unwrap();
    let response = std::thread::spawn(move || responses.blocking_recv()).join().unwrap().unwrap();
    assert_eq!(response.notification_id, "live-1");
}

#[test]
#[ignore = "desktop: opens the browser and Settings; run only in an open desktop window"]
fn live_desktop_url_opener_opens_the_browser_and_microphone_settings() {
    SystemUrlOpener.open("https://example.com/").unwrap();
    SystemUrlOpener.open_settings(SettingsTarget::Microphone).unwrap();
    assert!(matches!(SystemUrlOpener.open_settings(SettingsTarget::Accessibility), Err(ServiceError::NotAvailable(_))));
}

#[test]
#[ignore = "desktop: needs a Velopack install of Perry and restarts it; run only in an open desktop window"]
fn live_desktop_update_applies_on_restart() {
    let feed = perry_platform::updater::UpdateFeed::new(
        &std::env::var("PERRY_UPDATE_FEED").unwrap(),
        &std::env::var("PERRY_UPDATE_KEY").unwrap(),
    )
    .unwrap();
    let updater = perry_platform::updater::VelopackUpdater::new(&feed).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        assert!(updater.check().await.unwrap().is_some());
        updater.download().await.unwrap();
    });
    updater.apply_on_restart().unwrap();
}
