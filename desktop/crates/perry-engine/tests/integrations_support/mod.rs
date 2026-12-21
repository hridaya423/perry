#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

use async_trait::async_trait;
use futures::future::BoxFuture;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpRequest, HttpResponse, urls};
use perry_brain::mcp::authorization::{AuthorizationUrlMaker, McpAuthorizationUserAgent};
use perry_core::keychain_store::KeychainStore;
use perry_engine::integrations::catalog::{RemoteIntegrationDefinition, RemoteIntegrationPermissionStore, definition};
use perry_engine::integrations::oauth::{HttpTransport, OAuthCoordinator};
use perry_engine::integrations::oauth_credentials::{INTEGRATIONS_SERVICE, OAuthCredentialStore};
use perry_platform::defaults::MemoryDefaults;
use perry_platform::testing::MemorySecretStore;
use perry_platform::testing::auth_session::ScriptedAuthSession;
use perry_platform::testing::url_opener::RecordingUrlOpener;
use perry_platform::{SecretStore, SecretStoreError};
use url::Url;

pub fn catalog(id: &str) -> RemoteIntegrationDefinition {
    definition(id).unwrap()
}

pub fn keychain(service: &str) -> (KeychainStore, Arc<MemorySecretStore>) {
    let store = Arc::new(MemorySecretStore::default());
    (KeychainStore::new(service, store.clone()), store)
}

pub fn credential_store() -> OAuthCredentialStore {
    OAuthCredentialStore::new(keychain(INTEGRATIONS_SERVICE).0)
}

pub fn permissions() -> RemoteIntegrationPermissionStore {
    RemoteIntegrationPermissionStore::new(Arc::new(MemoryDefaults::default()))
}

/// The form fields of a request body.
pub fn fields(request: &HttpRequest) -> BTreeMap<String, String> {
    let body = String::from_utf8(request.body.clone().unwrap_or_default()).unwrap();
    if body.is_empty() {
        return BTreeMap::new();
    }
    body.split('&')
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (urls::percent_decode(name), urls::percent_decode(value))
        })
        .collect()
}

pub fn query(url: &Url, name: &str) -> Option<String> {
    urls::query_items(url).into_iter().find(|(key, _)| key == name).and_then(|(_, value)| value)
}

type Handler = Arc<dyn Fn(&HttpRequest, usize) -> Result<(u16, String), BrainError> + Send + Sync>;

/// A provider that answers each request from a script, and remembers every request.
#[derive(Clone)]
pub struct ScriptedTransport {
    requests: Arc<Mutex<Vec<HttpRequest>>>,
    handler: Handler,
}

impl ScriptedTransport {
    pub fn new(handler: impl Fn(&HttpRequest, usize) -> (u16, String) + Send + Sync + 'static) -> Self {
        Self::fallible(move |request, index| Ok(handler(request, index)))
    }

    pub fn fallible(
        handler: impl Fn(&HttpRequest, usize) -> Result<(u16, String), BrainError> + Send + Sync + 'static,
    ) -> Self {
        Self { requests: Arc::new(Mutex::new(Vec::new())), handler: Arc::new(handler) }
    }

    pub fn always(status: u16, body: &str) -> Self {
        let body = body.to_owned();
        Self::new(move |_, _| (status, body.clone()))
    }

    pub fn unreachable() -> Self {
        Self::fallible(|_, _| Err(BrainError::other("The Internet connection appears to be offline.")))
    }

    pub fn all(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn transport(&self) -> HttpTransport {
        let this = self.clone();
        Arc::new(move |request: HttpRequest| {
            let index = {
                let mut requests = this.requests.lock().unwrap();
                requests.push(request.clone());
                requests.len() - 1
            };
            let outcome = (this.handler)(&request, index);
            let url = request.url.clone();
            Box::pin(async move {
                let (status, body) = outcome?;
                Ok((body.into_bytes(), HttpResponse::new(url, status, Vec::new())))
            })
        })
    }
}

/// The browser: returns to `callback_base` with a code and the request's state (or a forged one).
pub struct FakeAgent {
    url: Mutex<Option<Url>>,
    redirect: Url,
    callback_base: Url,
    code: String,
    corrupt_state: bool,
}

impl FakeAgent {
    pub fn new(redirect: &str) -> Arc<Self> {
        Self::with(redirect, None, "code-1", false)
    }

    pub fn with(redirect: &str, callback_base: Option<&str>, code: &str, corrupt_state: bool) -> Arc<Self> {
        let redirect = Url::parse(redirect).unwrap();
        Arc::new(Self {
            url: Mutex::new(None),
            callback_base: callback_base.map(|base| Url::parse(base).unwrap()).unwrap_or_else(|| redirect.clone()),
            redirect,
            code: code.into(),
            corrupt_state,
        })
    }

    pub fn authorization_url(&self) -> Option<Url> {
        self.url.lock().unwrap().clone()
    }

    pub fn query(&self, name: &str) -> Option<String> {
        query(&self.authorization_url()?, name)
    }
}

#[async_trait]
impl McpAuthorizationUserAgent for FakeAgent {
    async fn authorize(&self, make_authorization_url: AuthorizationUrlMaker) -> Result<Url, BrainError> {
        let made = make_authorization_url(self.redirect.clone()).await?;
        *self.url.lock().unwrap() = Some(made.clone());
        let state = query(&made, "state").unwrap_or_default();
        let mut callback = self.callback_base.clone();
        callback
            .query_pairs_mut()
            .clear()
            .append_pair("code", &self.code)
            .append_pair("state", if self.corrupt_state { "forged" } else { &state });
        Ok(callback)
    }
}

pub const CUSTOM_REDIRECT: &str = "dev.perry.perry:/oauth/callback";

/// The Mac test's coordinator: injected browser agents, opener, transport and a recording sleep.
pub struct CoordinatorParts {
    pub store: OAuthCredentialStore,
    pub session: Option<Arc<FakeAgent>>,
    pub loopback: Option<Arc<FakeAgent>>,
    pub opened: Arc<Mutex<Vec<String>>>,
    pub sleeps: Arc<Mutex<Vec<String>>>,
}

impl Default for CoordinatorParts {
    fn default() -> Self {
        Self {
            store: credential_store(),
            session: None,
            loopback: None,
            opened: Arc::new(Mutex::new(Vec::new())),
            sleeps: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

pub fn platform_coordinator(store: OAuthCredentialStore) -> OAuthCoordinator {
    OAuthCoordinator::new(store, Arc::new(ScriptedAuthSession::default()), Arc::new(RecordingUrlOpener::default()))
}

pub fn make_coordinator(parts: CoordinatorParts, transport: &ScriptedTransport) -> OAuthCoordinator {
    let session = parts.session.clone();
    let opened = parts.opened.clone();
    let sleeps = parts.sleeps.clone();
    platform_coordinator(parts.store)
        .with_session_agent(Arc::new(move |redirect: Url| -> Arc<dyn McpAuthorizationUserAgent> {
            match &session {
                Some(agent) => agent.clone(),
                None => FakeAgent::new(redirect.as_str()),
            }
        }))
        .with_loopback_agent(parts.loopback.unwrap_or_else(|| FakeAgent::new("http://127.0.0.1:1/callback")))
        .with_open_url(Arc::new(move |url: &Url| {
            opened.lock().unwrap().push(url.as_str().to_owned());
            true
        }))
        .with_transport(transport.transport())
        .with_sleep(Arc::new(move |duration: Duration| -> BoxFuture<'static, Result<(), BrainError>> {
            sleeps.lock().unwrap().push(format!("{duration:?}"));
            Box::pin(async { Ok(()) })
        }))
}

/// `FlakyCredentialBackend`, as a secret store: can refuse saves or deletes, and notes which
/// threads called it.
#[derive(Default)]
pub struct FlakySecretStore {
    values: Mutex<BTreeMap<(String, String), Vec<u8>>>,
    refuses_saves: Mutex<bool>,
    refuses_deletes: Mutex<bool>,
    pub threads: Mutex<BTreeSet<String>>,
}

pub const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

impl FlakySecretStore {
    pub fn refuse(&self, saves: bool, deletes: bool) {
        *self.refuses_saves.lock().unwrap() = saves;
        *self.refuses_deletes.lock().unwrap() = deletes;
    }

    pub fn accounts_list(&self) -> Vec<String> {
        self.values.lock().unwrap().keys().map(|(_, account)| account.clone()).collect()
    }

    pub fn everything(&self) -> Vec<u8> {
        self.values.lock().unwrap().values().flatten().copied().collect()
    }

    fn note(&self) {
        self.threads.lock().unwrap().insert(format!("{:?}", std::thread::current().id()));
    }

    pub fn called_on(&self, thread: ThreadId) -> bool {
        self.threads.lock().unwrap().contains(&format!("{thread:?}"))
    }
}

impl SecretStore for FlakySecretStore {
    fn save(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), SecretStoreError> {
        self.note();
        if *self.refuses_saves.lock().unwrap() {
            return Err(SecretStoreError::new(ERR_SEC_INTERACTION_NOT_ALLOWED));
        }
        self.values.lock().unwrap().insert((service.into(), account.into()), secret.to_vec());
        Ok(())
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretStoreError> {
        self.note();
        Ok(self.values.lock().unwrap().get(&(service.to_owned(), account.to_owned())).cloned())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretStoreError> {
        self.note();
        if *self.refuses_deletes.lock().unwrap() {
            return Err(SecretStoreError::new(ERR_SEC_INTERACTION_NOT_ALLOWED));
        }
        self.values.lock().unwrap().remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>, SecretStoreError> {
        self.note();
        Ok(self
            .values
            .lock()
            .unwrap()
            .keys()
            .filter(|(candidate, _)| candidate == service)
            .map(|(_, account)| account.clone())
            .collect())
    }
}

/// The Swift tests' `fake-mcp-server.py`: answers `initialize` and lists a read-only `search` tool
/// and a `mutate` tool on stdin and stdout.
pub fn serve_fake_mcp() {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(b"\n");
    let _ = out.flush();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        let Ok(request) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
        let Some(id) = request.get("id").filter(|id| !id.is_null()).cloned() else { continue };
        let result = match request.get("method").and_then(serde_json::Value::as_str).unwrap_or("") {
            "initialize" => serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "Fake Tools", "version": "1.0"},
            }),
            "tools/list" => serde_json::json!({"tools": [
                {"name": "search", "description": "Search things", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}},
                {"name": "mutate", "description": "Change things", "inputSchema": {"type": "object"}},
            ]}),
            _ => serde_json::json!({}),
        };
        let reply = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
        let _ = writeln!(out, "{reply}");
        let _ = out.flush();
    }
}

/// A command line that starts this test executable as one of its `#[ignore]`d fixture servers.
pub fn fixture_command(fixture: &str) -> String {
    let exe = std::env::current_exe().unwrap();
    let exe = exe.to_string_lossy();
    let arguments = format!("--ignored --exact --nocapture --test-threads=1 {fixture}");
    if cfg!(windows) { format!("\"{exe}\" {arguments}") } else { format!("exec '{exe}' {arguments}") }
}
