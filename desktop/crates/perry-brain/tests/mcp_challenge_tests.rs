mod common;

use common::mcp_world::linear_challenge;
use perry_brain::mcp::authorization::McpAuthChallenge;
use url::Url;

#[test]
fn test_parses_resource_metadata_and_scope_from_the_bearer_challenge() {
    let challenge = McpAuthChallenge::parse(Some(
        r#"Bearer realm="OAuth", resource_metadata="https://mcp.linear.app/.well-known/oauth-protected-resource/mcp", scope="read write""#,
    ));
    assert_eq!(challenge, linear_challenge());
}

#[test]
fn test_ignores_other_schemes_and_missing_headers() {
    assert_eq!(McpAuthChallenge::parse(None), McpAuthChallenge::default());
    assert_eq!(McpAuthChallenge::parse(Some(r#"Basic realm="x""#)), McpAuthChallenge::default());
    assert_eq!(
        McpAuthChallenge::parse(Some(
            r#"Basic realm="x", bearer resource_metadata="https://a.example/m", error=invalid_token"#
        )),
        McpAuthChallenge::new(Some(Url::parse("https://a.example/m").unwrap()), None)
    );
}
