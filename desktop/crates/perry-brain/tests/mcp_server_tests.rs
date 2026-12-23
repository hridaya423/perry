use std::sync::Arc;

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::mcp::server::{McpBridge, McpServer, PROTOCOL_VERSION};
use perry_brain::model_types::{ModelContentPart, ToolSpec};
use perry_brain::tools::tool_host::ToolResult;
use perry_core::TrustTier;

struct StubBridge {
    specs: Vec<ToolSpec>,
    result: ToolResult,
}

impl Default for StubBridge {
    fn default() -> Self {
        Self { specs: Vec::new(), result: ToolResult::text("c1", "done", false) }
    }
}

#[async_trait]
impl McpBridge for StubBridge {
    async fn tools(&self) -> Result<Vec<ToolSpec>, BrainError> {
        Ok(self.specs.clone())
    }
    async fn call(&self, _name: &str, _arguments: JsonValue) -> Result<ToolResult, BrainError> {
        Ok(self.result.clone())
    }
}

fn server(bridge: StubBridge) -> McpServer {
    McpServer::new(Arc::new(bridge), "1.0")
}

fn parse(line: Option<String>) -> JsonValue {
    JsonValue::parse(line.expect("no response line").as_bytes()).unwrap()
}

fn s(text: &str) -> JsonValue {
    JsonValue::string(text)
}

#[tokio::test]
async fn test_initialize() {
    let response = parse(
        server(StubBridge::default()).handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).await,
    );
    assert_eq!(response.at("result").at("protocolVersion").str(), Some(PROTOCOL_VERSION));
    assert_eq!(response.at("result").at("serverInfo").at("name").str(), Some("perry"));
    assert_eq!(response.at("id"), Some(&JsonValue::Number(1.0)));
}

#[tokio::test]
async fn test_notifications_get_no_response() {
    let server = server(StubBridge::default());
    assert!(server.handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await.is_none());
    assert!(server.handle(r#"{"jsonrpc":"2.0","method":"ping"}"#).await.is_none());
    assert!(server.handle("not json").await.is_none());
}

#[tokio::test]
async fn test_ping() {
    let response = parse(server(StubBridge::default()).handle(r#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#).await);
    assert_eq!(response.at("id"), Some(&s("p")));
    assert_eq!(response.at("result"), Some(&JsonValue::empty_object()));
}

#[tokio::test]
async fn test_tools_list() {
    let spec = ToolSpec::new(
        "ui.click",
        "click",
        JsonValue::object([("type", s("object")), ("properties", JsonValue::empty_object())]),
    );
    let response = parse(
        server(StubBridge { specs: vec![spec], ..StubBridge::default() })
            .handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .await,
    );
    let tools = response.at("result").at("tools").arr().unwrap();
    assert_eq!(tools.first().at("name").str(), Some("ui.click"));
    assert!(tools.first().at("inputSchema").is_some());
}

#[tokio::test]
async fn test_tools_call() {
    let bridge = StubBridge {
        result: ToolResult::new("x", vec![ModelContentPart::text("5 rows added")], false),
        ..StubBridge::default()
    };
    let response = parse(
        server(bridge).handle(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui.click","arguments":{"id":"e1"}}}"#).await,
    );
    assert_eq!(response.at("result").at("content").arr().unwrap().first().at("text").str(), Some("5 rows added"));
    assert_eq!(response.at("result").at("isError"), Some(&JsonValue::Bool(false)));
}

#[tokio::test]
async fn test_tools_call_preserves_captured_image() {
    let bridge = StubBridge {
        result: ToolResult::new(
            "capture",
            vec![ModelContentPart::text("Window"), ModelContentPart::image(vec![1, 2], "image/png")],
            false,
        ),
        ..StubBridge::default()
    };
    let response = parse(
        server(bridge)
            .handle(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"screen.observe"}}"#)
            .await,
    );
    assert_eq!(
        response.at("result").at("content").arr().cloned(),
        Some(vec![
            JsonValue::object([("type", s("text")), ("text", s("Window"))]),
            JsonValue::object([("type", s("image")), ("data", s("AQI=")), ("mimeType", s("image/png"))]),
        ])
    );
}

#[tokio::test]
async fn test_tools_call_missing_name() {
    let response = parse(
        server(StubBridge::default()).handle(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{}}"#).await,
    );
    assert_eq!(response.at("error").at("code"), Some(&JsonValue::Number(-32602.0)));
}

#[tokio::test]
async fn test_unknown_method() {
    let response = parse(server(StubBridge::default()).handle(r#"{"jsonrpc":"2.0","id":5,"method":"nope"}"#).await);
    assert_eq!(response.at("error").at("code"), Some(&JsonValue::Number(-32601.0)));
}

#[tokio::test]
async fn test_empty_resource_and_prompt_lists() {
    let server = server(StubBridge::default());
    for (method, key) in [
        ("resources/list", "resources"),
        ("resources/templates/list", "resourceTemplates"),
        ("prompts/list", "prompts"),
    ] {
        let response = parse(server.handle(&format!(r#"{{"jsonrpc":"2.0","id":9,"method":"{method}"}}"#)).await);
        assert_eq!(response.at("result").at(key).arr().cloned(), Some(Vec::new()), "{method}");
    }
    let log = parse(
        server.handle(r#"{"jsonrpc":"2.0","id":10,"method":"logging/setLevel","params":{"level":"debug"}}"#).await,
    );
    assert_eq!(log.at("result"), Some(&JsonValue::empty_object()));
}

#[tokio::test]
async fn test_tools_list_emits_annotations() {
    let spec = ToolSpec::new("files.read", "read", JsonValue::object([("type", s("object"))]))
        .tier(TrustTier::Green)
        .read_only(true);
    let response = parse(
        server(StubBridge { specs: vec![spec], ..StubBridge::default() })
            .handle(r#"{"jsonrpc":"2.0","id":11,"method":"tools/list"}"#)
            .await,
    );
    let annotations = response.at("result").at("tools").arr().unwrap().first().at("annotations");
    assert_eq!(annotations.at("readOnlyHint"), Some(&JsonValue::Bool(true)));
    assert_eq!(annotations.at("destructiveHint"), Some(&JsonValue::Bool(false)));
}
