mod integrations_support;

use std::collections::{BTreeMap, BTreeSet};

use integrations_support::*;
use perry_engine::integrations::catalog::catalog as all_definitions;
use perry_engine::integrations::oauth_credentials::{OAuthConfiguration, OAuthToken, StoredOAuthCredential};
use perry_engine::integrations::sign_in::{BundledOAuthClients, OAuthClientCredentials, OAuthRedirectKind};

const GOOGLE_TOKEN: &str = r#"{"access_token":"ya29.a","refresh_token":"1//r","expires_in":3599,"token_type":"Bearer","scope":"https://www.googleapis.com/auth/calendar.readonly"}"#;
const CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar.readonly";
const LOOPBACK: &str = "http://127.0.0.1:49152/callback";

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn coordinator(
    store: perry_engine::integrations::oauth_credentials::OAuthCredentialStore,
    loopback: std::sync::Arc<FakeAgent>,
    wire: &ScriptedTransport,
) -> perry_engine::integrations::oauth::OAuthCoordinator {
    platform_coordinator(store).with_loopback_agent(loopback).with_transport(wire.transport())
}

fn loopback_stub() -> std::sync::Arc<FakeAgent> {
    FakeAgent::with(LOOPBACK, None, "g-code", false)
}

#[test]
fn test_google_workspace_is_split_into_calendar_drive_and_gmail() {
    let ids: Vec<String> = all_definitions().iter().map(|definition| definition.id().to_owned()).collect();

    assert!(!ids.contains(&"google-workspace".to_owned()));
    assert_eq!(catalog("google-calendar").scopes, vec![CALENDAR_SCOPE.to_owned()]);
    assert_eq!(catalog("google-drive").scopes, vec!["https://www.googleapis.com/auth/drive.file".to_owned()]);
    assert_eq!(catalog("google-gmail").scopes, vec!["https://www.googleapis.com/auth/gmail.readonly".to_owned()]);
    for id in ["google-calendar", "google-drive", "google-gmail"] {
        assert_eq!(catalog(id).redirect_kind, OAuthRedirectKind::Loopback, "{id}");
        assert_eq!(catalog(id).credential_account(), format!("integration.{id}"));
    }
    assert_eq!(catalog("microsoft").redirect_kind, OAuthRedirectKind::Loopback);
}

#[test]
fn test_only_calendar_and_drive_ship_with_a_perry_client() {
    let info: BTreeMap<String, String> = [
        ("PerryOAuthGoogleClientID", "g-id"),
        ("PerryOAuthGoogleClientSecret", "g-secret"),
        ("PerryOAuthNotionClientID", "n-id"),
        ("PerryOAuthNotionClientSecret", "n-secret"),
        ("PerryOAuthMicrosoftClientID", "m-id"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    let bundled = BundledOAuthClients::new(Some(info));

    assert_eq!(
        bundled.client(&catalog("google-calendar")),
        Some(OAuthClientCredentials::new("g-id", Some("g-secret")))
    );
    assert_eq!(bundled.client(&catalog("google-drive")), Some(OAuthClientCredentials::new("g-id", Some("g-secret"))));
    assert_eq!(bundled.client(&catalog("google-gmail")), None);
    assert_eq!(bundled.client(&catalog("notion")), Some(OAuthClientCredentials::new("n-id", Some("n-secret"))));
    assert_eq!(bundled.client(&catalog("microsoft")), Some(OAuthClientCredentials::new("m-id", None)));
}

#[test]
fn test_no_provider_ships_a_perry_client_without_build_settings() {
    let settings: BTreeMap<String, String> =
        BundledOAuthClients::build_settings().into_iter().filter(|(key, _)| !key.starts_with("PerryOAuth")).collect();
    let bundled = BundledOAuthClients::new(Some(settings));

    for definition in all_definitions() {
        assert_eq!(bundled.client(&definition), None, "{}", definition.id());
    }
}

#[tokio::test]
async fn test_google_calendar_sign_in_uses_loopback_pkce_and_the_bundled_secret() {
    let calendar = catalog("google-calendar");
    let loopback = loopback_stub();
    let wire = ScriptedTransport::always(200, GOOGLE_TOKEN);
    let store = credential_store();

    coordinator(store.clone(), loopback.clone(), &wire)
        .sign_in(
            &calendar,
            &OAuthConfiguration::new("g-id", calendar.scopes.clone()).secret(Some("g-secret".into())),
            None,
        )
        .await
        .unwrap();

    assert_eq!(loopback.query("redirect_uri").as_deref(), Some(LOOPBACK));
    assert_eq!(loopback.query("scope").as_deref(), Some(CALENDAR_SCOPE));
    assert_eq!(loopback.query("access_type").as_deref(), Some("offline"));
    assert_eq!(loopback.query("code_challenge_method").as_deref(), Some("S256"));
    let requests = wire.all();
    let sent = fields(&requests[0]);
    assert_eq!(requests[0].url.as_str(), "https://oauth2.googleapis.com/token");
    assert_eq!(sent.get("redirect_uri").map(String::as_str), Some(LOOPBACK));
    assert_eq!(sent.get("client_secret").map(String::as_str), Some("g-secret"));
    assert!(sent.contains_key("code_verifier"));
    let saved = store.load(&calendar).await.unwrap();
    assert_eq!(saved.map(|saved| saved.granted_scopes), Some(set(&[CALENDAR_SCOPE])));
}

#[tokio::test]
async fn test_microsoft_sign_in_is_a_public_client_on_loopback() {
    let microsoft = catalog("microsoft");
    let loopback = loopback_stub();
    let wire = ScriptedTransport::always(
        200,
        r#"{"access_token":"EwB","refresh_token":"M.R3","expires_in":3599,"token_type":"Bearer","scope":"Mail.Read User.Read Calendars.Read Files.Read offline_access"}"#,
    );
    let store = credential_store();

    coordinator(store.clone(), loopback.clone(), &wire)
        .sign_in(&microsoft, &OAuthConfiguration::new("m-id", microsoft.scopes.clone()), None)
        .await
        .unwrap();

    assert_eq!(loopback.query("redirect_uri").as_deref(), Some(LOOPBACK));
    let asked: BTreeSet<String> = loopback.query("scope").unwrap_or_default().split(' ').map(str::to_owned).collect();
    assert_eq!(asked, set(&["offline_access", "User.Read", "Mail.Read", "Calendars.Read", "Files.Read"]));
    let requests = wire.all();
    assert!(!fields(&requests[0]).contains_key("client_secret"));
    assert_eq!(requests[0].url.as_str(), "https://login.microsoftonline.com/common/oauth2/v2.0/token");
    let saved = store.load(&microsoft).await.unwrap();
    assert_eq!(
        saved.map(|saved| saved.granted_scopes),
        Some(set(&["Mail.Read", "User.Read", "Calendars.Read", "Files.Read", "offline_access"]))
    );
    assert!(microsoft.scopes.iter().all(|scope| {
        let scope = scope.to_lowercase();
        !scope.contains("write") && !scope.contains("send")
    }));
}

#[tokio::test]
async fn test_disconnect_revokes_the_google_grant_with_the_refresh_token() {
    let calendar = catalog("google-calendar");
    let store = credential_store();
    store
        .save(
            &StoredOAuthCredential::new(
                OAuthToken::new("ya29.a").refresh_token("1//r"),
                "g-id",
                Some("g-secret".into()),
                None,
            ),
            &calendar,
        )
        .await
        .unwrap();
    let wire = ScriptedTransport::always(200, "{}");

    let revoked = coordinator(store, loopback_stub(), &wire).disconnect(&calendar).await.unwrap();

    assert!(revoked);
    let requests = wire.all();
    assert_eq!(requests[0].url.as_str(), "https://oauth2.googleapis.com/revoke");
    assert_eq!(fields(&requests[0]), BTreeMap::from([("token".to_owned(), "1//r".to_owned())]));
}

#[tokio::test]
async fn test_disconnect_revokes_notion_with_the_client_secret() {
    let notion = catalog("notion");
    let store = credential_store();
    store
        .save(
            &StoredOAuthCredential::new(OAuthToken::new("secret_abc"), "n-id", Some("n-secret".into()), None),
            &notion,
        )
        .await
        .unwrap();
    let wire = ScriptedTransport::always(200, r#"{"request_id":"r"}"#);

    let revoked = coordinator(store, loopback_stub(), &wire).disconnect(&notion).await.unwrap();

    assert!(revoked);
    let requests = wire.all();
    assert_eq!(requests[0].url.as_str(), "https://api.notion.com/v1/oauth/revoke");
    assert_eq!(requests[0].header("Authorization"), Some("Basic bi1pZDpuLXNlY3JldA=="));
    assert_eq!(requests[0].header("Notion-Version"), Some("2026-03-11"));
    assert_eq!(String::from_utf8(requests[0].body.clone().unwrap_or_default()).unwrap(), r#"{"token":"secret_abc"}"#);
}

#[tokio::test]
async fn test_microsoft_has_no_revoke_endpoint_to_call() {
    let microsoft = catalog("microsoft");
    let store = credential_store();
    store
        .save(&StoredOAuthCredential::new(OAuthToken::new("EwB").refresh_token("M.R3"), "m-id", None, None), &microsoft)
        .await
        .unwrap();
    let wire = ScriptedTransport::always(200, "{}");

    let revoked = coordinator(store, loopback_stub(), &wire).disconnect(&microsoft).await.unwrap();

    assert!(!revoked);
    assert!(wire.all().is_empty());
}

#[test]
fn test_each_google_service_stays_inside_its_own_api() {
    let calendar = catalog("google-calendar");
    let drive = catalog("google-drive");
    let gmail = catalog("google-gmail");

    assert!(calendar.allows_read("/calendar/v3/calendars/primary/events?maxResults=10"));
    assert!(!calendar.allows_read("/drive/v3/files"));
    assert!(drive.allows_read("/drive/v3/files?pageSize=10"));
    assert!(!drive.allows_read("/gmail/v1/users/me/messages"));
    assert!(gmail.allows_read("/gmail/v1/users/me/messages?maxResults=10"));
    assert!(!gmail.allows_read("/calendar/v3/calendars/primary"));
    for definition in [calendar, drive, gmail] {
        assert!(
            definition.allowed_write_operations.is_empty() && definition.allowed_write_path_prefixes.is_empty(),
            "{}",
            definition.id()
        );
    }
}

#[test]
fn test_microsoft_reads_are_scoped_to_the_signed_in_user() {
    let microsoft = catalog("microsoft");

    assert!(microsoft.allows_read("/v1.0/me/messages?$top=10&$select=subject,from"));
    assert!(microsoft.allows_read("/v1.0/me"));
    assert!(!microsoft.allows_read("/v1.0/users"));
    assert!(microsoft.allowed_write_operations.is_empty() && microsoft.allowed_write_path_prefixes.is_empty());
}

#[test]
fn test_every_definition_keeps_its_endpoints_safe() {
    for definition in all_definitions() {
        assert!(definition.require_safe_endpoints().is_ok(), "{}", definition.id());
    }
}
