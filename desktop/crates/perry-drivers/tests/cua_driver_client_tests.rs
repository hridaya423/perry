mod cua_support;

use std::path::Path;
use std::time::{Duration, Instant};

use base64::Engine;
use cua_support::*;
use perry_brain::cancel;
use perry_drivers::cua::client::{CuaClientOptions, CuaDriverClient};
use perry_drivers::cua::configuration::{CuaDriverConfiguration, EXECUTABLE_NAME};
use perry_drivers::cua::window_state::CuaToolOutput;
use perry_drivers::models::computer_action::{ComputerAction, ComputerCoordinates, ComputerTarget, Operation};
use perry_drivers::models::screen::{DriverError, ScreenCodeIdentity, ScreenDriverError, ScreenTargetHint};
use perry_guide::ax_models::{AXSensitivity, Role};
use perry_platform::child_process::kill_group_leader;
use perry_runtimes::execution_plan::{ComputerCommand, Direction, KeyModifier, ScrollUnit, Selector, WindowIdentity};
use serde_json::{Value, json};

fn hint(bundle_id: Option<&str>, process_id: Option<i32>, window_id: Option<i64>, title: Option<&str>) -> ScreenTargetHint {
    ScreenTargetHint {
        bundle_id: bundle_id.map(str::to_owned),
        process_id,
        window_id,
        window_title: title.map(str::to_owned),
    }
}

fn window_1001() -> ScreenTargetHint {
    hint(None, Some(4242), Some(1001), None)
}

fn screen_error(error: DriverError) -> ScreenDriverError {
    match error {
        DriverError::Screen(error) => error,
        DriverError::Cancelled => panic!("expected a screen error, got cancellation"),
    }
}

#[test]
fn test_embedded_environment_disables_upstream_network_operations() {
    let fixture = Fixture::new();
    let configuration = fixture.configuration("dev.perry.Perry");
    let environment = CuaDriverClient::embedded_environment(&configuration);

    assert_eq!(environment.get("CUA_DRIVER_RS_UPDATE_CHECK").map(String::as_str), Some("0"));
    assert_eq!(environment.get("CUA_DRIVER_RS_TELEMETRY_ENABLED").map(String::as_str), Some("0"));
    assert_eq!(environment.get("CUA_DRIVER_PERMISSION_MODE").map(String::as_str), Some("bounded"));
    assert_eq!(
        environment.get("CUA_DRIVER_CAPABILITY_MANIFEST_FILE"),
        Some(&configuration.capability_manifest.to_string_lossy().into_owned())
    );
    assert_eq!(environment.get("CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED").map(String::as_str), Some("1"));
    assert_eq!(environment.get("CUA_DRIVER_WINDOW_CHANGE_TIMEOUT_MS").map(String::as_str), Some("200"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_concurrent_health_calls_share_initialization() {
    let fixture = Fixture::new();
    let client = fixture.client();
    fixture.marker("delay-initialize");

    let first = tokio::spawn({
        let client = client.clone();
        async move { client.health().await }
    });
    fixture.wait_for_request("\"method\":\"initialize\"", 1).await;
    let second = tokio::spawn({
        let client = client.clone();
        async move { client.health().await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    fixture.marker("release-initialize");

    let first_health = first.await.unwrap();
    let second_health = second.await.unwrap();
    assert!(first_health.ready, "{}; requests={:?}", first_health.summary, fixture.request_lines());
    assert!(second_health.ready, "{}; requests={:?}", second_health.summary, fixture.request_lines());

    let lines = fixture.request_lines();
    let notification = lines.iter().position(|line| line.contains("\"method\":\"notifications")).unwrap();
    let check = lines.iter().position(|line| line.contains("\"name\":\"check_permissions\"")).unwrap();
    assert!(notification < check);
    assert_eq!(lines.iter().filter(|line| line.contains("\"method\":\"initialize\"")).count(), 1);
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_large_capture_preserves_every_byte_across_pipe_reads() {
    let fixture = Fixture::new();
    let expected: Vec<u8> = (0..1_048_576usize).map(|i| ((i * 31) ^ (i >> 8)) as u8).collect();
    fixture.write("large-image", &base64::engine::general_purpose::STANDARD.encode(&expected));
    let client = fixture.client();
    for index in 0..3 {
        let capture = client
            .capture(Some(&hint(Some("com.example.Editor"), None, None, Some("Editor - Draft"))), &format!("large-capture-{index}"))
            .await
            .unwrap();
        assert_eq!(capture.screenshot_data, expected);
    }
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_persisted_window_id_must_exist_instead_of_selecting_fallback() {
    let fixture = Fixture::new();
    let client = fixture.client();

    let error = client.capture(Some(&hint(None, Some(4242), Some(9999), Some("Editor - Draft"))), "missing-window").await;
    assert_eq!(screen_error(error.unwrap_err()), ScreenDriverError::NoTargetWindow);

    assert!(client.target("missing-window").is_none());
    assert!(fixture.has_request("\"name\":\"list_windows\""));
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_resolve_target_does_not_request_window_state() {
    let fixture = Fixture::new();
    let client = fixture.client();

    let target = client.resolve_target(Some(&window_1001()), "resolve-only").await.unwrap();

    assert_eq!(target.window_id, 1001);
    assert!(fixture.has_request("\"name\":\"list_windows\""));
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_capture_asks_for_elements_because_the_driver_defaults_to_markdown() {
    let fixture = Fixture::new();
    let client = fixture.client();

    client.capture(Some(&window_1001()), "tree-format").await.unwrap();

    let state_requests: Vec<String> =
        fixture.request_lines().into_iter().filter(|line| line.contains("\"name\":\"get_window_state\"")).collect();
    assert!(!state_requests.is_empty());
    assert!(state_requests.iter().all(|line| line.contains("\"tree_format\":\"elements\"")));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_capture_separates_secure_and_unknown_field_values() {
    let fixture = Fixture::new();
    fixture.write("secure-fields", "");
    let client = fixture.client();

    let capture = client.capture(Some(&window_1001()), "secure-capture").await.unwrap();
    assert_eq!(capture.snapshot_id.as_deref(), Some("snapshot-secure"));
    let snapshot = capture.accessibility_snapshot_model.unwrap();

    let password = snapshot.element("pw").unwrap();
    assert_eq!(password.role, Role::TextField);
    assert_eq!(password.raw_role.as_deref(), Some("AXSecureTextField"));
    assert_eq!(password.sensitivity, AXSensitivity::Secure);
    assert!(password.value.is_none());

    let note = snapshot.element("note").unwrap();
    assert_eq!(note.sensitivity, AXSensitivity::Unknown);
    assert!(note.value.is_none());
    assert!(note.label.is_none());
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_capture_keeps_ordinary_field_values_for_the_agent_but_never_secure_ones() {
    let fixture = Fixture::new();
    fixture.write("secure-fields", "");
    let client = fixture.client();

    let capture = client.capture(Some(&window_1001()), "field-values").await.unwrap();

    assert_eq!(capture.element_details.get("note").and_then(|detail| detail.value.as_deref()), Some("draft text"));
    assert!(capture.element_details.contains_key("pw"));
    assert!(capture.element_details["pw"].value.is_none());
    assert!(capture.accessibility_snapshot_model.as_ref().unwrap().element("note").unwrap().value.is_none());
    assert!(capture.tree_complete);
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_resolved_target_rejects_mismatched_session() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let target = client.resolve_target(Some(&window_1001()), "resolved-session").await.unwrap();

    let error = client.capture_resolved(&target, "different-session", true).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::TargetSessionMismatch);
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_resolved_target_rejects_stale_generation_after_restart() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let target = client.resolve_target(Some(&window_1001()), "stale-target").await.unwrap();
    assert_eq!(target.connection_generation, 0);

    client.shutdown().await;
    let restarted = client.health().await;
    assert!(restarted.ready);
    assert_eq!(fixture.start_count(), 2);

    let error = client.capture_resolved(&target, "stale-target", true).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::ProcessExited);
    assert_eq!(fixture.start_count(), 2);
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_no_restart_client_does_not_restart_after_shutdown() {
    let fixture = Fixture::new();
    let client =
        fixture.client_with(CuaClientOptions { allows_restart: false, ..CuaClientOptions::default() }, "dev.perry.PerryTests");

    assert!(client.health().await.ready);
    assert_eq!(fixture.start_count(), 1);

    client.shutdown().await;
    assert!(!client.health().await.ready);
    assert_eq!(fixture.start_count(), 1);
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_failed_retarget_retires_previous_window_before_another_action() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "retargeted-window";
    client.capture(Some(&window_1001()), session).await.unwrap();

    let error = client.capture(Some(&hint(None, Some(4242), Some(9999), None)), session).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::NoTargetWindow);

    assert!(client.target(session).is_none());
    let action = ComputerAction::from_command(
        "retarget-guard",
        &ComputerCommand::PressKey { key: "Return".into(), modifiers: vec![], target: None },
        None,
    )
    .unwrap();
    let error = client.execute(&action, session).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::TargetNotFound);
    assert!(!fixture.has_request("\"name\":\"press_key\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_window_title_must_exist_instead_of_selecting_fallback() {
    let fixture = Fixture::new();
    let client = fixture.client();

    let error = client.capture(Some(&hint(None, Some(4242), None, Some("Editor - Closed"))), "missing-window-title").await;
    assert_eq!(screen_error(error.unwrap_err()), ScreenDriverError::NoTargetWindow);

    assert!(fixture.has_request("\"name\":\"list_windows\""));
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_capture_rejects_the_host_application_before_reading_its_window() {
    let fixture = Fixture::new();
    let client = fixture.client_with(CuaClientOptions::default(), "com.example.Editor");

    let error = client.capture(Some(&hint(Some("com.example.Editor"), Some(4242), Some(1001), None)), "host-window").await;
    assert_eq!(screen_error(error.unwrap_err()), ScreenDriverError::NoTargetWindow);

    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_bundle_identity_must_match_instead_of_selecting_another_application() {
    let fixture = Fixture::new();
    let client = fixture.client();

    let error = client.capture(Some(&hint(Some("com.example.Other"), Some(4242), Some(1001), None)), "wrong-application").await;
    assert_eq!(screen_error(error.unwrap_err()), ScreenDriverError::NoTargetWindow);

    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_focused_text_insertion_requires_cua_read_back() {
    let fixture = Fixture::new();
    let client = fixture.client();

    let target = client
        .insert_text("Perry verified this", &hint(Some("com.example.Editor"), Some(4242), Some(1001), None), "dictation")
        .await
        .unwrap();

    assert_eq!(target.window_id, 1001);
    assert!(fixture.request_lines().iter().any(|line| {
        line.contains("\"name\":\"type_text\"")
            && line.contains("\"text\":\"Perry verified this\"")
            && line.contains("\"delivery_mode\":\"background\"")
    }));
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_resolved_target_text_insertion_preserves_verified_readback() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "resolved-dictation";
    let target = client.resolve_target(Some(&hint(Some("com.example.Editor"), Some(4242), Some(1001), None)), session).await.unwrap();

    let inserted = client.insert_text_resolved("Perry verified this", &target, session).await.unwrap();

    assert_eq!(inserted, target);
    assert!(fixture.request_lines().iter().any(|line| {
        line.contains("\"name\":\"type_text\"") && line.contains("\"text\":\"Perry verified this\"")
    }));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_resolved_target_text_insertion_rejects_mismatched_session_without_type_text() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let target = client.resolve_target(Some(&window_1001()), "resolved-dictation").await.unwrap();

    let error = client.insert_text_resolved("Must not insert", &target, "different-dictation").await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::TargetSessionMismatch);
    assert!(!fixture.has_request("\"name\":\"type_text\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_resolved_target_text_insertion_rejects_stale_generation_without_type_text() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "stale-dictation";
    let target = client.resolve_target(Some(&window_1001()), session).await.unwrap();
    client.shutdown().await;
    assert!(client.health().await.ready);

    let error = client.insert_text_resolved("Must not insert", &target, session).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::ProcessExited);
    assert!(!fixture.has_request("\"name\":\"type_text\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_focused_text_insertion_fails_closed_when_cua_cannot_verify() {
    let fixture = Fixture::new();
    let client = fixture.client();
    fixture.marker("unverified-type");

    let error = client
        .insert_text("Unverified text", &hint(Some("com.example.Editor"), Some(4242), Some(1001), None), "dictation")
        .await
        .unwrap_err();
    assert!(matches!(screen_error(error), ScreenDriverError::ToolRejected(_)));
    client.shutdown().await;
}

#[test]
fn test_text_insertion_verification_rejects_attempted_and_unverifiable_effects() {
    let output = |structured: Value| CuaToolOutput::new(&json!({ "structuredContent": structured }));
    assert!(!CuaToolOutput::new(&json!({})).effect_confirmed());
    assert!(!output(json!({"effect": "attempted"})).effect_confirmed());
    assert!(!output(json!({"effect": "unverifiable", "verified": false})).effect_confirmed());
    assert!(output(json!({"effect": "confirmed"})).effect_confirmed());
    assert!(output(json!({"verified": true})).effect_confirmed());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_stale_reader_cannot_tear_down_replacement_connection() {
    let fixture = Fixture::new();
    let client = fixture.client();
    fixture.marker("hold-old");

    let initial = client.health().await;
    assert!(initial.ready, "{}; requests={:?}", initial.summary, fixture.request_lines());
    client.shutdown().await;

    fixture.marker("delay-second-check");
    let replacement = tokio::spawn({
        let client = client.clone();
        async move { client.health().await }
    });
    fixture.wait_for_start_count(2).await;
    fixture.wait_for_request("\"name\":\"check_permissions\"", 2).await;

    fixture.marker("exit-old");
    fixture.wait_for_marker("old-exited").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    fixture.marker("release-second-check");

    let result = replacement.await.unwrap();
    assert!(result.ready, "{}; requests={:?}", result.summary, fixture.request_lines());
    assert_eq!(fixture.start_count(), 2);
    let capture = client
        .capture(Some(&hint(Some("com.example.Editor"), Some(4242), Some(1001), None)), "replacement")
        .await
        .unwrap();
    assert_eq!(capture.target.connection_generation, 1);
    client.shutdown().await;
}

struct Bundle {
    host: std::path::PathBuf,
    resources: std::path::PathBuf,
}

impl Bundle {
    fn driver(&self) -> std::path::PathBuf {
        self.resources.join("CuaDriver").join("bin").join(EXECUTABLE_NAME)
    }

    fn manifest(&self) -> std::path::PathBuf {
        self.resources.join("CuaDriver").join("capabilities.yaml")
    }
}

fn make_bundle_fixture(fixture: &Fixture) -> Bundle {
    let host = fixture.path().join("Perry");
    let resources = host.join("resources");
    std::fs::create_dir_all(resources.join("CuaDriver").join("bin")).unwrap();
    std::fs::write(resources.join("CuaDriver").join("capabilities.yaml"), "capabilities").unwrap();
    let bundle = Bundle { host, resources };
    std::fs::copy(fixture.executable(), bundle.driver()).unwrap();
    bundle
}

fn discover_bundled_fixture(
    bundle: &Bundle,
    host_identity: ScreenCodeIdentity,
    driver_identity: ScreenCodeIdentity,
    helper_identity: Option<ScreenCodeIdentity>,
    upstream: bool,
) -> Option<CuaDriverConfiguration> {
    let host = perry_drivers::models::screen::resolved_path(&bundle.host);
    let driver = perry_drivers::models::screen::resolved_path(&bundle.driver());
    let helper = driver.with_file_name("cua-driver-uia.exe");
    CuaDriverConfiguration::discover(&bundle.host, &bundle.resources, None, &|_| upstream, &|path: &Path| {
        let path = perry_drivers::models::screen::resolved_path(path);
        if path == host {
            Some(host_identity.clone())
        } else if path == driver {
            Some(driver_identity.clone())
        } else if path == helper {
            helper_identity.clone()
        } else {
            None
        }
    })
}

fn signed(identifier: &str, team: &str) -> ScreenCodeIdentity {
    ScreenCodeIdentity::Signed { identifier: identifier.into(), team_identifier: team.into() }
}

#[test]
fn test_bundled_upstream_fixture_remains_available_for_unsigned_host() {
    let fixture = Fixture::new();
    let bundle = make_bundle_fixture(&fixture);
    let configuration = discover_bundled_fixture(
        &bundle,
        ScreenCodeIdentity::UnsignedOrAdHoc,
        ScreenCodeIdentity::UnsignedOrAdHoc,
        None,
        true,
    );

    assert!(configuration.is_some());
}

#[test]
fn test_bundled_re_signed_fixture_requires_matching_developer_id_team_and_identifier() {
    let fixture = Fixture::new();
    let bundle = make_bundle_fixture(&fixture);
    let release_team = "PERRYRELEASE";
    let host_identity = signed("dev.perry.Perry", release_team);
    let driver_identity = signed("cua-driver", release_team);
    let helper = Some(signed("cua-driver-uia", release_team));

    assert!(discover_bundled_fixture(&bundle, host_identity.clone(), driver_identity.clone(), helper.clone(), false).is_some());
    assert_eq!(
        discover_bundled_fixture(&bundle, host_identity.clone(), driver_identity.clone(), Some(signed("cua-driver-uia", "OTHERTEAM")), false)
            .is_some(),
        !cfg!(windows),
        "on Windows the UI Automation helper beside a re-signed driver must be signed by the host's team too"
    );

    let rejected = [
        ("different team", host_identity.clone(), signed("cua-driver", "OTHERTEAM")),
        ("different identifier", host_identity.clone(), signed("other-driver", release_team)),
        ("ad hoc host", ScreenCodeIdentity::UnsignedOrAdHoc, driver_identity.clone()),
        ("ad hoc driver", host_identity.clone(), ScreenCodeIdentity::UnsignedOrAdHoc),
    ];
    for (name, host, driver) in rejected {
        assert!(discover_bundled_fixture(&bundle, host, driver, helper.clone(), false).is_none(), "{name}");
    }
}

fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link)
    }
}

#[test]
fn test_bundled_fixture_rejects_symlink_escaping_host() {
    let fixture = Fixture::new();
    let bundle = make_bundle_fixture(&fixture);
    let escaped = fixture.path().join("outside-cua-driver");
    std::fs::write(&escaped, [1u8]).unwrap();
    std::fs::remove_file(bundle.driver()).unwrap();
    if let Err(error) = symlink(&escaped, &bundle.driver()) {
        if !cfg!(windows) {
            panic!("{error}");
        }
        std::fs::copy(&escaped, bundle.driver()).unwrap();
        assert!(CuaDriverConfiguration::bundled_driver_is_allowed(&bundle.driver(), &bundle.host, true, None, None));
        assert!(!CuaDriverConfiguration::bundled_driver_is_allowed(&escaped, &bundle.host, true, None, None));
        return;
    }

    let allowed = CuaDriverConfiguration::bundled_driver_is_allowed(&bundle.driver(), &bundle.host, true, None, None);
    assert!(!allowed);
}

#[test]
fn test_discovery_rejects_manifest_symlink_escaping_host() {
    let fixture = Fixture::new();
    let bundle = make_bundle_fixture(&fixture);
    let external = fixture.path().join("outside-capabilities.yaml");
    std::fs::write(&external, "external capabilities").unwrap();
    std::fs::remove_file(bundle.manifest()).unwrap();
    if let Err(error) = symlink(&external, &bundle.manifest()) {
        if !cfg!(windows) {
            panic!("{error}");
        }
        return;
    }
    let configuration = CuaDriverConfiguration::discover(&bundle.host, &bundle.resources, None, &|_| true, &|_| None);
    assert!(configuration.is_none(), "An external manifest must disable the bundled driver");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_explicit_nil_configuration_remains_unavailable() {
    let fixture = Fixture::new();
    let health = CuaDriverClient::new(None, CuaClientOptions::default()).health().await;

    assert!(!health.ready);
    assert_eq!(health.summary, "Screen control isn’t available. Reinstall Perry.");
    assert!(!fixture.exists("starts"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_malformed_computer_action_does_not_reach_the_driver() {
    let fixture = Fixture::new();
    let client = fixture.client();

    let error = ComputerAction::from_command(
        "invalid-drag",
        &ComputerCommand::Drag {
            from: Selector::AccessibilityId("s1".into()),
            to: Selector::WindowPixels { x: 3.0, y: 4.0 },
            duration_milliseconds: 250,
            steps: 12,
        },
        None,
    )
    .unwrap_err();
    assert_eq!(error, ScreenDriverError::TargetNotFound);

    assert!(!fixture.exists("starts"));
    assert!(!fixture.exists("requests.log"));
    client.shutdown().await;
}

fn arguments_of(fixture: &Fixture, tool: &str, last: bool) -> serde_json::Map<String, Value> {
    let requests = fixture.requests();
    let mut matching = requests
        .iter()
        .filter_map(|request| request.get("params"))
        .filter(|params| params.get("name").and_then(Value::as_str) == Some(tool));
    let params = if last { matching.next_back() } else { matching.next() };
    params.and_then(|params| params.get("arguments")).and_then(Value::as_object).cloned().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_computer_actions_preserve_typed_values_and_exact_window_on_the_wire() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "typed-actions";
    client.capture(Some(&window_1001()), session).await.unwrap();
    let point = Selector::WindowPixels { x: 12.5, y: 20.25 };
    let cases = vec![
        (ComputerCommand::Click(point.clone()), "click"),
        (ComputerCommand::RightClick(point.clone()), "right_click"),
        (ComputerCommand::DoubleClick(point.clone()), "double_click"),
        (ComputerCommand::TypeText { text: "  exact text\n".into(), target: point.clone() }, "type_text"),
        (ComputerCommand::Scroll { direction: Direction::Down, amount: 7, unit: ScrollUnit::Line, target: None }, "scroll"),
        (
            ComputerCommand::PressKey {
                key: "Return".into(),
                modifiers: vec![KeyModifier::Shift, KeyModifier::Command],
                target: None,
            },
            "press_key",
        ),
        (
            ComputerCommand::Hotkey { key: "s".into(), modifiers: vec![KeyModifier::Command, KeyModifier::Shift], target: None },
            "hotkey",
        ),
        (
            ComputerCommand::Drag {
                from: Selector::WindowPixels { x: 1.5, y: 2.0 },
                to: Selector::WindowPixels { x: 30.0, y: 40.0 },
                duration_milliseconds: 250,
                steps: 12,
            },
            "drag",
        ),
    ];
    for (command, name) in &cases {
        let action = ComputerAction::from_command(*name, command, None).unwrap();
        let result = client.execute(&action, session).await.unwrap();
        assert!(result.success);
        assert_eq!(result.step_id, *name);
    }
    for (_, name) in &cases {
        let arguments = arguments_of(&fixture, name, false);
        assert_eq!(arguments["pid"].as_i64(), Some(4242), "{name}");
        assert_eq!(arguments["window_id"].as_i64(), Some(1001), "{name}");
        assert_eq!(arguments["session"].as_str(), Some(session), "{name}");
        assert_eq!(arguments["delivery_mode"].as_str(), Some("background"), "{name}");
        match *name {
            "click" | "right_click" | "double_click" | "type_text" => {
                assert_eq!(arguments["x"].as_f64(), Some(12.5));
                assert_eq!(arguments["y"].as_f64(), Some(20.25));
                if *name == "type_text" {
                    assert_eq!(arguments["text"].as_str(), Some("  exact text\n"));
                }
            }
            "scroll" => {
                assert_eq!(arguments["direction"].as_str(), Some("down"));
                assert_eq!(arguments["amount"].as_i64(), Some(7));
            }
            "press_key" => {
                assert_eq!(arguments["key"].as_str(), Some("return"));
                assert_eq!(arguments["modifiers"], json!(["shift", "cmd"]));
            }
            "hotkey" => assert_eq!(arguments["keys"], json!(["cmd", "shift", "s"])),
            "drag" => {
                assert_eq!(arguments["from_x"].as_f64(), Some(1.5));
                assert_eq!(arguments["to_y"].as_f64(), Some(40.0));
                assert_eq!(arguments["duration_ms"].as_i64(), Some(250));
                assert_eq!(arguments["steps"].as_i64(), Some(12));
            }
            other => panic!("Missing wire assertion for {other}"),
        }
    }
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_keyboard_actions_keep_their_supplied_element_target() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "targeted-keys";
    client.capture(Some(&window_1001()), session).await.unwrap();
    let element = Some(Selector::AccessibilityId("s1".into()));
    for (command, tool) in [
        (ComputerCommand::PressKey { key: "Return".into(), modifiers: vec![], target: element.clone() }, "press_key"),
        (ComputerCommand::Hotkey { key: "s".into(), modifiers: vec![KeyModifier::Command], target: element.clone() }, "hotkey"),
    ] {
        client.execute(&ComputerAction::from_command(tool, &command, None).unwrap(), session).await.unwrap();
        let arguments = arguments_of(&fixture, tool, true);
        assert_eq!(arguments["element_token"].as_str(), Some("s1"), "{tool}");
        assert_eq!(arguments["window_id"].as_i64(), Some(1001), "{tool}");
    }
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_click_on_unmatched_label_uses_the_observed_point() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "unmatched-label";
    client.capture(Some(&window_1001()), session).await.unwrap();
    let target = ComputerTarget::Label {
        label: "Cedar review\nNoor owns the venue checklist.".into(),
        point: Some(ComputerCoordinates { x: 40.0, y: 60.0 }),
    };
    client.execute(&ComputerAction::new("text-area", Operation::Click(target)), session).await.unwrap();
    let click = fixture.request_lines().into_iter().rev().find(|line| line.contains("\"name\":\"click\"")).unwrap();
    assert!(click.contains("\"x\":40"), "{click}");
    assert!(!click.contains("element_token"), "{click}");
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_only_a_foreground_client_retries_refused_background_input_in_the_foreground() {
    let fixture = Fixture::new();
    fixture.write("refuse-background", "");
    let point = ComputerTarget::Point(ComputerCoordinates { x: 5.0, y: 5.0 });
    for allowed in [false, true] {
        let client = fixture.client_with(
            CuaClientOptions { allows_foreground_input: allowed, ..CuaClientOptions::default() },
            "dev.perry.PerryTests",
        );
        let session = format!("focus-{allowed}");
        client.capture(Some(&window_1001()), &session).await.unwrap();
        match client.execute(&ComputerAction::new("click", Operation::Click(point.clone())), &session).await {
            Ok(_) => assert!(allowed, "A background client must not take focus"),
            Err(error) => assert!(!allowed, "{error}"),
        }
        client.shutdown().await;
    }
    assert_eq!(fixture.request_lines().iter().filter(|line| line.contains("\"delivery_mode\":\"foreground\"")).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_only_a_foreground_client_sends_finder_input_in_the_foreground() {
    let fixture = Fixture::new();
    fixture.write("finder", "");
    let point = ComputerTarget::Point(ComputerCoordinates { x: 5.0, y: 5.0 });
    for allowed in [false, true] {
        let client = fixture.client_with(
            CuaClientOptions { allows_foreground_input: allowed, ..CuaClientOptions::default() },
            "dev.perry.PerryTests",
        );
        let session = format!("finder-{allowed}");
        client.capture(Some(&window_1001()), &session).await.unwrap();
        client.execute(&ComputerAction::new("click", Operation::Click(point.clone())), &session).await.unwrap();
        client.shutdown().await;
    }
    let clicks: Vec<String> =
        fixture.request_lines().into_iter().filter(|line| line.contains("\"name\":\"click\"")).collect();
    assert_eq!(clicks.iter().filter(|line| line.contains("\"delivery_mode\":\"background\"")).count(), 1);
    assert_eq!(clicks.iter().filter(|line| line.contains("\"delivery_mode\":\"foreground\"")).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_current_snapshot_element_acts_by_token_without_requerying() {
    let fixture = Fixture::new();
    fixture.write("snapshot-tokens", "");
    let client = fixture.client();
    let session = "snapshot-token";
    client.capture(Some(&window_1001()), session).await.unwrap();
    let area = ComputerTarget::Element {
        id: "s0001:4".into(),
        label: None,
        point: Some(ComputerCoordinates { x: 50.0, y: 50.0 }),
    };
    let operation = Operation::PressKey { key: "end".into(), modifiers: Some(vec![]), target: Some(area) };
    client.execute(&ComputerAction::new("key", operation), session).await.unwrap();
    let lines = fixture.request_lines();
    assert_eq!(lines.iter().filter(|line| line.contains("\"name\":\"get_window_state\"")).count(), 1);
    assert!(lines.iter().any(|line| line.contains("\"name\":\"press_key\"") && line.contains("\"element_token\":\"s0001:4\"")));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_unknown_element_cannot_become_an_untargeted_keyboard_action() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "unknown-element";
    client.capture(Some(&window_1001()), session).await.unwrap();
    let action = ComputerAction::from_command(
        "missing-control",
        &ComputerCommand::PressKey {
            key: "Return".into(),
            modifiers: vec![],
            target: Some(Selector::AccessibilityId("missing-control".into())),
        },
        None,
    )
    .unwrap();
    let error = client.execute(&action, session).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::TargetNotFound);
    assert!(!fixture.has_request("\"name\":\"press_key\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_action_refuses_window_identity_the_plan_was_not_bound_to() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "identity-guard";
    let target = client.capture(Some(&window_1001()), session).await.unwrap().target;
    let click = ComputerCommand::Click(Selector::WindowPixels { x: 10.0, y: 10.0 });
    let matching =
        WindowIdentity::new(target.bundle_id.clone(), target.process_id, target.window_id as u32, target.connection_generation);
    client.execute(&ComputerAction::from_command("same-window", &click, Some(matching)).unwrap(), session).await.unwrap();

    let other = WindowIdentity::new(
        target.bundle_id.clone(),
        target.process_id,
        target.window_id as u32 + 500,
        target.connection_generation,
    );
    let error =
        client.execute(&ComputerAction::from_command("other-window", &click, Some(other)).unwrap(), session).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::TargetMismatch);
    let clicks = fixture.request_lines().iter().filter(|line| line.contains("\"name\":\"click\"")).count();
    assert_eq!(clicks, 1, "the mismatched action must not reach the driver");
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_late_response_does_not_replay_action() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "cancelled-action";
    client.capture(Some(&window_1001()), session).await.unwrap();
    fixture.marker("delay-action");
    let requester = cancel::spawn({
        let client = client.clone();
        async move { client.execute(&click_action("cancelled"), session).await }
    });
    fixture.wait_for_marker("action-delayed").await;
    requester.cancel();
    let outcome = tokio::time::timeout(Duration::from_millis(500), requester.join())
        .await
        .expect("cancelled requester completes")
        .unwrap();
    fixture.marker("release-action");
    assert_eq!(outcome.unwrap_err(), DriverError::Cancelled, "cancelled action completed");

    fixture.wait_for_marker("late-response").await;
    let second = client.execute(&click_action("after-cancel"), session).await.unwrap();
    assert_eq!(second.step_id, "after-cancel");
    assert_eq!(fixture.request_lines().iter().filter(|line| line.contains("\"name\":\"click\"")).count(), 2);
    client.shutdown().await;
}

const SHORT_TIMEOUT: Duration = Duration::from_secs(2);

#[tokio::test(flavor = "multi_thread")]
async fn test_no_restart_timeout_retires_client_and_rejects_later_actions() {
    let fixture = Fixture::new();
    let client = fixture.client_with(
        CuaClientOptions { allows_restart: false, request_timeout: SHORT_TIMEOUT, ..CuaClientOptions::default() },
        "dev.perry.PerryTests",
    );
    let session = "timeout-retirement";
    client.capture(Some(&window_1001()), session).await.unwrap();
    fixture.marker("delay-action");
    let requester = tokio::spawn({
        let client = client.clone();
        async move { client.execute(&click_action("timed-out"), session).await }
    });
    let pid = fixture.process_id(1);

    fixture.wait_for_marker("action-delayed").await;
    let outcome = tokio::time::timeout(SHORT_TIMEOUT + Duration::from_secs(2), requester)
        .await
        .expect("timed out requester did not finish")
        .unwrap();
    assert_eq!(outcome.unwrap_err(), DriverError::Screen(ScreenDriverError::RequestTimedOut));

    assert!(!client.health().await.ready);
    let error = client.execute(&click_action("after-timeout"), session).await.unwrap_err();
    assert_eq!(screen_error(error), ScreenDriverError::ProcessExited);
    assert_eq!(fixture.start_count(), 1);
    fixture.marker("release-action");
    terminate_test_owned_process(pid);
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_restartable_timeout_retires_wedged_driver_and_respawns() {
    let fixture = Fixture::new();
    let client = fixture.client_with(
        CuaClientOptions { request_timeout: SHORT_TIMEOUT, ..CuaClientOptions::default() },
        "dev.perry.PerryTests",
    );
    let session = "timeout-respawn";
    client.capture(Some(&window_1001()), session).await.unwrap();
    fixture.wait_for_start_count(1).await;
    let wedged = fixture.process_id(1);
    fixture.marker("delay-action");
    let requester = tokio::spawn({
        let client = client.clone();
        async move { client.execute(&click_action("timed-out"), session).await }
    });

    fixture.wait_for_marker("action-delayed").await;
    let outcome = tokio::time::timeout(SHORT_TIMEOUT + Duration::from_secs(2), requester)
        .await
        .expect("timed out requester did not finish")
        .unwrap();
    assert_eq!(outcome.unwrap_err(), DriverError::Screen(ScreenDriverError::RequestTimedOut));

    std::fs::remove_file(fixture.path().join("delay-action")).unwrap();
    fixture.marker("release-action");
    let recovered = client.execute(&click_action("after-timeout"), session).await;
    assert!(recovered.as_ref().is_ok_and(|result| result.success), "recovery execute failed: {recovered:?}");
    fixture.wait_for_start_count(2).await;
    let respawned = fixture.process_id(2);
    assert_ne!(respawned, wedged);
    assert!(
        wait_for_process_exit(wedged, Duration::from_secs(2)).await,
        "timed-out request left wedged driver {wedged} alive"
    );
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_pre_cancelled_action_does_not_start_driver() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let outcome = pre_cancelled(client.execute(&click_action("pre-cancelled"), "pre-cancelled")).await;
    assert_eq!(outcome.unwrap_err(), DriverError::Cancelled, "pre-cancelled action completed");
    assert_eq!(fixture.start_count(), 0);
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_worker_retirement_stops_delayed_worker_within500_milliseconds() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let session = "retiring-delayed-worker";
    client.capture(Some(&window_1001()), session).await.unwrap();
    fixture.marker("delay-action");
    let requester = tokio::spawn({
        let client = client.clone();
        async move { client.execute(&click_action("delayed-retire"), session).await }
    });

    fixture.wait_for_marker("action-delayed").await;
    let pid = fixture.process_id(1);
    assert!(!fixture.exists("release-action"));
    let started = Instant::now();
    retire_within_deadline(&client, false).await.unwrap();
    assert!(started.elapsed() <= Duration::from_millis(500), "{:?}", started.elapsed());
    assert!(process_has_exited(pid), "retirement returned while delayed worker {pid} was still alive");
    requester.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn test_worker_retirement_does_not_interrupt_another_client() {
    let fixture = Fixture::new();
    let client_a = fixture.client();
    let client_b = fixture.client();
    let session_a = "retiring-client-a";
    let session_b = "retiring-client-b";

    client_a.capture(Some(&window_1001()), session_a).await.unwrap();
    fixture.wait_for_start_count(1).await;
    client_b.capture(Some(&window_1001()), session_b).await.unwrap();
    fixture.wait_for_start_count(2).await;
    let pid_a = fixture.process_id(1);
    let pid_b = fixture.process_id(2);
    fixture.marker("delay-action");
    let requester_a = tokio::spawn({
        let client = client_a.clone();
        async move { client.execute(&click_action("client-a-delayed"), session_a).await }
    });

    fixture.wait_for_marker("action-delayed").await;
    let started = Instant::now();
    retire_within_deadline(&client_a, false).await.unwrap();
    assert!(started.elapsed() <= Duration::from_millis(500), "{:?}", started.elapsed());
    assert!(process_has_exited(pid_a), "retirement returned while client A worker {pid_a} was still alive");

    let result_b = client_b.execute(&click_action("client-b-action"), session_b).await.unwrap();
    assert!(result_b.success);
    assert!(!process_has_exited(pid_b), "retirement interrupted client B worker {pid_b}");
    requester_a.abort();
    client_b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_retired_client_cannot_restart_after_reload() {
    let fixture = Fixture::new();
    let client = fixture.client();
    assert!(client.health().await.ready);
    retire_within_deadline(&client, false).await.unwrap();
    let pid = fixture.process_id(1);
    assert!(process_has_exited(pid));
    let requests = fixture.request_lines();

    assert!(!client.health().await.ready);
    assert!(matches!(
        client.capture(Some(&window_1001()), "retired").await,
        Err(DriverError::Screen(_))
    ));
    client.reload_configuration().await;
    assert!(!client.health().await.ready);
    retire_within_deadline(&client, false).await.unwrap();
    assert_eq!(fixture.start_count(), 1);
    assert_eq!(fixture.request_lines(), requests);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_retirement_during_initialization_stops_worker_and_completes_waiter() {
    let fixture = Fixture::new();
    let client = fixture.client();
    fixture.marker("delay-initialize");
    let health = tokio::spawn({
        let client = client.clone();
        async move { client.health().await }
    });
    fixture.wait_for_request("\"method\":\"initialize\"", 1).await;
    let pid = fixture.process_id(1);
    let started = Instant::now();
    retire_within_deadline(&client, false).await.unwrap();
    assert!(started.elapsed() <= Duration::from_millis(500), "{:?}", started.elapsed());
    assert!(process_has_exited(pid));
    let health = tokio::time::timeout(Duration::from_millis(500), health)
        .await
        .expect("initialization waiter completed")
        .unwrap();
    assert!(!health.ready);
    assert_eq!(fixture.start_count(), 1);
    assert!(!fixture.has_request("\"name\":\"check_permissions\""));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_retirement_retains_ownership_after_shutdown_detaches_connection() {
    let fixture = Fixture::new();
    let client = fixture.client();
    fixture.marker("hold-old");
    assert!(client.health().await.ready);
    let pid = fixture.process_id(1);
    client.shutdown().await;

    let started = Instant::now();
    retire_within_deadline(&client, true).await.unwrap();
    assert!(started.elapsed() <= Duration::from_millis(500), "{:?}", started.elapsed());
    assert!(process_has_exited(pid));
    assert_eq!(fixture.start_count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_retirement_waits_for_child_after_parent_exits() {
    let fixture = Fixture::new();
    let client = fixture.client();
    fixture.marker("child-worker");
    assert!(client.health().await.ready);
    fixture.wait_for_marker("pid-99").await;
    let parent = fixture.process_id(1);
    let child = fixture.process_id(99);
    if cfg!(unix) {
        assert_eq!(kill_group_leader(parent).unwrap(), Some(parent));
        assert_eq!(kill_group_leader(child).unwrap(), Some(parent));
    }
    let started = Instant::now();
    retire_within_deadline(&client, false).await.unwrap();
    assert!(started.elapsed() <= Duration::from_millis(500), "{:?}", started.elapsed());
    assert!(process_has_exited(parent));
    assert!(process_has_exited(child));
}

#[tokio::test(flavor = "multi_thread")]
async fn shell_window_of_this_system_is_never_a_target() {
    let fixture = Fixture::new();
    fixture.marker("shell-window");
    let client = fixture.client();
    let shell_pid = Some(777);
    assert_eq!(
        screen_error(client.resolve_target(Some(&hint(None, shell_pid, None, None)), "shell").await.unwrap_err()),
        ScreenDriverError::NoTargetWindow,
        "the desktop shell's window must not be a target"
    );
    let target = client.resolve_target(None, "no-hint").await.unwrap();
    assert_eq!(target.window_id, 1001, "the front full-screen shell window must not win the default pick");
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn protected_app_of_this_system_is_never_read_or_used() {
    let fixture = Fixture::new();
    let password_manager = if cfg!(windows) {
        "1Password.exe"
    } else if cfg!(target_os = "macos") {
        "com.agilebits.onepassword7"
    } else {
        "1password.desktop"
    };
    fixture.write("finder", password_manager);
    let client = fixture.client();
    assert_eq!(
        screen_error(client.capture(Some(&window_1001()), "protected").await.unwrap_err()),
        ScreenDriverError::ProtectedTarget
    );
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ordinary_apps_window_titled_bank_sign_in_is_never_read() {
    let fixture = Fixture::new();
    fixture.write("window-title", "Bank sign in");
    let client = fixture.client();
    assert_eq!(
        screen_error(client.capture(Some(&window_1001()), "bank-title").await.unwrap_err()),
        ScreenDriverError::ProtectedTarget
    );
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_whose_title_turned_protected_after_it_was_resolved_is_refused() {
    let fixture = Fixture::new();
    let client = fixture.client();
    let target = client.resolve_target(Some(&window_1001()), "bank-later").await.unwrap();
    fixture.write("window-title", "Payment - Editor");
    assert_eq!(
        screen_error(client.capture_resolved(&target, "bank-later", true).await.unwrap_err()),
        ScreenDriverError::ProtectedTarget
    );
    assert_eq!(
        screen_error(client.insert_text_resolved("4111 1111", &target, "bank-later").await.unwrap_err()),
        ScreenDriverError::ProtectedTarget
    );
    assert!(!fixture.has_request("\"name\":\"get_window_state\""));
    assert!(!fixture.has_request("\"name\":\"type_text\""));
    client.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_windows_password_box_reported_by_is_password_is_secure_whatever_its_role() {
    let fixture = Fixture::new();
    fixture.write(
        "elements.json",
        r#"[{"element_token": "pw", "role": "Edit", "is_password": true, "label": "secret", "value": "hunter2",
             "frame": {"x": 20, "y": 60, "width": 160, "height": 24}}]"#,
    );
    let client = fixture.client();

    let capture = client.capture(Some(&window_1001()), "is-password").await.unwrap();

    let snapshot = capture.accessibility_snapshot_model.unwrap();
    assert_eq!(snapshot.element("pw").unwrap().sensitivity, AXSensitivity::Secure);
    assert!(capture.element_details["pw"].value.is_none());
    assert!(client.shows_password_field(&capture.target, "is-password").await.unwrap());
    client.shutdown().await;
}
