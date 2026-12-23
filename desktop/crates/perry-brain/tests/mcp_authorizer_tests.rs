mod common;

use base64::Engine;
use common::mcp_world::*;
use perry_brain::mcp::authorization::{McpAuthChallenge, McpAuthError, McpOAuthCredential};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

fn modified(name: &str, change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Vec<u8> {
    let mut object = fixture_object(name);
    change(&mut object);
    serde_json::to_vec(&Value::Object(object)).unwrap()
}

#[tokio::test]
async fn test_signs_in_through_discovery_registration_pkce_and_token_exchange() {
    let world = linear_world();
    let agent = FakeUserAgent::new();

    let result = authorizer(&world, &agent, None).sign_in(&mcp_url(), &linear_challenge()).await.unwrap();

    assert_eq!(
        world.requests().iter().map(|request| format!("{} {}", request.method, request.url)).collect::<Vec<_>>(),
        [
            "GET https://mcp.linear.app/.well-known/oauth-protected-resource/mcp",
            "GET https://mcp.linear.app/.well-known/oauth-authorization-server",
            "POST https://mcp.linear.app/register",
            "POST https://mcp.linear.app/token",
        ]
    );

    let requests = world.requests();
    let registration: Value = serde_json::from_slice(requests[2].body.as_deref().unwrap()).unwrap();
    assert_eq!(registration["redirect_uris"], serde_json::json!([REDIRECT]));
    assert_eq!(registration["application_type"], "native");
    assert_eq!(registration["token_endpoint_auth_method"], "none");
    assert_eq!(registration["client_name"], "Perry");
    assert_eq!(registration["grant_types"], serde_json::json!(["authorization_code", "refresh_token"]));

    let authorization_url = agent.authorization_url().unwrap();
    let authorization = query(&authorization_url);
    assert_eq!(authorization_url.host_str(), Some("mcp.linear.app"));
    assert_eq!(authorization_url.path(), "/authorize");
    assert_eq!(authorization.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(authorization.get("client_id").map(String::as_str), Some("dcr-client"));
    assert_eq!(authorization.get("redirect_uri").map(String::as_str), Some(REDIRECT));
    assert_eq!(authorization.get("resource").map(String::as_str), Some("https://mcp.linear.app/mcp"));
    assert_eq!(authorization.get("scope").map(String::as_str), Some("read write"));
    assert_eq!(authorization.get("code_challenge_method").map(String::as_str), Some("S256"));
    assert!(authorization.get("state").map(|state| state.chars().count()).unwrap_or(0) >= 16);

    let token = &requests[3];
    assert_eq!(form_field(token, "grant_type").as_deref(), Some("authorization_code"));
    assert_eq!(form_field(token, "code").as_deref(), Some("auth-code"));
    assert_eq!(form_field(token, "client_id").as_deref(), Some("dcr-client"));
    assert_eq!(form_field(token, "redirect_uri").as_deref(), Some(REDIRECT));
    assert_eq!(form_field(token, "resource").as_deref(), Some("https://mcp.linear.app/mcp"));
    let verifier = form_field(token, "code_verifier").unwrap();
    assert!(verifier.chars().count() >= 43);
    let challenge = base64::engine::general_purpose::STANDARD
        .encode(Sha256::digest(verifier.as_bytes()))
        .replace('+', "-")
        .replace('/', "_")
        .replace('=', "");
    assert_eq!(authorization.get("code_challenge"), Some(&challenge));

    assert_eq!(
        result,
        McpOAuthCredential {
            access_token: "at-1".into(),
            refresh_token: Some("rt-1".into()),
            expires_at: Some(clock().adding(3600.0)),
            client_id: "dcr-client".into(),
            issuer: ISSUER.into(),
            token_endpoint: Url::parse("https://mcp.linear.app/token").unwrap(),
            resource: "https://mcp.linear.app/mcp".into(),
            scope: Some("read write".into()),
        }
    );
}

#[tokio::test]
async fn test_uses_the_client_metadata_document_when_the_server_supports_it_and_never_registers() {
    let world = linear_world();
    let agent = FakeUserAgent::new();
    let document = Url::parse("https://perry.example/oauth/client.json").unwrap();

    let result =
        authorizer(&world, &agent, Some(document.clone())).sign_in(&mcp_url(), &linear_challenge()).await.unwrap();

    assert_eq!(result.client_id, document.as_str());
    assert_eq!(
        query(&agent.authorization_url().unwrap()).get("client_id").map(String::as_str),
        Some(document.as_str())
    );
    assert_eq!(form_field(world.requests().last().unwrap(), "client_id").as_deref(), Some(document.as_str()));
    assert!(world.urls("POST").iter().all(|url| !url.ends_with("/register")));
}

#[tokio::test]
async fn test_falls_back_to_well_known_uris_when_the_challenge_has_no_metadata_url() {
    let world = linear_world();

    authorizer(&world, &FakeUserAgent::new(), None)
        .sign_in(&mcp_url(), &McpAuthChallenge::new(None, None))
        .await
        .unwrap();

    assert_eq!(
        world.urls("GET").first().map(String::as_str),
        Some("https://mcp.linear.app/.well-known/oauth-protected-resource/mcp")
    );
    let root = FakeWorld::new();
    root.serve(
        "GET",
        "https://mcp.linear.app/.well-known/oauth-protected-resource",
        br#"{"resource":"https://mcp.linear.app/mcp","authorization_servers":["https://mcp.linear.app"],"scopes_supported":["read"]}"#.to_vec(),
    );
    root.serve("GET", "https://mcp.linear.app/.well-known/oauth-authorization-server", fixture("authorization-server"));
    root.route("POST", "https://mcp.linear.app/register", |_| (201, Vec::new(), br#"{"client_id":"c"}"#.to_vec()));
    root.route("POST", "https://mcp.linear.app/token", |_| default_token_reply());
    let agent = FakeUserAgent::new();
    authorizer(&root, &agent, None).sign_in(&mcp_url(), &McpAuthChallenge::default()).await.unwrap();
    assert_eq!(
        root.urls("GET").into_iter().take(2).collect::<Vec<_>>(),
        [
            "https://mcp.linear.app/.well-known/oauth-protected-resource/mcp",
            "https://mcp.linear.app/.well-known/oauth-protected-resource",
        ]
    );
    assert_eq!(query(&agent.authorization_url().unwrap()).get("scope").map(String::as_str), Some("read"));
}

#[tokio::test]
async fn test_authorization_server_metadata_tries_o_auth_then_open_id_with_path_insertion() {
    let world = FakeWorld::new();
    world.serve(
        "GET",
        "https://mcp.linear.app/.well-known/oauth-protected-resource/mcp",
        br#"{"resource":"https://mcp.linear.app/mcp","authorization_servers":["https://auth.example.com/tenant1"]}"#
            .to_vec(),
    );
    let metadata = r#"{"issuer":"https://auth.example.com/tenant1","authorization_endpoint":"https://auth.example.com/tenant1/authorize","token_endpoint":"https://auth.example.com/tenant1/token","registration_endpoint":"https://auth.example.com/tenant1/register","code_challenge_methods_supported":["S256"]}"#;
    world.serve(
        "GET",
        "https://auth.example.com/tenant1/.well-known/openid-configuration",
        metadata.as_bytes().to_vec(),
    );
    world.route("POST", "https://auth.example.com/tenant1/register", |_| {
        (201, Vec::new(), br#"{"client_id":"c"}"#.to_vec())
    });
    world.route("POST", "https://auth.example.com/tenant1/token", |_| default_token_reply());
    let agent = FakeUserAgent::new();
    agent.respond(|url| {
        let state = query(url).get("state").cloned().unwrap_or_default();
        callback(&[("code", "c"), ("state", &state)])
    });

    let result = authorizer(&world, &agent, None)
        .sign_in(&mcp_url(), &McpAuthChallenge::new(linear_challenge().resource_metadata, None))
        .await
        .unwrap();

    assert_eq!(
        world.urls("GET"),
        [
            "https://mcp.linear.app/.well-known/oauth-protected-resource/mcp",
            "https://auth.example.com/.well-known/oauth-authorization-server/tenant1",
            "https://auth.example.com/.well-known/openid-configuration/tenant1",
            "https://auth.example.com/tenant1/.well-known/openid-configuration",
        ]
    );
    assert_eq!(result.issuer, "https://auth.example.com/tenant1");
    assert_eq!(query(&agent.authorization_url().unwrap()).get("scope"), None);
}

#[tokio::test]
async fn test_rejects_authorization_server_metadata_whose_issuer_is_not_the_one_it_was_fetched_for() {
    let world = linear_world();
    let forged = modified("authorization-server", |object| {
        object.insert("issuer".into(), Value::from("https://honest.example"));
    });
    world.serve("GET", "https://mcp.linear.app/.well-known/oauth-authorization-server", forged);

    assert_sign_in_fails(McpAuthError::DiscoveryFailed, &world, &FakeUserAgent::new(), &linear_challenge()).await;
    assert!(world.urls("POST").is_empty());
}

#[tokio::test]
async fn test_rejects_protected_resource_metadata_describing_another_resource() {
    let world = linear_world();
    world.serve(
        "GET",
        "https://mcp.linear.app/.well-known/oauth-protected-resource/mcp",
        br#"{"resource":"https://other.example/mcp","authorization_servers":["https://mcp.linear.app"]}"#.to_vec(),
    );

    assert_sign_in_fails(McpAuthError::DiscoveryFailed, &world, &FakeUserAgent::new(), &linear_challenge()).await;
}

#[tokio::test]
async fn test_refuses_a_server_that_does_not_advertise_s256() {
    let world = linear_world();
    let metadata = modified("authorization-server", |object| {
        object.remove("code_challenge_methods_supported");
    });
    world.serve("GET", "https://mcp.linear.app/.well-known/oauth-authorization-server", metadata);
    let agent = FakeUserAgent::new();

    assert_sign_in_fails(McpAuthError::PkceUnsupported, &world, &agent, &linear_challenge()).await;
    assert!(agent.authorization_url().is_none());
}

#[tokio::test]
async fn test_stops_when_there_is_no_way_to_get_a_client_id() {
    let world = linear_world();
    let metadata = modified("authorization-server", |object| {
        object.remove("registration_endpoint");
        object.remove("client_id_metadata_document_supported");
    });
    world.serve("GET", "https://mcp.linear.app/.well-known/oauth-authorization-server", metadata);

    assert_sign_in_fails(McpAuthError::NoClientRegistration, &world, &FakeUserAgent::new(), &linear_challenge()).await;
}

#[tokio::test]
async fn test_rejects_insecure_authorization_server_endpoints() {
    let world = linear_world();
    let metadata = modified("authorization-server", |object| {
        object.insert("token_endpoint".into(), Value::from("http://mcp.linear.app/token"));
    });
    world.serve("GET", "https://mcp.linear.app/.well-known/oauth-authorization-server", metadata);

    assert_sign_in_fails(McpAuthError::DiscoveryFailed, &world, &FakeUserAgent::new(), &linear_challenge()).await;
}

#[tokio::test]
async fn test_state_mismatch_never_reaches_the_token_endpoint() {
    let world = linear_world();
    let agent = FakeUserAgent::new();
    agent.respond(|_| callback(&[("code", "stolen"), ("state", "someone-elses"), ("iss", ISSUER)]));

    assert_sign_in_fails(McpAuthError::StateMismatch, &world, &agent, &linear_challenge()).await;
    assert!(!world.urls("POST").contains(&"https://mcp.linear.app/token".to_owned()));
}

#[tokio::test]
async fn test_issuer_mismatch_never_reaches_the_token_endpoint() {
    let world = linear_world();
    let agent = FakeUserAgent::new();
    agent.respond(|url| {
        let state = query(url).get("state").cloned().unwrap_or_default();
        callback(&[("code", "c"), ("state", &state), ("iss", "https://mcp.linear.app/")])
    });

    assert_sign_in_fails(McpAuthError::IssuerMismatch, &world, &agent, &linear_challenge()).await;
    assert!(!world.urls("POST").contains(&"https://mcp.linear.app/token".to_owned()));
}

#[tokio::test]
async fn test_missing_issuer_is_rejected_when_the_server_advertises_it() {
    let world = linear_world();
    let agent = FakeUserAgent::new();
    agent.respond(|url| {
        let state = query(url).get("state").cloned().unwrap_or_default();
        callback(&[("code", "c"), ("state", &state)])
    });

    assert_sign_in_fails(McpAuthError::IssuerMismatch, &world, &agent, &linear_challenge()).await;
    assert!(!world.urls("POST").contains(&"https://mcp.linear.app/token".to_owned()));
}

#[tokio::test]
async fn test_missing_issuer_is_accepted_when_the_server_does_not_advertise_it() {
    let world = linear_world();
    let metadata = modified("authorization-server", |object| {
        object.remove("authorization_response_iss_parameter_supported");
    });
    world.serve("GET", "https://mcp.linear.app/.well-known/oauth-authorization-server", metadata);
    let agent = FakeUserAgent::new();
    agent.respond(|url| {
        let state = query(url).get("state").cloned().unwrap_or_default();
        callback(&[("code", "c"), ("state", &state)])
    });

    let result = authorizer(&world, &agent, None).sign_in(&mcp_url(), &linear_challenge()).await.unwrap();
    assert_eq!(result.access_token, "at-1");
}

#[tokio::test]
async fn test_an_error_response_from_the_wrong_issuer_is_not_acted_on() {
    let world = linear_world();
    let agent = FakeUserAgent::new();
    agent.respond(|url| {
        let state = query(url).get("state").cloned().unwrap_or_default();
        callback(&[("error", "access_denied"), ("state", &state), ("iss", "https://evil.example")])
    });

    assert_sign_in_fails(McpAuthError::IssuerMismatch, &world, &agent, &linear_challenge()).await;
}

#[tokio::test]
async fn test_the_user_declining_is_reported_as_denied() {
    let world = linear_world();
    let agent = FakeUserAgent::new();
    agent.respond(|url| {
        let state = query(url).get("state").cloned().unwrap_or_default();
        callback(&[("error", "access_denied"), ("state", &state), ("iss", ISSUER)])
    });

    assert_sign_in_fails(McpAuthError::Denied, &world, &agent, &linear_challenge()).await;
    assert!(!world.urls("POST").contains(&"https://mcp.linear.app/token".to_owned()));
}

#[tokio::test]
async fn test_rejects_a_token_response_that_is_not_a_bearer_token() {
    let world = linear_world();
    world.route("POST", "https://mcp.linear.app/token", |_| {
        (200, Vec::new(), br#"{"access_token":"x","token_type":"mac"}"#.to_vec())
    });
    assert_sign_in_fails(McpAuthError::TokenExchangeFailed, &world, &FakeUserAgent::new(), &linear_challenge()).await;
}
