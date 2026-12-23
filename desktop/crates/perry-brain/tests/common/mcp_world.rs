use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpRequest, HttpResponse, LineStream};
use perry_brain::mcp::authorization::{
    AuthorizationUrlMaker, McpAuthChallenge, McpAuthError, McpAuthorizationUserAgent, McpAuthorizer, McpOAuthCredential,
};
use perry_brain::mcp::connector::McpHttpPerforming;
use perry_core::Date;
use url::Url;

pub const MCP_URL: &str = "https://mcp.linear.app/mcp";
pub const ISSUER: &str = "https://mcp.linear.app";
pub const REDIRECT: &str = "http://127.0.0.1:53682/callback";

pub fn mcp_url() -> Url {
    Url::parse(MCP_URL).unwrap()
}

pub fn clock() -> Date {
    Date::from_unix(1_800_000_000.0)
}

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(super::fixtures().join("linear-mcp").join(format!("{name}.json"))).unwrap()
}

pub fn fixture_object(name: &str) -> serde_json::Map<String, serde_json::Value> {
    match serde_json::from_slice(&fixture(name)).unwrap() {
        serde_json::Value::Object(map) => map,
        _ => panic!("fixture {name} is not an object"),
    }
}

/// `String.removingPercentEncoding`: decodes `%XX` and leaves `+` alone.
pub fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn form(request: &HttpRequest) -> HashMap<String, Option<String>> {
    let body = String::from_utf8(request.body.clone().unwrap_or_default()).unwrap_or_default();
    let mut fields = HashMap::new();
    for pair in body.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        fields.insert(key.to_owned(), percent_decode(value));
    }
    fields
}

pub fn form_field(request: &HttpRequest, key: &str) -> Option<String> {
    form(request).get(key).cloned().flatten()
}

pub fn query(url: &Url) -> HashMap<String, String> {
    let mut items = HashMap::new();
    for pair in url.query().unwrap_or("").split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(key).unwrap_or_default();
        assert!(!items.contains_key(&key), "duplicate query item {key}");
        items.insert(key, percent_decode(value).unwrap_or_default());
    }
    items
}

pub type Reply = (u16, Vec<(String, String)>, Vec<u8>);
type Route = Arc<dyn Fn(&HttpRequest) -> Reply + Send + Sync>;

#[derive(Default)]
pub struct FakeWorld {
    routes: Mutex<HashMap<String, Route>>,
    log: Mutex<Vec<HttpRequest>>,
}

impl FakeWorld {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.log.lock().unwrap().clone()
    }

    pub fn urls(&self, method: &str) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|request| request.method == method)
            .map(|request| request.url.to_string())
            .collect()
    }

    pub fn route(&self, method: &str, url: &str, reply: impl Fn(&HttpRequest) -> Reply + Send + Sync + 'static) {
        self.routes.lock().unwrap().insert(format!("{method} {url}"), Arc::new(reply));
    }

    pub fn serve(&self, method: &str, url: &str, body: Vec<u8>) {
        self.route(method, url, move |_| (200, json_headers(), body.clone()));
    }
}

pub fn json_headers() -> Vec<(String, String)> {
    vec![("Content-Type".into(), "application/json".into())]
}

#[async_trait]
impl McpHttpPerforming for FakeWorld {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        let route = {
            self.log.lock().unwrap().push(request.clone());
            self.routes.lock().unwrap().get(&format!("{} {}", request.method, request.url)).cloned()
        };
        let (status, headers, body) = route.map(|route| route(&request)).unwrap_or((404, Vec::new(), Vec::new()));
        Ok((HttpResponse::new(request.url.clone(), status, headers), body))
    }

    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        let (response, data) = self.data(request).await?;
        let text = String::from_utf8(data).unwrap_or_default();
        let lines: Vec<Result<String, BrainError>> = text.split('\n').map(|line| Ok(line.to_owned())).collect();
        Ok((response, futures::stream::iter(lines).boxed()))
    }
}

type Respond = Arc<dyn Fn(&Url) -> Url + Send + Sync>;

pub struct FakeUserAgent {
    opened: Mutex<Option<Url>>,
    respond: Mutex<Respond>,
}

impl FakeUserAgent {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            opened: Mutex::new(None),
            respond: Mutex::new(Arc::new(|url| {
                let state = query(url).get("state").cloned().unwrap_or_default();
                callback(&[("code", "auth-code"), ("state", &state), ("iss", ISSUER)])
            })),
        })
    }

    pub fn respond(&self, respond: impl Fn(&Url) -> Url + Send + Sync + 'static) {
        *self.respond.lock().unwrap() = Arc::new(respond);
    }

    pub fn authorization_url(&self) -> Option<Url> {
        self.opened.lock().unwrap().clone()
    }
}

#[async_trait]
impl McpAuthorizationUserAgent for FakeUserAgent {
    async fn authorize(&self, make_authorization_url: AuthorizationUrlMaker) -> Result<Url, BrainError> {
        let url = make_authorization_url(Url::parse(REDIRECT).unwrap()).await?;
        *self.opened.lock().unwrap() = Some(url.clone());
        let respond = self.respond.lock().unwrap().clone();
        Ok(respond(&url))
    }
}

pub fn callback(items: &[(&str, &str)]) -> Url {
    let query = items.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join("&");
    Url::parse(&format!("{REDIRECT}?{query}")).unwrap()
}

pub fn token_reply(access: &str, refresh: Option<&str>, expires_in: i64) -> Reply {
    let mut fields = serde_json::json!({"access_token": access, "token_type": "Bearer", "expires_in": expires_in, "scope": "read write"});
    if let Some(refresh) = refresh {
        fields["refresh_token"] = serde_json::Value::from(refresh);
    }
    (200, json_headers(), serde_json::to_vec(&fields).unwrap())
}

pub fn default_token_reply() -> Reply {
    token_reply("at-1", Some("rt-1"), 3600)
}

pub fn linear_world() -> Arc<FakeWorld> {
    let world = FakeWorld::new();
    world.serve(
        "GET",
        "https://mcp.linear.app/.well-known/oauth-protected-resource/mcp",
        fixture("protected-resource"),
    );
    world.serve(
        "GET",
        "https://mcp.linear.app/.well-known/oauth-authorization-server",
        fixture("authorization-server"),
    );
    world.route("POST", "https://mcp.linear.app/register", |_| {
        (201, json_headers(), br#"{"client_id":"dcr-client","token_endpoint_auth_method":"none"}"#.to_vec())
    });
    world.route("POST", "https://mcp.linear.app/token", |_| default_token_reply());
    world
}

pub fn linear_challenge() -> McpAuthChallenge {
    McpAuthChallenge::new(
        Some(Url::parse("https://mcp.linear.app/.well-known/oauth-protected-resource/mcp").unwrap()),
        Some("read write".into()),
    )
}

pub fn authorizer(world: &Arc<FakeWorld>, agent: &Arc<FakeUserAgent>, metadata: Option<Url>) -> McpAuthorizer {
    McpAuthorizer::new(agent.clone(), world.clone(), "Perry", metadata, Arc::new(clock))
}

pub fn credential(expires_in: f64, refresh: Option<&str>) -> McpOAuthCredential {
    McpOAuthCredential {
        access_token: "at-1".into(),
        refresh_token: refresh.map(str::to_owned),
        expires_at: Some(clock().adding(expires_in)),
        client_id: "dcr-client".into(),
        issuer: ISSUER.into(),
        token_endpoint: Url::parse("https://mcp.linear.app/token").unwrap(),
        resource: MCP_URL.into(),
        scope: Some("read write".into()),
    }
}

pub fn default_credential() -> McpOAuthCredential {
    credential(3600.0, Some("rt-1"))
}

pub async fn assert_sign_in_fails(
    expected: McpAuthError,
    world: &Arc<FakeWorld>,
    agent: &Arc<FakeUserAgent>,
    challenge: &McpAuthChallenge,
) {
    match authorizer(world, agent, None).sign_in(&mcp_url(), challenge).await {
        Ok(credential) => panic!("expected {expected:?}, got {credential:?}"),
        Err(error) => assert_eq!(error, BrainError::McpAuth(expected)),
    }
}
