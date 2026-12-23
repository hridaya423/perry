mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::mcp_world::*;
use common::{obj, s};
use perry_brain::error::BrainError;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::mcp::connector::{HttpMcpTransport, McpConnector, McpTransport};
use perry_brain::mcp::oauth_session::McpOAuthSession;
use perry_brain::mcp::server::PROTOCOL_VERSION;

fn gated_server(world: &Arc<FakeWorld>, token: impl Fn() -> String + Send + Sync + 'static) {
    world.route("POST", MCP_URL, move |request| {
        if request.header("Authorization") != Some(format!("Bearer {}", token()).as_str()) {
            return (
                401,
                vec![(
                    "WWW-Authenticate".into(),
                    r#"Bearer resource_metadata="https://mcp.linear.app/.well-known/oauth-protected-resource/mcp", scope="read write""#.into(),
                )],
                Vec::new(),
            );
        }
        let message = JsonValue::parse(request.body.as_deref().unwrap()).unwrap();
        let Some(id) = message.get("id").cloned() else { return (202, Vec::new(), Vec::new()) };
        let result = match message.at("method").str() {
            Some("initialize") => obj([("protocolVersion", s(PROTOCOL_VERSION)), ("serverInfo", obj([("name", s("Linear"))]))]),
            _ => obj([(
                "tools",
                JsonValue::Array(vec![
                    obj([
                        ("name", s("list_issues")),
                        ("inputSchema", JsonValue::empty_object()),
                        ("annotations", obj([("readOnlyHint", JsonValue::Bool(true))])),
                    ]),
                    obj([("name", s("save_issue")), ("inputSchema", JsonValue::empty_object())]),
                ]),
            )]),
        };
        (200, json_headers(), obj([("jsonrpc", s("2.0")), ("id", id), ("result", result)]).data())
    });
}

fn session(world: &Arc<FakeWorld>) -> Arc<McpOAuthSession> {
    Arc::new(McpOAuthSession::new(
        default_credential(),
        world.clone(),
        Arc::new(clock),
        Arc::new(|_| Ok(())),
        Arc::new(|| {}),
    ))
}

fn mcp_authorizations(world: &FakeWorld) -> Vec<Option<String>> {
    world
        .requests()
        .into_iter()
        .filter(|request| request.url == mcp_url())
        .map(|request| request.header("Authorization").map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn test_an_unauthenticated_server_surfaces_its_challenge_and_sign_in_unlocks_approval_gated_tools() {
    let world = linear_world();
    gated_server(&world, || "at-1".into());

    let anonymous = Arc::new(HttpMcpTransport::new(mcp_url(), BTreeMap::new(), None, world.clone()).unwrap());
    let probe = McpConnector::new(anonymous, "test");
    let challenge = match probe.initialize().await {
        Err(BrainError::McpUnauthorized(error)) => Some(error.challenge),
        other => panic!("expected a 401, got {other:?}"),
    };
    assert_eq!(challenge, Some(linear_challenge()));

    let signed_in =
        authorizer(&world, &FakeUserAgent::new(), None).sign_in(&mcp_url(), &challenge.unwrap()).await.unwrap();
    let session = Arc::new(McpOAuthSession::new(
        signed_in,
        world.clone(),
        Arc::new(clock),
        Arc::new(|_| Ok(())),
        Arc::new(|| {}),
    ));
    let connector = McpConnector::new(
        Arc::new(HttpMcpTransport::new(mcp_url(), BTreeMap::new(), Some(session), world.clone()).unwrap()),
        "test",
    );
    connector.initialize().await.unwrap();
    let tools = connector.make_executors(Some("Linear"), &BTreeMap::new()).await.unwrap();

    let mut described: Vec<_> =
        tools.iter().map(|tool| format!("{} {}", tool.spec().name, tool.spec().tier.raw_value())).collect();
    described.sort();
    assert_eq!(described, ["mcp.linear.list_issues green", "mcp.linear.save_issue orange"]);
    assert_eq!(mcp_authorizations(&world).into_iter().skip(1).flatten().next().as_deref(), Some("Bearer at-1"));
}

#[tokio::test]
async fn test_a401_with_a_stored_session_refreshes_once_and_retries() {
    let world = FakeWorld::new();
    gated_server(&world, || "at-2".into());
    world.route("POST", "https://mcp.linear.app/token", |_| token_reply("at-2", Some("rt-2"), 3600));
    let transport = HttpMcpTransport::new(mcp_url(), BTreeMap::new(), Some(session(&world)), world.clone()).unwrap();

    transport.request("initialize", None).await.unwrap();

    assert_eq!(mcp_authorizations(&world), [Some("Bearer at-1".to_owned()), Some("Bearer at-2".to_owned())]);
    assert_eq!(world.urls("POST").iter().filter(|url| url.ends_with("/token")).count(), 1);
}

#[tokio::test]
async fn test_a_still_rejected_token_after_refresh_surfaces_the_challenge_instead_of_looping() {
    let world = FakeWorld::new();
    gated_server(&world, || "never".into());
    world.route("POST", "https://mcp.linear.app/token", |_| token_reply("at-2", Some("rt-2"), 3600));
    let transport = HttpMcpTransport::new(mcp_url(), BTreeMap::new(), Some(session(&world)), world.clone()).unwrap();

    match transport.request("initialize", None).await {
        Err(BrainError::McpUnauthorized(error)) => assert_eq!(error.challenge, linear_challenge()),
        other => panic!("expected a 401, got {other:?}"),
    }
    assert_eq!(world.requests().iter().filter(|request| request.url == mcp_url()).count(), 2);
}

#[tokio::test]
async fn test_a_revoked_refresh_token_surfaces_as_unauthorized() {
    let world = FakeWorld::new();
    gated_server(&world, || "never".into());
    world
        .route("POST", "https://mcp.linear.app/token", |_| (400, Vec::new(), br#"{"error":"invalid_grant"}"#.to_vec()));
    let transport = HttpMcpTransport::new(mcp_url(), BTreeMap::new(), Some(session(&world)), world.clone()).unwrap();

    match transport.request("initialize", None).await {
        Err(BrainError::McpUnauthorized(_)) => {}
        other => panic!("expected a 401, got {other:?}"),
    }
}

#[tokio::test]
async fn test_static_bearer_headers_still_work() {
    let world = FakeWorld::new();
    gated_server(&world, || "static-key".into());
    let transport = HttpMcpTransport::new(
        mcp_url(),
        BTreeMap::from([("Authorization".to_owned(), "Bearer static-key".to_owned())]),
        None,
        world.clone(),
    )
    .unwrap();

    let result = transport.request("initialize", None).await.unwrap();

    assert_eq!(result.at("serverInfo").at("name").str(), Some("Linear"));
}
