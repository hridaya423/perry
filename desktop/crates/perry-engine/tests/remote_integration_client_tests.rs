mod integrations_support;

use std::sync::Arc;

use integrations_support::*;
use perry_brain::error::BrainError;
use perry_core::TrustTier;
use perry_core::date::Date;
use perry_core::keychain_store::KeychainStore;
use perry_core::network_endpoint_policy::NetworkEndpointError;
use perry_engine::integrations::catalog::{
    RemoteIntegrationDefinition, RemoteIntegrationPermissionStore, RemoteIntegrationQuickAction,
};
use perry_engine::integrations::client::{RemoteIntegrationClient, RemoteIntegrationError};
use perry_engine::integrations::oauth_credentials::{
    INTEGRATIONS_SERVICE, IntegrationError, OAuthCredentialStore, OAuthCredentialStoreError, OAuthToken,
    StoredOAuthCredential,
};
use perry_engine::integrations::writes::{
    RemoteIntegrationApproval, RemoteIntegrationWriteParameters, RemoteIntegrationWriteRequest,
};
use url::Url;

fn read_path(path: &str) -> RemoteIntegrationQuickAction {
    RemoteIntegrationQuickAction::new("probe", "Probe", path)
}

async fn read(
    client: &RemoteIntegrationClient,
    definition: &RemoteIntegrationDefinition,
    path: &str,
) -> Result<String, IntegrationError> {
    client.preview(definition, &read_path(path)).await
}

fn refusing() -> ScriptedTransport {
    ScriptedTransport::fallible(|_, _| Err(BrainError::Cancelled))
}

fn client_with(
    keychain: KeychainStore,
    transport: &ScriptedTransport,
    permissions: RemoteIntegrationPermissionStore,
) -> RemoteIntegrationClient {
    RemoteIntegrationClient::new(keychain, Some(transport.transport()), permissions)
}

fn slack_message(channel: &str, text: &str) -> RemoteIntegrationWriteRequest {
    RemoteIntegrationWriteRequest::new(RemoteIntegrationWriteParameters::SlackSendMessage {
        channel: channel.into(),
        text: text.into(),
    })
    .unwrap()
}

fn approval_for(
    step: &str,
    definition: &RemoteIntegrationDefinition,
    write: &RemoteIntegrationWriteRequest,
) -> RemoteIntegrationApproval {
    RemoteIntegrationApproval {
        step_id: step.into(),
        integration_id: definition.id().into(),
        operation: write.operation(),
        tier: TrustTier::Orange,
        approved_scopes: write.required_scopes(),
        request: write.clone(),
    }
}

fn distant_past() -> Date {
    Date::from_reference(-63_114_076_800.0)
}

fn distant_future() -> Date {
    Date::from_reference(63_113_904_000.0)
}

#[tokio::test]
async fn test_denied_capability_does_not_reach_transport() {
    let definition = catalog("slack");
    let capture = refusing();
    let client = client_with(keychain(INTEGRATIONS_SERVICE).0, &capture, permissions());

    let result = read(&client, &definition, "/admin.users").await;

    assert!(matches!(result, Err(IntegrationError::Remote(RemoteIntegrationError::CapabilityDenied))), "{result:?}");
    assert!(capture.all().is_empty());
}

#[tokio::test]
async fn test_credential_query_cannot_reach_provider_transport() {
    let definition = catalog("slack");
    let capture = refusing();
    let client = client_with(keychain(INTEGRATIONS_SERVICE).0, &capture, permissions());

    let result = read(&client, &definition, "/auth.test?access_token=leaked").await;

    assert!(matches!(result, Err(IntegrationError::Remote(RemoteIntegrationError::CapabilityDenied))), "{result:?}");
    assert!(capture.all().is_empty());
}

#[tokio::test]
async fn test_write_scope_enforcement_precedes_transport() {
    let definition = catalog("slack");
    let permissions = permissions();
    let keychain = keychain(INTEGRATIONS_SERVICE).0;
    let capture = refusing();
    permissions.set_writes_enabled(true, &definition);
    OAuthCredentialStore::new(keychain.clone())
        .save(
            &StoredOAuthCredential::new(
                OAuthToken::new("xoxp-test").refresh_token("refresh").expires_at(distant_past()),
                "client",
                None,
                Some(["channels:read".to_owned()].into()),
            ),
            &definition,
        )
        .await
        .unwrap();
    let client = client_with(keychain, &capture, permissions);
    let write = slack_message("C1", "hello");
    let approval = approval_for("step", &definition, &write);
    assert!(definition.allows_remote_write(&write));
    assert!(approval.matches(None, &definition, &write));

    let result = client.request(&definition, &write, Some(&approval)).await;

    assert!(matches!(result, Err(IntegrationError::Remote(RemoteIntegrationError::ScopeDenied))), "{result:?}");
    assert!(capture.all().is_empty());
}

#[tokio::test]
async fn test_disabled_write_is_rejected_before_credential_validation() {
    let definition = catalog("slack");
    let capture = refusing();
    let client = client_with(keychain(INTEGRATIONS_SERVICE).0, &capture, permissions());
    let write = slack_message("C1", "hello");
    let approval = approval_for("step", &definition, &write);

    let result = client.request(&definition, &write, Some(&approval)).await;

    assert!(matches!(result, Err(IntegrationError::Remote(RemoteIntegrationError::WritesDisabled))), "{result:?}");
    assert!(capture.all().is_empty());
}

#[tokio::test]
async fn test_write_approval_cannot_be_reused_for_different_payload() {
    let definition = catalog("slack");
    let permissions = permissions();
    let keychain = keychain(INTEGRATIONS_SERVICE).0;
    let capture = refusing();
    permissions.set_writes_enabled(true, &definition);
    OAuthCredentialStore::new(keychain.clone())
        .save(
            &StoredOAuthCredential::new(
                OAuthToken::new("xoxp-test").refresh_token("refresh").expires_at(distant_past()),
                "client",
                None,
                Some(["chat:write".to_owned()].into()),
            ),
            &definition,
        )
        .await
        .unwrap();
    let client = client_with(keychain, &capture, permissions);
    let approved = slack_message("C1", "approved");
    let different = slack_message("C2", "unapproved");
    let approval = approval_for("step", &definition, &approved);

    let result = client.request(&definition, &different, Some(&approval)).await;

    assert!(matches!(result, Err(IntegrationError::Remote(RemoteIntegrationError::CapabilityDenied))), "{result:?}");
    assert!(capture.all().is_empty());
}

#[tokio::test]
async fn test_disabling_writes_during_refresh_prevents_dispatch_and_unauthorized_retry() {
    for initially_expired in [true, false] {
        let definition = catalog("slack");
        let permissions = permissions();
        let keychain = keychain(INTEGRATIONS_SERVICE).0;
        permissions.set_writes_enabled(true, &definition);
        OAuthCredentialStore::new(keychain.clone())
            .save(
                &StoredOAuthCredential::new(
                    OAuthToken::new("fixture-token")
                        .refresh_token("fixture-refresh")
                        .expires_at(if initially_expired { distant_past() } else { distant_future() }),
                    "fixture-client",
                    None,
                    Some(["chat:write".to_owned()].into()),
                ),
                &definition,
            )
            .await
            .unwrap();
        let token_url = definition.token_url.clone();
        let revoking = permissions.clone();
        let revoked_definition = definition.clone();
        let api_requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = api_requests.clone();
        let capture = ScriptedTransport::new(move |request, _| {
            if request.url == token_url {
                revoking.set_writes_enabled(false, &revoked_definition);
                return (200, r#"{"access_token":"fixture-fresh","token_type":"Bearer","expires_in":3600}"#.into());
            }
            let count = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            (if !initially_expired && count == 1 { 401 } else { 200 }, r#"{"ok":true}"#.into())
        });
        let client = client_with(keychain, &capture, permissions);
        let write = slack_message("fixture-channel", "fixture message");
        let approval = approval_for("fixture-step", &definition, &write);

        let result = client.request(&definition, &write, Some(&approval)).await;

        assert!(
            matches!(result, Err(IntegrationError::Remote(RemoteIntegrationError::WritesDisabled))),
            "A revoked write reached the provider after refresh: {result:?}"
        );
        let requests = capture.all();
        assert_eq!(requests.iter().filter(|request| request.url == definition.token_url).count(), 1);
        assert_eq!(
            requests.iter().filter(|request| request.url != definition.token_url).count(),
            if initially_expired { 0 } else { 1 }
        );
    }
}

#[tokio::test]
async fn test_client_builds_provider_url_and_bearer_request() {
    let definition = catalog("slack");
    let keychain = keychain(INTEGRATIONS_SERVICE).0;
    OAuthCredentialStore::new(keychain.clone())
        .save(
            &StoredOAuthCredential::new(OAuthToken::new("xoxp-test").token_type("user"), "client", None, None),
            &definition,
        )
        .await
        .unwrap();
    let capture = ScriptedTransport::always(200, r#"{"ok":true,"team":"Perry"}"#);
    let client = client_with(keychain, &capture, permissions());

    read(&client, &definition, "/conversations.list?limit=1&exclude_archived=true").await.unwrap();

    let request = capture.all().pop().unwrap();
    assert_eq!(request.url.as_str(), "https://slack.com/api/conversations.list?limit=1&exclude_archived=true");
    assert_eq!(request.header("Authorization"), Some("Bearer xoxp-test"));
    assert_eq!(request.method, "GET");
}

#[tokio::test]
async fn test_client_refreshes_once_after_unauthorized_response() {
    let definition = catalog("linear");
    let keychain = keychain(INTEGRATIONS_SERVICE).0;
    OAuthCredentialStore::new(keychain.clone())
        .save(
            &StoredOAuthCredential::new(
                OAuthToken::new("expired").refresh_token("refresh").token_type("Bearer"),
                "client",
                None,
                None,
            ),
            &definition,
        )
        .await
        .unwrap();
    let token_url = definition.token_url.clone();
    let api_requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = api_requests.clone();
    let capture = ScriptedTransport::new(move |request, _| {
        if request.url == token_url {
            return (200, r#"{"access_token":"fresh","token_type":"Bearer","expires_in":3600}"#.into());
        }
        let count = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        (if count == 1 { 401 } else { 200 }, r#"{"data":{"viewer":{"id":"1","name":"Perry"}}}"#.into())
    });
    let client = client_with(keychain, &capture, permissions());

    client.preview(&definition, &definition.quick_actions[0]).await.unwrap();

    let requests = capture.all();
    assert_eq!(requests.iter().filter(|request| request.url == definition.token_url).count(), 1);
    assert_eq!(requests.iter().filter(|request| request.url.path() == "/graphql").count(), 2);
    assert_eq!(requests.last().and_then(|request| request.header("Authorization")), Some("Bearer fresh"));
}

#[tokio::test]
async fn test_client_rejects_plaintext_remote_endpoint_before_transport() {
    let source = catalog("slack");
    let definition = RemoteIntegrationDefinition::new(
        source.descriptor.clone(),
        Url::parse("http://api.example.com").unwrap(),
        source.authorization_url.clone(),
        source.token_url.clone(),
        source.scopes.clone(),
        source.writes_enabled_by_default,
        source.oauth_style,
        source.authorization_parameters.clone(),
    );
    let capture = refusing();
    let client = client_with(keychain(INTEGRATIONS_SERVICE).0, &capture, permissions());

    let result = read(&client, &definition, "/auth.test").await;

    assert!(
        matches!(result, Err(IntegrationError::Endpoint(NetworkEndpointError::InsecureRemoteEndpoint))),
        "{result:?}"
    );
    assert!(capture.all().is_empty(), "unsafe endpoint must not reach transport");
}

#[test]
fn test_credential_store_keeps_backend_off_main_actor() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let main_actor = std::thread::current().id();
    let backend = Arc::new(FlakySecretStore::default());
    let store = OAuthCredentialStore::new(KeychainStore::new(INTEGRATIONS_SERVICE, backend.clone()));
    let definition = catalog("slack");
    let credential = StoredOAuthCredential::new(OAuthToken::new("test-token"), "client", Some("secret".into()), None);

    let (saved, deleted) = runtime.block_on(async {
        store.save(&credential, &definition).await.unwrap();
        let saved = store.load(&definition).await.unwrap();
        store.delete(&definition).await.unwrap();
        (saved, store.load(&definition).await.unwrap())
    });

    assert_eq!(saved, Some(credential));
    assert_eq!(deleted, None);
    assert!(!backend.threads.lock().unwrap().is_empty());
    assert!(!backend.called_on(main_actor));
}

#[tokio::test]
async fn test_malformed_credential_fails_closed_before_provider_transport() {
    let definition = catalog("slack");
    let keychain = keychain(INTEGRATIONS_SERVICE).0;
    keychain.save("not-json", &definition.credential_account()).unwrap();
    let capture = refusing();
    let client = client_with(keychain, &capture, permissions());

    let result = read(&client, &definition, "/conversations.list?limit=1").await;

    assert!(
        matches!(
            &result,
            Err(IntegrationError::CredentialStore(OAuthCredentialStoreError::MalformedCredential(account)))
                if *account == definition.credential_account()
        ),
        "{result:?}"
    );
    assert!(capture.all().is_empty());
}
