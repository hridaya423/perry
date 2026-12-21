mod integrations_support;

use std::sync::Arc;

use integrations_support::{ScriptedTransport, catalog, keychain, permissions, platform_coordinator};
use perry_brain::json_value::JsonValue;
use perry_brain::tools::integration_tools::IntegrationBackend;
use perry_engine::agent::integration_adapter::AppIntegrationBackend;
use perry_engine::integrations::catalog;
use perry_engine::integrations::client::{RemoteIntegrationClient, RemoteIntegrationError};
use perry_engine::integrations::oauth_credentials::{INTEGRATIONS_SERVICE, OAuthCredentialStore};
use perry_engine::integrations::system_calendar::SystemCalendar;
use perry_platform::calendar::CalendarAccess;
use perry_platform::testing::calendar::FixedCalendar;

fn backend(transport: &ScriptedTransport) -> AppIntegrationBackend {
    let store = permissions();
    AppIntegrationBackend {
        client: Arc::new(RemoteIntegrationClient::new(
            keychain(INTEGRATIONS_SERVICE).0,
            Some(transport.transport()),
            store.clone(),
        )),
        oauth: Arc::new(platform_coordinator(OAuthCredentialStore::new(keychain(INTEGRATIONS_SERVICE).0))),
        permission_store: store,
        calendar: Arc::new(SystemCalendar::new(Arc::new(FixedCalendar::new(
            CalendarAccess::Granted,
            true,
            Some(Vec::new()),
        )))),
    }
}

fn arguments(entries: &[(&str, &str)]) -> JsonValue {
    JsonValue::object(entries.iter().map(|(key, value)| (*key, JsonValue::string(*value))))
}

#[tokio::test]
async fn services_list_every_catalog_app_with_its_reads_and_writes_then_the_calendar() {
    let services = backend(&ScriptedTransport::unreachable()).services().await.unwrap();
    let ids: Vec<&str> = services.iter().map(|service| service.id.as_str()).collect();
    let mut expected: Vec<String> = catalog::catalog().iter().map(|definition| definition.id().to_owned()).collect();
    expected.push("apple-calendar".into());
    assert_eq!(ids, expected);
    assert!(services.iter().all(|service| !service.connected || service.id == "apple-calendar"));
    let calendar = services.last().unwrap();
    assert!(calendar.connected);
    assert!(!calendar.write_enabled);
    let slack = services.iter().find(|service| service.id == "slack").unwrap();
    let send = slack.operations.iter().find(|operation| operation.name == "slack.sendMessage").unwrap();
    assert!(send.is_write);
    assert_eq!(send.description, "Write: slack.sendMessage");
    let definition = catalog("slack");
    let reads = slack.operations.iter().filter(|operation| !operation.is_write).count();
    assert_eq!(reads, definition.quick_actions.len());
}

#[tokio::test]
async fn unknown_services_and_operations_are_refused() {
    let transport = ScriptedTransport::unreachable();
    let backend = backend(&transport);
    let unknown = backend.perform("nowhere", "read", JsonValue::empty_object()).await.unwrap_err();
    assert_eq!(unknown.to_string(), "integrations: unknown service \"nowhere\"");
    let operation = backend.perform("slack", "delete", JsonValue::empty_object()).await.unwrap_err();
    assert_eq!(operation.to_string(), "integrations: slack has no operation \"delete\"");
    let calendar = backend.perform("apple-calendar", "delete", JsonValue::empty_object()).await.unwrap_err();
    assert_eq!(calendar.to_string(), "integrations: apple-calendar has no operation \"delete\"");
    assert!(transport.all().is_empty());
}

#[tokio::test]
async fn writes_need_every_argument_and_enabled_writes_before_any_request() {
    let transport = ScriptedTransport::always(200, "{}");
    let backend = backend(&transport);
    let missing = backend.perform("slack", "slack.sendMessage", arguments(&[("channel", "C1")])).await.unwrap_err();
    assert_eq!(missing.to_string(), "integrations.write: missing \"text\"");
    let send = arguments(&[("channel", "C1"), ("text", "Hello")]);
    backend.permission_store.set_writes_enabled(false, &catalog("slack"));
    let disabled = backend.perform("slack", "slack.sendMessage", send.clone()).await.unwrap_err();
    assert_eq!(disabled.to_string(), RemoteIntegrationError::WritesDisabled.to_string());
    backend.permission_store.set_writes_enabled(true, &catalog("slack"));
    let signed_out = backend.perform("slack", "slack.sendMessage", send).await.unwrap_err();
    assert_eq!(signed_out.to_string(), RemoteIntegrationError::AuthenticationRequired.to_string());
    assert!(transport.all().is_empty(), "nothing reached the provider");
}

#[tokio::test]
async fn the_calendar_answers_upcoming_through_the_system_calendar() {
    let value = backend(&ScriptedTransport::unreachable())
        .perform("apple-calendar", "upcoming", JsonValue::empty_object())
        .await
        .unwrap();
    assert!(value.get("summary").and_then(JsonValue::as_str).is_some());
}
