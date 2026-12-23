mod cua_support;

use std::collections::BTreeMap;

use cua_support::*;
use perry_drivers::cua::client::CuaClientOptions;
use perry_drivers::cua::configuration::{CUA_DRIVER_PINS, CuaDriverConfiguration, WINDOWS_SIGNER};
use perry_drivers::models::computer_action::{ComputerAction, ComputerCoordinates, ComputerTarget, Operation};
use perry_drivers::models::screen::{DriverError, DriverPin, ScreenDriverError, ScreenTargetHint, resolved_path};
use perry_platform::code_identity::Identity;
use perry_platform::testing::code_identity::FixedCodeIdentity;
use perry_guide::ax_models::{AXSensitivity, Role};
use serde_json::{Value, json};

fn window_1001() -> ScreenTargetHint {
    ScreenTargetHint { bundle_id: None, process_id: Some(4242), window_id: Some(1001), window_title: None }
}

async fn ready_with(permissions: &Value) -> bool {
    let fixture = Fixture::new();
    fixture.write("permissions.json", &permissions.to_string());
    let client = fixture.client();
    let health = client.health().await;
    client.shutdown().await;
    health.ready
}

#[cfg(target_os = "macos")]
fn granted() -> Value {
    json!({"accessibility": true, "screen_recording": true, "source": {"attribution": "host", "embedded": true}})
}
#[cfg(windows)]
fn granted() -> Value {
    json!({"elevated": false, "integrity_level": "medium", "uia": true, "post_message": true})
}
#[cfg(all(unix, not(target_os = "macos")))]
fn granted() -> Value {
    json!({"x11": true, "wayland": false, "wayland_enabled": false, "atspi": true})
}

fn with(mut report: Value, pointer: &str, value: Value) -> Value {
    *report.pointer_mut(pointer).unwrap() = value;
    report
}

#[tokio::test(flavor = "multi_thread")]
async fn test_readiness_needs_every_grant_this_system_reports() {
    assert!(ready_with(&granted()).await, "{}", granted());
    let missing: Vec<Value> = if cfg!(target_os = "macos") {
        vec![
            with(granted(), "/accessibility", json!(false)),
            with(granted(), "/screen_recording", json!(false)),
            with(granted(), "/source/attribution", json!("driver")),
            with(granted(), "/source/embedded", json!(false)),
        ]
    } else if cfg!(windows) {
        vec![with(granted(), "/uia", json!(false)), with(granted(), "/post_message", json!(false))]
    } else {
        vec![with(granted(), "/atspi", json!(false)), with(granted(), "/x11", json!(false))]
    };
    for report in missing {
        assert!(!ready_with(&report).await, "{report}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_macos_permission_report_does_not_make_another_system_ready() {
    let macos = json!({"accessibility": true, "screen_recording": true, "source": {"attribution": "host", "embedded": true}});
    assert_eq!(ready_with(&macos).await, cfg!(target_os = "macos"));
}

#[cfg(all(unix, not(target_os = "macos")))]
#[tokio::test(flavor = "multi_thread")]
async fn test_linux_wayland_backend_counts_only_when_enabled() {
    let wayland = json!({"x11": false, "wayland": true, "wayland_enabled": true, "atspi": true});
    assert!(ready_with(&wayland).await);
    assert!(!ready_with(&with(wayland, "/wayland_enabled", json!(false))).await);
}

#[cfg(target_os = "macos")]
const SYSTEM_ROLES: &[(&str, Role)] = &[("AXButton", Role::Button), ("AXTextArea", Role::TextField)];
#[cfg(windows)]
const SYSTEM_ROLES: &[(&str, Role)] = &[
    ("Button", Role::Button),
    ("Edit", Role::TextField),
    ("CheckBox", Role::CheckBox),
    ("MenuItem", Role::MenuItem),
    ("Text", Role::StaticText),
    ("Slider", Role::Slider),
    ("Menu", Role::Menu),
    ("Image", Role::Image),
    ("Tab", Role::TabGroup),
    ("push button", Role::Other),
];
#[cfg(all(unix, not(target_os = "macos")))]
const SYSTEM_ROLES: &[(&str, Role)] = &[
    ("push button", Role::Button),
    ("entry", Role::TextField),
    ("password text", Role::TextField),
    ("check box", Role::CheckBox),
    ("menu item", Role::MenuItem),
    ("label", Role::StaticText),
    ("page tab list", Role::TabGroup),
    ("Button", Role::Other),
];

#[tokio::test(flavor = "multi_thread")]
async fn test_guide_snapshot_names_the_roles_this_system_reports() {
    let fixture = Fixture::new();
    let elements: Vec<Value> = SYSTEM_ROLES
        .iter()
        .chain([("AXCheckBox", Role::CheckBox), ("mystery", Role::Other)].iter())
        .enumerate()
        .map(|(index, (role, _))| {
            json!({"element_token": format!("e{index}"), "role": role, "label": format!("Control {index}"),
                   "frame": {"x": 10, "y": 10 + 30 * index, "width": 80, "height": 24}})
        })
        .collect();
    fixture.write("elements.json", &Value::Array(elements).to_string());
    let client = fixture.client();

    let capture = client.capture(Some(&window_1001()), "roles").await.unwrap();
    let snapshot = capture.accessibility_snapshot_model.unwrap();

    for (index, (raw, role)) in SYSTEM_ROLES.iter().chain([("AXCheckBox", Role::CheckBox), ("mystery", Role::Other)].iter()).enumerate() {
        let element = snapshot.element(&format!("e{index}")).unwrap();
        assert_eq!(element.role, *role, "{raw}");
    }
    client.shutdown().await;
}

async fn secure_capture(role: &str) -> (Option<String>, AXSensitivity) {
    let fixture = Fixture::new();
    fixture.write("secure-fields", role);
    let client = fixture.client();
    let capture = client.capture(Some(&window_1001()), "secure").await.unwrap();
    client.shutdown().await;
    let value = capture.element_details.get("pw").and_then(|detail| detail.value.clone());
    let sensitivity = capture.accessibility_snapshot_model.unwrap().element("pw").unwrap().sensitivity;
    (value, sensitivity)
}

#[tokio::test(flavor = "multi_thread")]
async fn test_password_fields_of_this_system_never_reach_the_agent() {
    let mut secure = vec!["AXSecureTextField"];
    if cfg!(all(unix, not(target_os = "macos"))) {
        secure.push("password text");
    }
    for role in secure {
        assert_eq!(secure_capture(role).await, (None, AXSensitivity::Secure), "{role}");
    }
    let (value, sensitivity) = secure_capture("AXTextField").await;
    assert_eq!(value.as_deref(), Some("bullets"));
    assert_eq!(sensitivity, AXSensitivity::Unknown);
}

#[cfg(target_os = "macos")]
const FOREGROUND_ONLY: &str = "com.apple.finder";
#[cfg(windows)]
const FOREGROUND_ONLY: &str = "C:\\Windows\\Explorer.EXE";
#[cfg(all(unix, not(target_os = "macos")))]
const FOREGROUND_ONLY: &str = "org.gnome.Nautilus.desktop";

async fn click_delivery(app: Option<&str>) -> String {
    let fixture = Fixture::new();
    if let Some(app) = app {
        fixture.write("finder", app);
    }
    let client = fixture.client_with(
        CuaClientOptions { allows_foreground_input: true, ..CuaClientOptions::default() },
        "dev.perry.PerryTests",
    );
    client.capture(Some(&window_1001()), "foreground").await.unwrap();
    let point = ComputerTarget::Point(ComputerCoordinates { x: 5.0, y: 5.0 });
    client.execute(&ComputerAction::new("click", Operation::Click(point)), "foreground").await.unwrap();
    client.shutdown().await;
    let click = fixture.requests().into_iter().find(|request| request.pointer("/params/name") == Some(&json!("click"))).unwrap();
    click.pointer("/params/arguments/delivery_mode").and_then(Value::as_str).unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_foreground_only_apps_of_this_system_take_input_in_front() {
    assert_eq!(click_delivery(Some(FOREGROUND_ONLY)).await, "foreground");
    assert_eq!(click_delivery(None).await, "background");
}

#[cfg(target_os = "macos")]
const PROTECTED_APP: &str = "com.agilebits.onepassword7";
#[cfg(windows)]
const PROTECTED_APP: &str = "C:\\Program Files\\1Password\\app\\8\\1Password.exe";
#[cfg(all(unix, not(target_os = "macos")))]
const PROTECTED_APP: &str = "1password.desktop";

#[tokio::test(flavor = "multi_thread")]
async fn test_protected_apps_of_this_system_are_never_read() {
    let fixture = Fixture::new();
    fixture.write("finder", PROTECTED_APP);
    let client = fixture.client();

    let error = client.capture(Some(&window_1001()), "protected").await.unwrap_err();

    assert_eq!(error, DriverError::Screen(ScreenDriverError::ProtectedTarget));
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[test]
fn test_upstream_driver_identity_needs_this_systems_pin() {
    let fixture = Fixture::new();
    let executable = fixture.executable();
    let helper = DriverPin::for_this_system(&CUA_DRIVER_PINS).and_then(|pin| Some((pin.helper_name()?, pin.helper?.1)));
    let signed = |signer: &str, sha256: &str| FixedCodeIdentity {
        identities: BTreeMap::from_iter(
            [(resolved_path(&executable), Identity { signer: Some(signer.into()), sha256: sha256.into() })]
                .into_iter()
                .chain(helper.map(|(name, sha256)| {
                    (resolved_path(&fixture.path().join(name)), Identity { signer: None, sha256: sha256.into() })
                })),
        ),
    };
    let Some(pin) = DriverPin::for_this_system(&CUA_DRIVER_PINS) else {
        assert!(!CuaDriverConfiguration::verify_identity(&executable, &signed(WINDOWS_SIGNER, "")));
        return;
    };
    let pinned = pin.binary.1;
    assert!(CuaDriverConfiguration::verify_identity(&executable, &signed(WINDOWS_SIGNER, pinned)));
    assert!(!CuaDriverConfiguration::verify_identity(&executable, &signed(WINDOWS_SIGNER, &"0".repeat(64))));
    assert!(!CuaDriverConfiguration::verify_identity(&executable, &FixedCodeIdentity::default()));
    assert_eq!(
        CuaDriverConfiguration::verify_identity(&executable, &signed("Someone Else, Inc.", pinned)),
        !cfg!(windows),
        "on Windows the Authenticode signer must be Cua"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_an_empty_label_without_a_point_never_becomes_an_untargeted_click() {
    let fixture = Fixture::new();
    let client = fixture.client();
    client.capture(Some(&window_1001()), "empty-label").await.unwrap();
    let target = ComputerTarget::Label { label: String::new(), point: None };

    let error = client.execute(&ComputerAction::new("click", Operation::Click(target)), "empty-label").await.unwrap_err();

    assert_eq!(error, DriverError::Screen(ScreenDriverError::TargetNotFound));
    assert!(!fixture.has_request("\"name\":\"click\""));
    client.shutdown().await;
}

fn pinned_files(executable: &std::path::Path, pin: &DriverPin, binary: &str, helper: Option<&str>) -> FixedCodeIdentity {
    let identity = |signer: Option<&str>, sha256: &str| Identity { signer: signer.map(str::to_owned), sha256: sha256.into() };
    let mut identities = BTreeMap::from([(resolved_path(executable), identity(pin.signer, binary))]);
    if let (Some(name), Some(sha256)) = (pin.helper_name(), helper) {
        identities.insert(resolved_path(&executable.with_file_name(name)), identity(None, sha256));
    }
    FixedCodeIdentity { identities }
}

#[test]
fn a_changed_or_missing_windows_uia_helper_fails_the_cua_driver_pin() {
    let directory = tempfile::tempdir().unwrap();
    let pin = CUA_DRIVER_PINS.iter().find(|pin| pin.os == "windows" && pin.arch == "x86_64").unwrap();
    let executable = directory.path().join("cua-driver.exe");
    let (binary, helper) = (pin.binary.1, pin.helper.unwrap().1);
    assert_eq!(pin.helper_name(), Some("cua-driver-uia.exe"));
    assert!(pin.verify(&executable, &pinned_files(&executable, pin, binary, Some(helper))));
    assert!(!pin.verify(&executable, &pinned_files(&executable, pin, binary, Some(&"0".repeat(64)))));
    assert!(!pin.verify(&executable, &pinned_files(&executable, pin, binary, None)));
}

#[test]
fn a_changed_cua_driver_fails_the_linux_pin() {
    let directory = tempfile::tempdir().unwrap();
    let pin = CUA_DRIVER_PINS.iter().find(|pin| pin.os == "linux" && pin.arch == "x86_64").unwrap();
    let executable = directory.path().join("cua-driver");
    let binary = pin.binary.1;
    assert!(pin.helper.is_none());
    assert!(pin.verify(&executable, &pinned_files(&executable, pin, binary, None)));
    assert!(!pin.verify(&executable, &pinned_files(&executable, pin, &"0".repeat(64), None)));
}

#[tokio::test(flavor = "multi_thread")]
async fn cua_driver_inherits_none_of_perrys_environment() {
    let inherited = "CARGO_MANIFEST_DIR";
    assert!(std::env::var_os(inherited).is_some(), "cargo sets {inherited} for every test process");
    let fixture = Fixture::new();
    let client = fixture.client();
    client.health().await;
    client.shutdown().await;
    let names = std::fs::read_to_string(fixture.path().join("environment")).unwrap();
    let names: Vec<&str> = names.lines().collect();
    assert!(!names.is_empty());
    assert!(!names.contains(&inherited), "{names:?}");
    assert!(!names.iter().any(|name| name.eq_ignore_ascii_case("PATH")), "{names:?}");
}

#[test]
fn fetch_resources_installs_the_pinned_x86_64_builds() {
    let script = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/lab/fetch-resources.sh"),
    )
    .unwrap();
    for pin in CUA_DRIVER_PINS.iter().filter(|pin| pin.arch == "x86_64") {
        assert!(script.contains(pin.asset.replace(pin.version, "$version").as_str()), "{}", pin.asset);
        assert!(script.contains(pin.archive_sha256), "{}", pin.asset);
        assert!(script.contains(pin.binary.1), "{}", pin.asset);
        if let Some((_, helper)) = pin.helper {
            assert!(script.contains(helper), "{}", pin.asset);
        }
    }
    assert!(script.contains(&format!("version={}", CUA_DRIVER_PINS[0].version)));
}
