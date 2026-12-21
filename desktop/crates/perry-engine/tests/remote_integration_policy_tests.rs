mod integrations_support;

use std::collections::BTreeMap;

use integrations_support::*;
use perry_brain::json_value::JsonValue;
use perry_core::date::Date;
use perry_core::integration_descriptor::IntegrationDescriptor;
use perry_engine::integrations::catalog::{OAuthClientAuth, RemoteIntegrationDefinition, catalog as all_definitions};
use perry_engine::integrations::oauth_credentials::{DEFAULT_REDIRECT_URI, OAuthToken};
use perry_engine::integrations::writes::{RemoteIntegrationWriteParameters, RemoteIntegrationWriteRequest};
use url::Url;

#[test]
fn test_desktop_o_auth_policies_match_provider_requirements() {
    let slack = catalog("slack");
    let linear = catalog("linear");
    let google = catalog("google-calendar");

    assert_eq!(slack.authorization_scope_parameter, "user_scope");
    assert_eq!(slack.authorization_scope_separator, ",");
    assert!(!slack.requires_client_secret());
    assert_eq!(linear.authorization_scope_separator, ",");
    assert_eq!(google.authorization_scope_separator, " ");
    assert_eq!(DEFAULT_REDIRECT_URI, "dev.perry.perry:/oauth/callback");
}

#[test]
fn test_reads_stay_inside_the_providers_read_paths() {
    let notion = catalog("notion");

    assert!(notion.allows_read("/v1/search"));
    assert!(notion.allows_read("/v1/pages/123"));
    assert!(!notion.allows_read("/v1/oauth/token"));
    assert!(!notion.allows_read("/v1/pages/../oauth/token"));
    assert!(!notion.allows_read("/v1/search?client_secret=leaked"));
}

#[test]
fn test_every_quick_action_is_allowed_by_its_own_definition() {
    for definition in all_definitions() {
        for action in definition.quick_actions.iter().chain([&definition.connection_test]) {
            assert!(definition.allows_read(&action.resolved_path(Date::now())), "{}.{}", definition.id(), action.id);
        }
    }
}

#[test]
fn test_notion_search_text_is_encoded_into_the_body() {
    let search = catalog("notion").quick_actions.into_iter().find(|action| action.id == "search").unwrap();
    let query = r#"quote " and \ slash"#;

    let body = JsonValue::parse(&search.searching(query).body_data().unwrap()).unwrap();

    assert_eq!(body.get("query"), Some(&JsonValue::string(query)));
    assert_eq!(body.get("page_size"), Some(&JsonValue::Number(10.0)));
}

#[test]
fn test_unknown_provider_operations_fail_closed() {
    let unknown = RemoteIntegrationDefinition::new(
        IntegrationDescriptor { id: "future".into(), display_name: "Future".into(), credential_reference: None },
        Url::parse("https://future.example.com").unwrap(),
        Url::parse("https://future.example.com/authorize").unwrap(),
        Url::parse("https://future.example.com/token").unwrap(),
        Vec::new(),
        false,
        OAuthClientAuth::Pkce,
        BTreeMap::new(),
    );

    assert!(!unknown.allows_read("/anything"));
}

#[test]
fn test_writes_stay_provider_scoped() {
    let slack = catalog("slack");
    let linear = catalog("linear");
    let message = RemoteIntegrationWriteRequest::new(RemoteIntegrationWriteParameters::SlackSendMessage {
        channel: "C1".into(),
        text: "hello".into(),
    })
    .unwrap();
    let issue = RemoteIntegrationWriteRequest::new(RemoteIntegrationWriteParameters::LinearUpdateIssue {
        issue_id: "ENG-1".into(),
        title: "Fix".into(),
    })
    .unwrap();

    assert!(slack.allows_remote_write(&message));
    assert!(!slack.allows_remote_write(&issue));
    assert!(linear.allows_remote_write(&issue));
    assert!(!linear.allows_remote_write(&message));
}

#[test]
fn test_slack_always_uses_bearer_authorization() {
    let slack = catalog("slack");
    let token = OAuthToken::new("xoxp-token").token_type("user");

    assert_eq!(slack.authorization_header(&token), "Bearer xoxp-token");
}

#[test]
fn test_remote_writes_stay_disabled_until_enabled_per_integration() {
    let store = permissions();
    let slack = catalog("slack");

    assert!(!store.writes_enabled(&slack));
    store.set_writes_enabled(true, &slack);
    assert!(store.writes_enabled(&slack));
}
