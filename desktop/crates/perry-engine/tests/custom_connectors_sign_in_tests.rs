mod integrations_support;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use integrations_support::*;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpRequest, HttpResponse, LineStream, urls};
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::authorization::{AuthorizationUrlMaker, McpAuthorizationUserAgent};
use perry_brain::mcp::connector::McpHttpPerforming;
use perry_brain::mcp::server::PROTOCOL_VERSION;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_core::TrustTier;
use perry_core::keychain_store::KeychainStore;
use perry_engine::integrations::custom_connectors::{
    CustomConnector, CustomConnectors, CustomConnectorsParts, CustomEndpoint, CustomSecret, KEYCHAIN_SERVICE, Status,
};
use perry_platform::{SecretStore, StdFileSystem};
use serde_json::json;
use url::Url;
use uuid::Uuid;

struct Hosted {
    accepted: Option<String>,
    issued: String,
    refreshable: bool,
}

struct FakeHostedMcp {
    state: Mutex<Hosted>,
    log: Mutex<Vec<HttpRequest>>,
}

type Reply = (u16, Vec<(String, String)>, Vec<u8>);

fn json_reply(value: serde_json::Value, status: u16) -> Reply {
    (status, vec![("Content-Type".into(), "application/json".into())], value.to_string().into_bytes())
}

impl FakeHostedMcp {
    fn new(accepting: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(Hosted {
                accepted: accepting.map(str::to_owned),
                issued: "oauth-token".into(),
                refreshable: true,
            }),
            log: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.log.lock().unwrap().clone()
    }

    fn revoke_everything(&self) {
        let mut state = self.state.lock().unwrap();
        state.accepted = Some("revoked".into());
        state.refreshable = false;
    }

    fn issue(&self, token: &str) {
        let mut state = self.state.lock().unwrap();
        state.issued = token.into();
        state.accepted = Some(token.into());
    }

    fn respond(&self, request: &HttpRequest) -> Reply {
        match (request.method.as_str(), request.url.as_str()) {
            ("GET", "https://mcp.example.test/.well-known/oauth-protected-resource/mcp") => json_reply(
                json!({"resource": "https://mcp.example.test/mcp", "authorization_servers": ["https://auth.example.test"], "scopes_supported": ["read"]}),
                200,
            ),
            ("GET", "https://auth.example.test/.well-known/oauth-authorization-server") => json_reply(
                json!({
                    "issuer": "https://auth.example.test", "authorization_endpoint": "https://auth.example.test/authorize",
                    "token_endpoint": "https://auth.example.test/token", "registration_endpoint": "https://auth.example.test/register",
                    "code_challenge_methods_supported": ["S256"], "authorization_response_iss_parameter_supported": true,
                }),
                200,
            ),
            ("POST", "https://auth.example.test/register") => json_reply(json!({"client_id": "app-client"}), 201),
            ("POST", "https://auth.example.test/token") => {
                let refreshing = String::from_utf8_lossy(request.body.as_deref().unwrap_or_default())
                    .contains("grant_type=refresh_token");
                let state = self.state.lock().unwrap();
                if refreshing && !state.refreshable {
                    return (400, Vec::new(), br#"{"error":"invalid_grant"}"#.to_vec());
                }
                json_reply(
                    json!({"access_token": state.issued, "token_type": "Bearer", "expires_in": 3600, "refresh_token": "refresh-1"}),
                    200,
                )
            }
            ("POST", "https://mcp.example.test/mcp") => {
                let expected = self.state.lock().unwrap().accepted.clone();
                if let Some(expected) = expected
                    && request.header("Authorization") != Some(&format!("Bearer {expected}"))
                {
                    return (
                        401,
                        vec![(
                            "WWW-Authenticate".into(),
                            r#"Bearer resource_metadata="https://mcp.example.test/.well-known/oauth-protected-resource/mcp""#.into(),
                        )],
                        Vec::new(),
                    );
                }
                let message = JsonValue::parse(request.body.as_deref().unwrap()).unwrap();
                let Some(id) = message.get("id").cloned() else { return (202, Vec::new(), Vec::new()) };
                let result = if message.get("method").and_then(JsonValue::as_str) == Some("initialize") {
                    json!({"protocolVersion": PROTOCOL_VERSION, "serverInfo": {"name": "Hosted"}})
                } else {
                    json!({"tools": [
                        {"name": "search", "inputSchema": {}, "annotations": {"readOnlyHint": true}},
                        {"name": "mutate", "inputSchema": {}},
                    ]})
                };
                let id: serde_json::Value = serde_json::from_slice(&id.data()).unwrap();
                json_reply(json!({"jsonrpc": "2.0", "id": id, "result": result}), 200)
            }
            _ => (404, Vec::new(), Vec::new()),
        }
    }
}

#[async_trait]
impl McpHttpPerforming for FakeHostedMcp {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        self.log.lock().unwrap().push(request.clone());
        let (status, headers, body) = self.respond(&request);
        Ok((HttpResponse::new(request.url.clone(), status, headers), body))
    }

    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        let (response, data) = self.data(request).await?;
        let text = String::from_utf8(data).unwrap_or_default();
        let lines: Vec<Result<String, BrainError>> = text.split('\n').map(|line| Ok(line.to_owned())).collect();
        Ok((response, futures::stream::iter(lines).boxed()))
    }
}

#[derive(Default)]
struct FakeBrowser {
    count: Mutex<usize>,
}

impl FakeBrowser {
    fn opened(&self) -> usize {
        *self.count.lock().unwrap()
    }
}

#[async_trait]
impl McpAuthorizationUserAgent for FakeBrowser {
    async fn authorize(&self, make_authorization_url: AuthorizationUrlMaker) -> Result<Url, BrainError> {
        let redirect = Url::parse("http://127.0.0.1:50000/callback").unwrap();
        let url = make_authorization_url(redirect.clone()).await?;
        *self.count.lock().unwrap() += 1;
        let state = urls::query_items(&url)
            .into_iter()
            .find(|(name, _)| name == "state")
            .and_then(|(_, value)| value)
            .unwrap_or_default();
        let mut callback = redirect;
        callback
            .query_pairs_mut()
            .append_pair("code", "code-1")
            .append_pair("state", &state)
            .append_pair("iss", "https://auth.example.test");
        Ok(callback)
    }
}

struct World {
    directory: tempfile::TempDir,
    secrets: Arc<FlakySecretStore>,
}

impl World {
    fn new() -> Self {
        Self { directory: tempfile::tempdir().unwrap(), secrets: Arc::new(FlakySecretStore::default()) }
    }

    fn keychain(&self) -> KeychainStore {
        KeychainStore::new(KEYCHAIN_SERVICE, self.secrets.clone())
    }

    fn make(
        &self,
        host: &Arc<PerryToolHost>,
        remote: &Arc<FakeHostedMcp>,
        browser: &Arc<FakeBrowser>,
    ) -> CustomConnectors {
        CustomConnectors::new(CustomConnectorsParts {
            directory: Some(self.directory.path().to_path_buf()),
            files: Arc::new(StdFileSystem),
            host: host.clone(),
            timeout: Duration::from_secs(20),
            keychain: self.keychain(),
            http: remote.clone(),
            user_agent: browser.clone(),
        })
    }

    fn accounts(&self) -> Vec<String> {
        self.keychain().accounts().unwrap()
    }

    fn saved_list(&self) -> String {
        std::fs::read_to_string(self.directory.path().join("connectors.json")).unwrap()
    }
}

fn host() -> Arc<PerryToolHost> {
    Arc::new(PerryToolHost::new(Vec::new()))
}

fn hosted() -> CustomEndpoint {
    CustomEndpoint::Url(Url::parse("https://mcp.example.test/mcp").unwrap())
}

async fn settled(connectors: &CustomConnectors, id: Uuid) -> Status {
    for _ in 0..200 {
        if let Some(status) = connectors.status().get(&id)
            && *status != Status::Connecting
        {
            return status.clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("connector never settled");
}

fn tier(host: &PerryToolHost, name: &str) -> Option<TrustTier> {
    host.spec(name).map(|spec| spec.tier)
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_server_that_needs_sign_in_opens_the_browser_once_keeps_tokens_in_the_keychain_and_stays_approval_gated()
{
    let world = World::new();
    let host = host();
    let remote = FakeHostedMcp::new(Some("oauth-token"));
    let browser = Arc::new(FakeBrowser::default());
    let connectors = world.make(&host, &remote, &browser);

    let status = connectors.add(CustomConnector::new("Hosted", hosted(), None), None).await;

    assert_eq!(status, Status::Ready { tool_count: 2 });
    assert_eq!(browser.opened(), 1);
    assert_eq!(tier(&host, "mcp.hosted.search"), Some(TrustTier::Green));
    assert_eq!(tier(&host, "mcp.hosted.mutate"), Some(TrustTier::Orange));
    let first = connectors.connectors()[0].clone();
    assert_eq!(first.secret, Some(CustomSecret::Oauth));
    let stored = world.keychain().read_checked(&CustomConnector::account(first.id)).unwrap().unwrap();
    assert!(stored.contains("oauth-token"));
    assert!(stored.contains("refresh-1"));
    let saved = world.saved_list();
    assert!(!saved.contains("oauth-token"));
    assert!(!saved.contains("refresh-1"));

    connectors.remove(first.id);
    assert_eq!(world.accounts(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_reconnecting_at_launch_reuses_the_stored_token_without_the_browser() {
    let world = World::new();
    let remote = FakeHostedMcp::new(Some("oauth-token"));
    let browser = Arc::new(FakeBrowser::default());
    let first = world.make(&host(), &remote, &browser);
    first.add(CustomConnector::new("Hosted", hosted(), None), None).await;
    first.disconnect_all();

    let host = host();
    let relaunched = world.make(&host, &remote, &browser);
    relaunched.connect_all();
    let id = relaunched.connectors()[0].id;

    let status = settled(&relaunched, id).await;
    assert_eq!(status, Status::Ready { tool_count: 2 });
    assert_eq!(browser.opened(), 1);
    assert!(host.spec("mcp.hosted.mutate").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_revoked_sign_in_waits_for_the_user_at_launch_and_signs_in_on_reconnect() {
    let world = World::new();
    let remote = FakeHostedMcp::new(Some("oauth-token"));
    let browser = Arc::new(FakeBrowser::default());
    let first = world.make(&host(), &remote, &browser);
    first.add(CustomConnector::new("Hosted", hosted(), None), None).await;
    first.disconnect_all();
    remote.revoke_everything();

    let relaunched = world.make(&host(), &remote, &browser);
    relaunched.connect_all();
    let id = relaunched.connectors()[0].id;
    let waiting = settled(&relaunched, id).await;

    assert_eq!(waiting, Status::Failed("The server needs you to sign in.".into()));
    assert_eq!(browser.opened(), 1);

    remote.issue("oauth-token-2");
    relaunched.reconnect(id, true);
    let status = settled(&relaunched, id).await;
    assert_eq!(status, Status::Ready { tool_count: 2 });
    assert_eq!(browser.opened(), 2);
    assert!(world.keychain().read_checked(&CustomConnector::account(id)).unwrap().unwrap().contains("oauth-token-2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_refreshed_sign_in_that_cannot_be_saved_keeps_the_connector_working_and_asks_to_reconnect() {
    let world = World::new();
    let remote = FakeHostedMcp::new(Some("oauth-token"));
    let browser = Arc::new(FakeBrowser::default());
    let first = world.make(&host(), &remote, &browser);
    first.add(CustomConnector::new("Hosted", hosted(), None), None).await;
    first.disconnect_all();
    remote.issue("rotated");
    world.secrets.refuse(true, false);

    let host = host();
    let relaunched = world.make(&host, &remote, &browser);
    relaunched.connect_all();
    let id = relaunched.connectors()[0].id;
    let status = settled(&relaunched, id).await;

    assert_eq!(status, Status::Ready { tool_count: 2 });
    assert!(host.spec("mcp.hosted.mutate").is_some());
    assert_eq!(browser.opened(), 1);
    for _ in 0..100 {
        if relaunched.sign_in_not_saved().contains(&id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(relaunched.sign_in_not_saved(), BTreeSet::from([id]));

    world.secrets.refuse(false, false);
    relaunched.reconnect(id, true);
    let again = settled(&relaunched, id).await;
    assert_eq!(again, Status::Ready { tool_count: 2 });
    assert!(relaunched.sign_in_not_saved().is_empty());
    let saved = world.secrets.read(KEYCHAIN_SERVICE, &CustomConnector::account(id)).unwrap().unwrap();
    assert!(String::from_utf8(saved).unwrap().contains("rotated"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_save_failure_reported_after_the_connector_was_removed_is_ignored() {
    let world = World::new();
    let remote = FakeHostedMcp::new(Some("oauth-token"));
    let first = world.make(&host(), &remote, &Arc::new(FakeBrowser::default()));
    first.add(CustomConnector::new("Hosted", hosted(), None), None).await;
    first.disconnect_all();
    remote.issue("rotated");
    world.secrets.refuse(true, true);

    let relaunched = world.make(&host(), &remote, &Arc::new(FakeBrowser::default()));
    relaunched.connect_all();
    relaunched.remove(relaunched.connectors()[0].id);
    let refreshes = || {
        remote
            .requests()
            .iter()
            .filter(|request| {
                String::from_utf8_lossy(request.body.as_deref().unwrap_or_default())
                    .contains("grant_type=refresh_token")
            })
            .count()
    };
    for _ in 0..100 {
        if refreshes() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert!(refreshes() > 0);
    assert!(relaunched.sign_in_not_saved().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_static_bearer_token_still_works_and_never_opens_the_browser() {
    let world = World::new();
    let remote = FakeHostedMcp::new(Some("static-key"));
    let browser = Arc::new(FakeBrowser::default());
    let connectors = world.make(&host(), &remote, &browser);

    let status = connectors.add(CustomConnector::new("Hosted", hosted(), None), Some("static-key")).await;

    assert_eq!(status, Status::Ready { tool_count: 2 });
    assert_eq!(connectors.connectors()[0].secret, Some(CustomSecret::Bearer));
    assert_eq!(browser.opened(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_wrong_bearer_token_is_reported_as_rejected_not_as_a_sign_in_prompt() {
    let world = World::new();
    let remote = FakeHostedMcp::new(Some("static-key"));
    let browser = Arc::new(FakeBrowser::default());
    let connectors = world.make(&host(), &remote, &browser);

    let status = connectors.add(CustomConnector::new("Hosted", hosted(), None), Some("wrong")).await;

    assert_eq!(status, Status::Failed("The server didn’t accept your key.".into()));
    assert_eq!(browser.opened(), 0);
    assert!(connectors.connectors().is_empty());
    assert_eq!(world.accounts(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_server_without_authorization_needs_no_sign_in_and_stores_nothing() {
    let world = World::new();
    let browser = Arc::new(FakeBrowser::default());
    let connectors = world.make(&host(), &FakeHostedMcp::new(None), &browser);

    let status = connectors.add(CustomConnector::new("Hosted", hosted(), None), None).await;

    assert_eq!(status, Status::Ready { tool_count: 2 });
    assert_eq!(browser.opened(), 0);
    assert_eq!(connectors.connectors()[0].secret, None);
    assert_eq!(world.accounts(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn tokens_never_reach_the_connectors_slice_or_the_saved_list() {
    let world = World::new();
    let remote = FakeHostedMcp::new(Some("oauth-token"));
    let browser = Arc::new(FakeBrowser::default());
    let connectors = world.make(&host(), &remote, &browser);
    let mut slices = connectors.subscribe();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorder = seen.clone();
    let watcher = tokio::spawn(async move {
        while slices.changed().await.is_ok() {
            let slice = slices.borrow_and_update().clone();
            recorder.lock().unwrap().push(serde_json::to_string(&slice).unwrap());
        }
    });

    connectors.add(CustomConnector::new("Hosted", hosted(), None), None).await;
    connectors.add(CustomConnector::new("Keyed", hosted(), None), Some("static-key-123")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    watcher.abort();

    let slices = seen.lock().unwrap().clone();
    assert!(!slices.is_empty());
    for (secret, slice) in ["oauth-token", "refresh-1", "static-key-123"]
        .iter()
        .flat_map(|secret| slices.iter().map(move |slice| (secret, slice)))
    {
        assert!(!slice.contains(secret), "a token reached the connectors slice");
    }
    let saved = world.saved_list();
    for secret in ["oauth-token", "refresh-1", "static-key-123"] {
        assert!(!saved.contains(secret), "a token reached connectors.json");
    }
    let stored = String::from_utf8(world.secrets.everything()).unwrap();
    assert!(stored.contains("oauth-token"));
}
