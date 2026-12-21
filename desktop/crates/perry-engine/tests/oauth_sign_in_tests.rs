mod integrations_support;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use integrations_support::*;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_brain::mcp::authorization::{AuthorizationUrlMaker, McpAuthorizationUserAgent};
use perry_brain::mcp::loopback_user_agent::LoopbackMcpAuthorizationUserAgent;
use perry_engine::integrations::catalog::{OAuthClientAuth, RemoteIntegrationDefinition, catalog as all_definitions};
use perry_engine::integrations::client::RemoteIntegrationClient;
use perry_engine::integrations::connections::IntegrationConnections;
use perry_engine::integrations::oauth::DeviceCodePromptHandler;
use perry_engine::integrations::oauth_credentials::{
    IntegrationError, OAuthConfiguration, OAuthError, OAuthToken, StoredOAuthCredential,
};
use perry_engine::integrations::sign_in::{
    BundledOAuthClients, OAuthClientCredentials, OAuthRedirectKind, WebAuthenticationSessionUserAgent,
};
use perry_engine::integrations::writes::RemoteIntegrationWriteOperation;
use perry_platform::auth_session::AuthCallback;
use perry_platform::testing::auth_session::ScriptedAuthSession;
use tokio::sync::oneshot;
use url::Url;

const LINEAR_TOKEN: &str = r#"{"access_token":"lin-access","refresh_token":"lin-refresh","token_type":"Bearer","expires_in":86399,"scope":"read"}"#;

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn loopback_linear() -> RemoteIntegrationDefinition {
    let linear = catalog("linear");
    RemoteIntegrationDefinition {
        redirect_kind: OAuthRedirectKind::Loopback,
        ..RemoteIntegrationDefinition::new(
            linear.descriptor.clone(),
            linear.base_url.clone(),
            linear.authorization_url.clone(),
            linear.token_url.clone(),
            vec!["read".into()],
            false,
            OAuthClientAuth::Pkce,
            BTreeMap::new(),
        )
    }
}

fn connections(
    coordinator: perry_engine::integrations::oauth::OAuthCoordinator,
    permissions: perry_engine::integrations::catalog::RemoteIntegrationPermissionStore,
    bundled: BundledOAuthClients,
) -> IntegrationConnections {
    let client = RemoteIntegrationClient::new(
        keychain("dev.perry.tests.integration").0,
        Some(ScriptedTransport::unreachable().transport()),
        permissions.clone(),
    );
    IntegrationConnections::new(Arc::new(coordinator), Arc::new(client), permissions, bundled)
}

fn waiter<T: Send + 'static>() -> (Box<dyn FnOnce(T) + Send>, oneshot::Receiver<T>) {
    let (sender, receiver) = oneshot::channel();
    (Box::new(move |value| drop(sender.send(value))), receiver)
}

async fn within<T>(receiver: oneshot::Receiver<T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), receiver).await.expect("finished in time").unwrap()
}

#[tokio::test]
async fn test_custom_scheme_sign_in_uses_the_registered_redirect_and_pkce() {
    let linear = catalog("linear");
    let agent = FakeAgent::new(CUSTOM_REDIRECT);
    let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
    let store = credential_store();
    let coordinator = make_coordinator(
        CoordinatorParts { store: store.clone(), session: Some(agent.clone()), ..Default::default() },
        &transport,
    );

    let token = coordinator
        .sign_in(&linear, &OAuthConfiguration::new("perry-linear", linear.scopes.clone()), None)
        .await
        .unwrap();

    assert_eq!(token.access_token, "lin-access");
    assert_eq!(agent.query("redirect_uri").as_deref(), Some("dev.perry.perry:/oauth/callback"));
    assert_eq!(agent.query("client_id").as_deref(), Some("perry-linear"));
    assert_eq!(agent.query("scope").as_deref(), Some("read"));
    assert_eq!(agent.query("code_challenge_method").as_deref(), Some("S256"));
    let requests = transport.all();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, linear.token_url);
    let sent = fields(&requests[0]);
    assert_eq!(sent.get("code").map(String::as_str), Some("code-1"));
    assert_eq!(sent.get("redirect_uri").map(String::as_str), Some("dev.perry.perry:/oauth/callback"));
    assert_eq!(sent.get("client_id").map(String::as_str), Some("perry-linear"));
    assert!(sent.contains_key("code_verifier"));
    assert!(!sent.contains_key("client_secret"));
    let saved = store.load(&linear).await.unwrap();
    assert_eq!(saved.as_ref().map(|saved| saved.client_id.as_str()), Some("perry-linear"));
    assert_eq!(saved.map(|saved| saved.granted_scopes), Some(set(&["read"])));
}

#[tokio::test]
async fn test_forged_state_is_rejected_before_token_exchange() {
    let linear = catalog("linear");
    let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
    let coordinator = make_coordinator(
        CoordinatorParts {
            session: Some(FakeAgent::with(CUSTOM_REDIRECT, None, "code-1", true)),
            ..Default::default()
        },
        &transport,
    );

    let result =
        coordinator.sign_in(&linear, &OAuthConfiguration::new("perry-linear", linear.scopes.clone()), None).await;

    assert!(matches!(result, Err(IntegrationError::OAuth(OAuthError::StateMismatch))), "unexpected: {result:?}");
    assert!(transport.all().is_empty());
}

#[test]
fn test_session_requests_are_not_ephemeral() {
    let agent = WebAuthenticationSessionUserAgent::new(
        Url::parse(CUSTOM_REDIRECT).unwrap(),
        Arc::new(ScriptedAuthSession::default()),
    );
    let session = agent.make_session(Url::parse("https://linear.app/oauth/authorize").unwrap());

    assert!(!session.prefers_ephemeral_web_browser_session);
    assert_eq!(session.callback, AuthCallback::Scheme("dev.perry.perry".into()));
}

#[tokio::test]
async fn test_cancelling_while_the_authorization_url_is_being_built_never_opens_the_sheet() {
    let session = Arc::new(ScriptedAuthSession::default());
    session.callbacks.lock().unwrap().push(Ok("dev.perry.perry:/oauth/callback?code=x&state=y".into()));
    let agent = Arc::new(WebAuthenticationSessionUserAgent::new(Url::parse(CUSTOM_REDIRECT).unwrap(), session.clone()));
    let outcome = cancel::spawn(async move {
        let maker: AuthorizationUrlMaker = Box::new(|_| {
            Box::pin(async {
                while !cancel::is_cancelled() {
                    tokio::task::yield_now().await;
                }
                Ok(Url::parse("https://linear.app/oauth/authorize").unwrap())
            })
        });
        match agent.authorize(maker).await {
            Ok(_) => "returned".to_owned(),
            Err(BrainError::Cancelled) => "cancelled".to_owned(),
            Err(error) => error.to_string(),
        }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    outcome.cancel();
    let token = outcome.token().clone();
    let result = tokio::select! {
        result = outcome.join() => result.unwrap(),
        _ = tokio::time::sleep(Duration::from_secs(2)) => "sheet opened".to_owned(),
    };
    assert!(token.is_cancelled());
    assert_eq!(result, "cancelled");
    assert!(session.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_loopback_port_is_accepted_at_token_exchange() {
    let agent = FakeAgent::new("http://127.0.0.1:54321/callback");
    let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
    let coordinator =
        make_coordinator(CoordinatorParts { loopback: Some(agent.clone()), ..Default::default() }, &transport);

    coordinator
        .sign_in(&loopback_linear(), &OAuthConfiguration::new("desktop-client", vec!["read".into()]), None)
        .await
        .unwrap();

    assert_eq!(agent.query("redirect_uri").as_deref(), Some("http://127.0.0.1:54321/callback"));
    let requests = transport.all();
    assert_eq!(fields(&requests[0]).get("redirect_uri").map(String::as_str), Some("http://127.0.0.1:54321/callback"));
}

#[tokio::test]
async fn test_callback_on_another_loopback_port_is_rejected() {
    let agent =
        FakeAgent::with("http://127.0.0.1:54321/callback", Some("http://127.0.0.1:54322/callback"), "code-1", false);
    let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
    let coordinator = make_coordinator(CoordinatorParts { loopback: Some(agent), ..Default::default() }, &transport);

    let result = coordinator
        .sign_in(&loopback_linear(), &OAuthConfiguration::new("desktop-client", vec!["read".into()]), None)
        .await;

    assert!(matches!(result, Err(IntegrationError::OAuth(OAuthError::InvalidCallback))), "unexpected: {result:?}");
    assert!(transport.all().is_empty());
}

#[tokio::test]
async fn a_callback_to_another_scheme_host_or_path_is_rejected_before_any_exchange() {
    for callback in [
        "https://127.0.0.1:54321/callback",
        "http://127.0.0.2:54321/callback",
        "http://localhost:54321/callback",
        "http://127.0.0.1:54321/other",
    ] {
        let agent = FakeAgent::with("http://127.0.0.1:54321/callback", Some(callback), "code-1", false);
        let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
        let coordinator =
            make_coordinator(CoordinatorParts { loopback: Some(agent), ..Default::default() }, &transport);

        let result = coordinator
            .sign_in(&loopback_linear(), &OAuthConfiguration::new("desktop-client", vec!["read".into()]), None)
            .await;

        assert!(matches!(result, Err(IntegrationError::OAuth(OAuthError::InvalidCallback))), "{callback}: {result:?}");
        assert!(transport.all().is_empty(), "{callback}");
    }
}

#[tokio::test]
async fn a_custom_scheme_callback_from_another_app_is_rejected() {
    let agent = FakeAgent::with(CUSTOM_REDIRECT, Some("dev.evil.app:/oauth/callback"), "code-1", false);
    let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
    let coordinator = make_coordinator(CoordinatorParts { session: Some(agent), ..Default::default() }, &transport);

    let result = coordinator
        .sign_in(&catalog("linear"), &OAuthConfiguration::new("linear-client", vec!["read".into()]), None)
        .await;

    assert!(matches!(result, Err(IntegrationError::OAuth(OAuthError::InvalidCallback))), "{result:?}");
    assert!(transport.all().is_empty());
}

/// Sends the browser's redirect to the loopback listener the way a browser would.
fn follow_redirect(url: &Url) {
    let redirect = query(url, "redirect_uri").unwrap_or_default();
    let state = query(url, "state").unwrap_or_default();
    let target = Url::parse(&format!("{redirect}?code=real-code&state={state}")).unwrap();
    std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", target.port().unwrap())).unwrap();
        let path = format!("{}?{}", target.path(), target.query().unwrap_or_default());
        write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
    });
}

#[tokio::test]
async fn test_real_loopback_listener_delivers_the_callback_to_token_exchange() {
    let browser = Arc::new(LoopbackMcpAuthorizationUserAgent::new(
        Arc::new(|url: Url| {
            follow_redirect(&url);
            Box::pin(async { true })
        }),
        Duration::from_secs(10),
    ));
    let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
    let coordinator =
        platform_coordinator(credential_store()).with_loopback_agent(browser).with_transport(transport.transport());

    coordinator
        .sign_in(&loopback_linear(), &OAuthConfiguration::new("desktop-client", vec!["read".into()]), None)
        .await
        .unwrap();

    let requests = transport.all();
    let sent = fields(&requests[0]);
    assert_eq!(sent.get("code").map(String::as_str), Some("real-code"));
    assert!(sent.get("redirect_uri").is_some_and(|redirect| redirect.starts_with("http://127.0.0.1:")));
}

const DEVICE_CODE: &str = r#"{"device_code":"dev-1","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#;

#[tokio::test]
async fn test_device_flow_polls_until_the_user_approves() {
    let github = catalog("github");
    let transport = ScriptedTransport::new(|_, index| match index {
        0 => (200, DEVICE_CODE.into()),
        1 => (200, r#"{"error":"authorization_pending"}"#.into()),
        2 => (200, r#"{"error":"slow_down","interval":10}"#.into()),
        _ => (200, r#"{"access_token":"gho_1","token_type":"bearer","scope":"read:user,notifications"}"#.into()),
    });
    let parts = CoordinatorParts::default();
    let opened = parts.opened.clone();
    let sleeps = parts.sleeps.clone();
    let prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let coordinator = make_coordinator(parts, &transport);
    let recorded = prompts.clone();
    let prompt: DeviceCodePromptHandler = Arc::new(move |prompt| {
        recorded.lock().unwrap().push(format!("{} {}", prompt.user_code, prompt.verification_url.as_str()));
    });

    let token = coordinator
        .sign_in(&github, &OAuthConfiguration::new("perry-github", github.scopes.clone()), Some(prompt))
        .await
        .unwrap();

    assert_eq!(token.access_token, "gho_1");
    assert_eq!(token.scopes, set(&["read:user", "notifications"]));
    assert_eq!(*prompts.lock().unwrap(), vec!["ABCD-1234 https://github.com/login/device".to_owned()]);
    assert_eq!(*opened.lock().unwrap(), vec!["https://github.com/login/device".to_owned()]);
    assert_eq!(sleeps.lock().unwrap().len(), 3);
    let requests = transport.all();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[0].url.as_str(), "https://github.com/login/device/code");
    assert_eq!(fields(&requests[0]).get("client_id").map(String::as_str), Some("perry-github"));
    assert_eq!(fields(&requests[0]).get("scope").cloned(), Some(github.scopes.join(" ")));
    assert_eq!(requests[0].header("Accept"), Some("application/json"));
    assert_eq!(requests[1].url.as_str(), "https://github.com/login/oauth/access_token");
    assert_eq!(fields(&requests[1]).get("device_code").map(String::as_str), Some("dev-1"));
    assert_eq!(
        fields(&requests[1]).get("grant_type").map(String::as_str),
        Some("urn:ietf:params:oauth:grant-type:device_code")
    );
    assert!(!fields(&requests[1]).contains_key("client_secret"));
}

#[tokio::test]
async fn test_device_flow_reports_an_expired_code() {
    let github = catalog("github");
    let transport = ScriptedTransport::new(|_, index| {
        if index == 0 { (200, DEVICE_CODE.into()) } else { (200, r#"{"error":"expired_token"}"#.into()) }
    });
    let coordinator = make_coordinator(CoordinatorParts::default(), &transport);

    let result =
        coordinator.sign_in(&github, &OAuthConfiguration::new("perry-github", github.scopes.clone()), None).await;

    assert!(matches!(result, Err(IntegrationError::OAuth(OAuthError::DeviceCodeExpired))), "unexpected: {result:?}");
}

#[tokio::test]
async fn test_device_flow_reports_a_denied_request() {
    let github = catalog("github");
    let transport = ScriptedTransport::new(|_, index| {
        if index == 0 { (200, DEVICE_CODE.into()) } else { (200, r#"{"error":"access_denied"}"#.into()) }
    });
    let coordinator = make_coordinator(CoordinatorParts::default(), &transport);

    let result =
        coordinator.sign_in(&github, &OAuthConfiguration::new("perry-github", github.scopes.clone()), None).await;

    assert!(matches!(result, Err(IntegrationError::OAuth(OAuthError::Cancelled))), "unexpected: {result:?}");
}

#[tokio::test]
async fn test_slack_user_token_is_read_from_the_nested_authed_user() {
    let slack = catalog("slack");
    let transport = ScriptedTransport::always(
        200,
        r#"{"ok":true,"app_id":"A1","authed_user":{"id":"U1","scope":"channels:read,channels:history","access_token":"xoxp-1","token_type":"user","refresh_token":"xoxe-1","expires_in":43200},"team":{"id":"T1"}}"#,
    );
    let store = credential_store();
    let agent = FakeAgent::new(CUSTOM_REDIRECT);
    let coordinator = make_coordinator(
        CoordinatorParts { store: store.clone(), session: Some(agent.clone()), ..Default::default() },
        &transport,
    );

    let token =
        coordinator.sign_in(&slack, &OAuthConfiguration::new("perry-slack", slack.scopes.clone()), None).await.unwrap();

    assert_eq!(token.access_token, "xoxp-1");
    assert_eq!(token.refresh_token.as_deref(), Some("xoxe-1"));
    let saved = store.load(&slack).await.unwrap();
    assert_eq!(saved.map(|saved| saved.granted_scopes), Some(set(&["channels:read", "channels:history"])));
    assert_eq!(agent.query("user_scope"), Some(slack.scopes.join(",")));
}

#[tokio::test]
async fn test_first_consent_requests_only_read_scopes() {
    let write_scopes: BTreeSet<String> =
        RemoteIntegrationWriteOperation::ALL.iter().flat_map(|operation| operation.required_scopes()).collect();
    for definition in all_definitions() {
        let scopes: BTreeSet<String> = definition.scopes.iter().cloned().collect();
        assert!(scopes.is_disjoint(&write_scopes), "{} asks for a write scope at first consent", definition.id());
        let own_writes: BTreeSet<String> = definition.write_scopes.iter().cloned().collect();
        assert!(scopes.is_disjoint(&own_writes), "{} lists a write scope as a read scope", definition.id());
    }
    assert_eq!(catalog("slack").write_scopes, vec!["chat:write".to_owned()]);
    assert_eq!(catalog("linear").write_scopes, vec!["write".to_owned()]);

    let slack = catalog("slack");
    let agent = FakeAgent::new(CUSTOM_REDIRECT);
    let transport =
        ScriptedTransport::always(200, r#"{"ok":true,"authed_user":{"access_token":"x","scope":"channels:read"}}"#);
    make_coordinator(CoordinatorParts { session: Some(agent.clone()), ..Default::default() }, &transport)
        .sign_in(&slack, &OAuthConfiguration::new("perry-slack", slack.scopes.clone()), None)
        .await
        .unwrap();
    assert!(!agent.query("user_scope").is_none_or(|scope| scope.contains("chat:write")));
}

fn info(entries: &[(&str, &str)]) -> Option<BTreeMap<String, String>> {
    Some(entries.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect())
}

#[test]
fn test_bundled_clients_come_from_info_plist_and_ignore_empty_values() {
    let linear = catalog("linear");
    let github = catalog("github");
    let filled = BundledOAuthClients::new(info(&[
        ("PerryOAuthLinearClientID", "lin-id"),
        ("PerryOAuthGitHubClientID", "$(PERRY_OAUTH_GITHUB_CLIENT_ID)"),
    ]));
    let empty = BundledOAuthClients::new(info(&[("PerryOAuthLinearClientID", "  ")]));

    assert_eq!(filled.client(&linear), Some(OAuthClientCredentials::new("lin-id", None)));
    assert_eq!(filled.client(&github), None);
    assert_eq!(empty.client(&linear), None);
    assert_eq!(BundledOAuthClients::new(None).client(&linear), None);
}

#[tokio::test]
async fn test_connect_without_any_client_fails_and_with_bundled_client_uses_it() {
    let linear = catalog("linear");
    let agent = FakeAgent::new(CUSTOM_REDIRECT);
    let transport = ScriptedTransport::always(200, LINEAR_TOKEN);
    let permissions = permissions();
    let bare = connections(
        make_coordinator(CoordinatorParts { session: Some(agent.clone()), ..Default::default() }, &transport),
        permissions.clone(),
        BundledOAuthClients::new(None),
    );
    let bundled = connections(
        make_coordinator(CoordinatorParts { session: Some(agent.clone()), ..Default::default() }, &transport),
        permissions,
        BundledOAuthClients::new(info(&[("PerryOAuthLinearClientID", "lin-id")])),
    );
    assert!(!bare.has_bundled_client(&linear));
    assert!(bundled.has_bundled_client(&linear));

    let (done, failed) = waiter();
    bare.connect(&linear, "", None, None, done);
    assert!(matches!(within(failed).await, Err(IntegrationError::OAuth(OAuthError::InvalidClient))));

    let (done, connected) = waiter();
    bundled.connect(&linear, "", None, None, done);
    assert!(within(connected).await.is_ok());
    assert_eq!(agent.query("client_id").as_deref(), Some("lin-id"));
}

#[tokio::test]
async fn test_turning_on_writes_asks_for_the_write_scopes_once() {
    let linear = catalog("linear");
    let store = credential_store();
    store
        .save(&StoredOAuthCredential::new(OAuthToken::new("old").scopes(["read"]), "perry-linear", None, None), &linear)
        .await
        .unwrap();
    let agent = FakeAgent::new(CUSTOM_REDIRECT);
    let transport = ScriptedTransport::always(
        200,
        r#"{"access_token":"new","token_type":"Bearer","expires_in":86399,"scope":"read,write"}"#,
    );
    let permissions = permissions();
    let coordinator = make_coordinator(
        CoordinatorParts { store: store.clone(), session: Some(agent.clone()), ..Default::default() },
        &transport,
    );
    let connections = connections(coordinator, permissions.clone(), BundledOAuthClients::new(None));

    let (done, first) = waiter();
    connections.set_writes(true, &linear, None, done);
    assert!(matches!(within(first).await, Ok(true)));

    assert_eq!(agent.query("scope").as_deref(), Some("read,write"));
    assert!(permissions.writes_enabled(&linear));
    let saved = store.load(&linear).await.unwrap().unwrap();
    assert_eq!(saved.granted_scopes, set(&["read", "write"]));
    assert_eq!(saved.client_id, "perry-linear");

    permissions.set_writes_enabled(false, &linear);
    let before = transport.all().len();
    let (done, second) = waiter();
    connections.set_writes(true, &linear, None, done);
    assert!(matches!(within(second).await, Ok(true)));
    assert_eq!(before, transport.all().len());
    assert!(permissions.writes_enabled(&linear));
}

#[tokio::test]
async fn test_declined_step_up_leaves_writes_off() {
    let slack = catalog("slack");
    let store = credential_store();
    store
        .save(
            &StoredOAuthCredential::new(OAuthToken::new("old").scopes(["channels:read"]), "perry-slack", None, None),
            &slack,
        )
        .await
        .unwrap();
    let transport = ScriptedTransport::always(200, "{}");
    let permissions = permissions();
    let coordinator = make_coordinator(
        CoordinatorParts {
            store,
            session: Some(FakeAgent::with(CUSTOM_REDIRECT, None, "code-1", true)),
            ..Default::default()
        },
        &transport,
    );
    let connections = connections(coordinator, permissions.clone(), BundledOAuthClients::new(None));

    let (done, failed) = waiter();
    connections.set_writes(true, &slack, None, done);
    assert!(within(failed).await.is_err());
    assert!(!permissions.writes_enabled(&slack));
}

#[tokio::test]
async fn test_disconnect_revokes_linear_at_the_provider_and_forgets_the_credential() {
    let linear = catalog("linear");
    let store = credential_store();
    store
        .save(
            &StoredOAuthCredential::new(
                OAuthToken::new("lin-access").refresh_token("lin-refresh"),
                "perry-linear",
                None,
                None,
            ),
            &linear,
        )
        .await
        .unwrap();
    let transport = ScriptedTransport::always(200, "{}");
    let coordinator = make_coordinator(CoordinatorParts { store: store.clone(), ..Default::default() }, &transport);

    let revoked = coordinator.disconnect(&linear).await.unwrap();

    assert!(revoked);
    let requests = transport.all();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.as_str(), "https://api.linear.app/oauth/revoke");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(fields(&requests[0]).get("token").map(String::as_str), Some("lin-refresh"));
    assert_eq!(fields(&requests[0]).get("token_type_hint").map(String::as_str), Some("refresh_token"));
    assert!(store.load(&linear).await.unwrap().is_none());
}

#[tokio::test]
async fn test_disconnect_revokes_slack_with_the_bearer_token() {
    let slack = catalog("slack");
    let store = credential_store();
    store
        .save(
            &StoredOAuthCredential::new(OAuthToken::new("xoxp-1").refresh_token("xoxe-1"), "perry-slack", None, None),
            &slack,
        )
        .await
        .unwrap();
    let transport = ScriptedTransport::always(200, r#"{"ok":true,"revoked":true}"#);
    let coordinator = make_coordinator(CoordinatorParts { store, ..Default::default() }, &transport);

    let revoked = coordinator.disconnect(&slack).await.unwrap();

    assert!(revoked);
    let requests = transport.all();
    assert_eq!(requests[0].url.as_str(), "https://slack.com/api/auth.revoke");
    assert_eq!(requests[0].header("Authorization"), Some("Bearer xoxp-1"));
}

#[tokio::test]
async fn test_disconnect_still_forgets_the_credential_when_the_provider_is_unreachable() {
    let linear = catalog("linear");
    let store = credential_store();
    store
        .save(&StoredOAuthCredential::new(OAuthToken::new("lin-access"), "perry-linear", None, None), &linear)
        .await
        .unwrap();
    let coordinator = platform_coordinator(store.clone()).with_transport(ScriptedTransport::unreachable().transport());

    let revoked = coordinator.disconnect(&linear).await.unwrap();

    assert!(!revoked);
    assert!(store.load(&linear).await.unwrap().is_none());
}

#[tokio::test]
async fn test_disconnect_without_a_provider_revoke_endpoint_only_forgets_the_credential() {
    let github = catalog("github");
    let store = credential_store();
    store
        .save(&StoredOAuthCredential::new(OAuthToken::new("gho_1"), "perry-github", None, None), &github)
        .await
        .unwrap();
    let transport = ScriptedTransport::always(200, "{}");
    let coordinator = make_coordinator(CoordinatorParts { store: store.clone(), ..Default::default() }, &transport);

    let revoked = coordinator.disconnect(&github).await.unwrap();

    assert!(!revoked);
    assert!(transport.all().is_empty());
    assert!(store.load(&github).await.unwrap().is_none());
}

#[test]
fn test_redirect_kinds_per_provider() {
    assert_eq!(catalog("linear").redirect_kind, OAuthRedirectKind::CustomScheme);
    assert_eq!(catalog("slack").redirect_kind, OAuthRedirectKind::CustomScheme);
    assert_eq!(catalog("github").redirect_kind, OAuthRedirectKind::DeviceFlow);
}
