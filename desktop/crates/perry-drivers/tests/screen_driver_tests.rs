mod cua_support;

use std::collections::HashSet;
use std::sync::Arc;

use cua_support::Fixture;
use perry_drivers::ScreenWorker;
use perry_drivers::cua::client::{CuaDriverClient, secure_field_needs_the_user};
use perry_drivers::models::computer_action::{ComputerAction, ComputerTarget, Operation};
use perry_drivers::models::screen::{ScreenDriverError, ScreenTargetHint, ScreenWorkerError, ScreenWorkerScope};
use perry_drivers::worker::ScreenWorkerService;

fn window_1001() -> ScreenTargetHint {
    ScreenTargetHint { bundle_id: None, process_id: Some(4242), window_id: Some(1001), window_title: None }
}

fn service(fixture: &Fixture) -> ScreenWorkerService {
    let configuration = fixture.configuration("dev.perry.PerryTests");
    ScreenWorkerService::new(Arc::new(move |options| CuaDriverClient::new(Some(configuration.clone()), options)))
}

fn type_text(text: &str) -> ComputerAction {
    ComputerAction::new("type", Operation::TypeText { text: text.into(), target: None })
}

fn set_value(text: &str) -> ComputerAction {
    ComputerAction::new(
        "set",
        Operation::SetValue { value: text.into(), target: ComputerTarget::Label { label: "Password".into(), point: None } },
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn cua_types_into_no_window_that_shows_a_password_field() {
    let fixture = Fixture::new();
    fixture.write("secure-fields", "password text");
    fixture.marker("password-flag");
    let service = service(&fixture);
    let refused = service
        .with_worker(ScreenWorkerScope::Foreground, HashSet::new(), |worker| async move {
            worker.capture(Some(&window_1001()), false).await?;
            worker.insert_text("hunter2", &window_1001()).await
        })
        .await;
    assert_eq!(refused.unwrap_err(), ScreenWorkerError::Driver(secure_field_needs_the_user()));
    assert!(!fixture.has_request("\"name\":\"type_text\""));

    std::fs::remove_file(fixture.path().join("secure-fields")).unwrap();
    let typed = service
        .with_worker(ScreenWorkerScope::Foreground, HashSet::new(), |worker| async move {
            worker.insert_text("hello", &window_1001()).await
        })
        .await;
    assert_eq!(typed.unwrap().window_id, 1001);
    assert!(fixture.has_request("\"name\":\"type_text\""));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_step_that_types_or_sets_a_value_is_refused_in_a_window_with_a_password_field() {
    for action in [type_text("hunter2"), set_value("hunter2")] {
        let fixture = Fixture::new();
        fixture.write("secure-fields", "password text");
        fixture.marker("password-flag");
        let service = service(&fixture);
        let refused = service
            .with_worker(ScreenWorkerScope::Foreground, HashSet::new(), |worker| async move {
                worker.capture(Some(&window_1001()), false).await?;
                worker.execute(&action).await
            })
            .await;
        assert_eq!(refused.unwrap_err(), ScreenWorkerError::Driver(secure_field_needs_the_user()));
        assert!(!fixture.has_request("\"name\":\"type_text\""), "{:?}", fixture.request_lines());
        assert!(!fixture.has_request("\"name\":\"set_value\""), "{:?}", fixture.request_lines());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_driver_screen_control_says_so_plainly() {
    let service = ScreenWorkerService::new(Arc::new(|options| CuaDriverClient::new(None, options)));
    let health = service.health().await;
    assert!(!health.ready);
    assert_eq!(health.summary, "Screen control isn’t available. Reinstall Perry.");
    let captured = service
        .with_worker(ScreenWorkerScope::Foreground, HashSet::new(), |worker| async move {
            worker.capture(Some(&window_1001()), true).await
        })
        .await;
    assert_eq!(captured.unwrap_err(), ScreenWorkerError::Driver(ScreenDriverError::Unavailable));
}
