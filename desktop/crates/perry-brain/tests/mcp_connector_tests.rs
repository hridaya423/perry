mod common;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::{fake_binary, obj, s, with_timeout};
use perry_brain::error::BrainError;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::mcp::connector::{McpConnector, McpError, McpTransport, StdioMcpTransport};
use perry_brain::mcp::server::PROTOCOL_VERSION;
use perry_brain::model_types::{ModelContentPart, ToolCall};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{PerryToolHost, ToolApproval, ToolContext};
use perry_core::TrustTier;

type Handler = Arc<dyn Fn(Option<JsonValue>) -> Result<JsonValue, BrainError> + Send + Sync>;

#[derive(Default)]
struct FakeTransport {
    requests: Mutex<Vec<(String, Option<JsonValue>)>>,
    handlers: Mutex<HashMap<String, Handler>>,
    closed: Mutex<bool>,
}

impl FakeTransport {
    fn set(
        &self,
        method: &str,
        handler: impl Fn(Option<JsonValue>) -> Result<JsonValue, BrainError> + Send + Sync + 'static,
    ) {
        self.handlers.lock().unwrap().insert(method.into(), Arc::new(handler));
    }

    fn requests(&self) -> Vec<(String, Option<JsonValue>)> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl McpTransport for FakeTransport {
    async fn request(&self, method: &str, params: Option<JsonValue>) -> Result<JsonValue, BrainError> {
        self.requests.lock().unwrap().push((method.into(), params.clone()));
        let handler = self.handlers.lock().unwrap().get(method).cloned();
        let Some(handler) = handler else {
            return Err(BrainError::Mcp(McpError::new(-32601, format!("unknown method: {method}"))));
        };
        handler(params)
    }

    async fn notify(&self, method: &str, params: Option<JsonValue>) -> Result<(), BrainError> {
        self.requests.lock().unwrap().push((method.into(), params));
        Ok(())
    }

    async fn close(&self) {
        *self.closed.lock().unwrap() = true;
    }
}

fn fake_initialize_result() -> JsonValue {
    obj([
        ("protocolVersion", s(PROTOCOL_VERSION)),
        ("capabilities", obj([("tools", JsonValue::empty_object())])),
        ("serverInfo", obj([("name", s("Fake Tools")), ("version", s("1.0"))])),
    ])
}

fn fake_tools(cursor: Option<&str>) -> JsonValue {
    let search = obj([
        ("name", s("search")),
        ("description", s("Search things")),
        ("inputSchema", obj([("type", s("object"))])),
        ("annotations", obj([("readOnlyHint", JsonValue::Bool(true))])),
    ]);
    let mutate = obj([
        ("name", s("mutate")),
        ("description", s("Change things")),
        ("inputSchema", obj([("type", s("object"))])),
    ]);
    if cursor == Some("page2") {
        return obj([("tools", JsonValue::Array(vec![mutate]))]);
    }
    obj([("tools", JsonValue::Array(vec![search])), ("nextCursor", s("page2"))])
}

fn connector(transport: &Arc<FakeTransport>) -> Arc<McpConnector> {
    transport.set("initialize", |_| Ok(fake_initialize_result()));
    transport.set("tools/list", |params| Ok(fake_tools(params.as_ref().at("cursor").str())));
    transport.set("tools/call", |params| {
        Ok(obj([
            (
                "content",
                JsonValue::Array(vec![obj([
                    ("type", s("text")),
                    ("text", s(&format!("echo:{}", params.as_ref().at("name").str().unwrap_or("")))),
                ])]),
            ),
            ("isError", JsonValue::Bool(false)),
        ]))
    });
    McpConnector::new(transport.clone(), "test")
}

#[tokio::test]
async fn test_initialize_handshake() {
    let transport = Arc::new(FakeTransport::default());
    let conn = connector(&transport);
    let info = conn.initialize().await.unwrap();
    assert_eq!(info.server_name, "Fake Tools");
    assert_eq!(info.protocol_version, PROTOCOL_VERSION);
    assert_eq!(
        transport.requests().into_iter().map(|(method, _)| method).collect::<Vec<_>>(),
        ["initialize", "notifications/initialized"]
    );
}

#[tokio::test]
async fn test_calls_before_initialize_fail() {
    let conn = connector(&Arc::new(FakeTransport::default()));
    assert!(conn.list_tools().await.is_err());
}

#[tokio::test]
async fn test_list_tools_paginates() {
    let transport = Arc::new(FakeTransport::default());
    let conn = connector(&transport);
    conn.initialize().await.unwrap();
    let tools = conn.list_tools().await.unwrap();
    assert_eq!(tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(), ["search", "mutate"]);
    assert_eq!(tools.first().unwrap().read_only_hint, Some(true));
    assert_eq!(tools.last().unwrap().read_only_hint, None);
    let list_calls: Vec<_> = transport.requests().into_iter().filter(|(method, _)| method == "tools/list").collect();
    assert_eq!(list_calls.len(), 2);
    assert_eq!(list_calls.last().unwrap().1.as_ref().at("cursor").str(), Some("page2"));
}

#[tokio::test]
async fn test_call_tool_maps_content() {
    let conn = connector(&Arc::new(FakeTransport::default()));
    conn.initialize().await.unwrap();
    let (content, is_error) = conn.call_tool("search", obj([("q", s("x"))])).await.unwrap();
    assert!(!is_error);
    let Some(ModelContentPart::Text(text)) = content.first() else { panic!() };
    assert_eq!(text, "echo:search");
}

#[tokio::test]
async fn test_call_tool_maps_image_part() {
    let transport = Arc::new(FakeTransport::default());
    let conn = connector(&transport);
    transport.set("tools/call", |_| {
        Ok(obj([(
            "content",
            JsonValue::Array(vec![obj([("type", s("image")), ("data", s("AQID")), ("mimeType", s("image/png"))])]),
        )]))
    });
    conn.initialize().await.unwrap();
    let (content, _) = conn.call_tool("shot", JsonValue::empty_object()).await.unwrap();
    let Some(ModelContentPart::Image { data, mime_type }) = content.first() else { panic!() };
    assert_eq!(data, &vec![1, 2, 3]);
    assert_eq!(mime_type, "image/png");
}

#[tokio::test]
async fn test_executors_bridge_tiers_and_calls() {
    let conn = connector(&Arc::new(FakeTransport::default()));
    conn.initialize().await.unwrap();
    let executors = conn.make_executors(None, &BTreeMap::new()).await.unwrap();
    let host = PerryToolHost::new(executors);

    let names: Vec<_> = host.specs(ToolSurface::Agent).into_iter().map(|spec| spec.name).collect();
    assert_eq!(names, ["mcp.fake-tools.mutate", "mcp.fake-tools.search"]);

    let read = host
        .handle(
            ToolCall::new("c1", "mcp.fake-tools.search", JsonValue::empty_object()),
            ToolContext::new(ToolSurface::Agent),
        )
        .await;
    assert!(!read.is_error);

    let denied = host
        .handle(
            ToolCall::new("c2", "mcp.fake-tools.mutate", JsonValue::empty_object()),
            ToolContext::new(ToolSurface::Agent),
        )
        .await;
    assert!(denied.is_error);

    let approved = host
        .handle(
            ToolCall::new("c3", "mcp.fake-tools.mutate", JsonValue::empty_object()),
            ToolContext::new(ToolSurface::Agent).approving(|_, _| async { ToolApproval::ApprovedOnce }),
        )
        .await;
    assert!(!approved.is_error);
    let Some(ModelContentPart::Text(text)) = approved.content.first() else { panic!() };
    assert_eq!(text, "echo:mutate");

    let talk_without_approval = host
        .handle(
            ToolCall::new("c4", "mcp.fake-tools.mutate", JsonValue::empty_object()),
            ToolContext::new(ToolSurface::Talk),
        )
        .await;
    assert!(talk_without_approval.is_error);
}

#[tokio::test]
async fn test_tier_override() {
    let conn = connector(&Arc::new(FakeTransport::default()));
    conn.initialize().await.unwrap();
    let executors = conn.make_executors(None, &BTreeMap::from([("mutate".to_owned(), TrustTier::Red)])).await.unwrap();
    assert_eq!(
        executors
            .iter()
            .find(|executor| executor.spec().name == "mcp.fake-tools.mutate")
            .map(|executor| executor.spec().tier),
        Some(TrustTier::Red)
    );
}

#[tokio::test]
async fn test_stdio_transport_round_trip() {
    let transport =
        Arc::new(StdioMcpTransport::new(fake_binary().to_str().unwrap(), &["mcp".to_owned()], None, None).unwrap());
    let closer = transport.clone();
    with_timeout(15.0, async {
        let conn = McpConnector::new(transport.clone(), "test");
        let info = conn.initialize().await.unwrap();
        assert_eq!(info.server_name, "Fake Tools");

        let tools = conn.list_tools().await.unwrap();
        assert_eq!(tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(), ["search", "mutate"]);

        let (content, _) = conn.call_tool("search", obj([("q", s("perry"))])).await.unwrap();
        let Some(ModelContentPart::Text(text)) = content.first() else { panic!("expected text") };
        assert!(text.contains("\"search\""));
        assert!(text.contains("perry"));

        let (_, failed) = conn.call_tool("fail_tool", JsonValue::empty_object()).await.unwrap();
        assert!(failed);
        conn.close().await;
    })
    .await
    .unwrap();
    closer.close().await;
}

#[test]
fn test_a_bare_command_keeps_its_name_off_windows_and_finds_scripts_on_windows() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("npx.cmd"), "@echo off\r\n").unwrap();
    let environment = BTreeMap::from([
        ("Path".to_owned(), directory.path().to_string_lossy().into_owned()),
        ("PATHEXT".to_owned(), ".COM;.EXE;.BAT;.CMD".to_owned()),
    ]);
    let program = StdioMcpTransport::program("npx", Some(&environment));
    if cfg!(windows) {
        assert_eq!(program, directory.path().join("npx.cmd"));
    } else {
        assert_eq!(program, std::path::PathBuf::from("npx"));
    }
    assert_eq!(
        StdioMcpTransport::program("C:/tools/server.exe", Some(&environment)),
        std::path::PathBuf::from("C:/tools/server.exe")
    );
    assert_eq!(
        StdioMcpTransport::program("missing-tool", Some(&environment)),
        std::path::PathBuf::from("missing-tool")
    );
}

#[cfg(windows)]
#[tokio::test]
async fn test_a_cmd_shim_on_path_starts_as_the_server() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("fake-mcp.cmd"), format!("@\"{}\" mcp\r\n", fake_binary().display())).unwrap();
    let path = format!("{};{}", directory.path().display(), std::env::var("PATH").unwrap_or_default());
    let environment = BTreeMap::from([("PATH".to_owned(), path)]);
    let transport = Arc::new(StdioMcpTransport::new("fake-mcp", &[], Some(&environment), None).unwrap());
    let connector = McpConnector::new(transport, "1.0");
    assert_eq!(connector.initialize().await.unwrap().server_name, "Fake Tools");
    connector.close().await;
}
