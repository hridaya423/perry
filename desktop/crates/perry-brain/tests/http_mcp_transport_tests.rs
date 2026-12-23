mod common;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::{obj, s};
use futures::StreamExt;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpRequest, HttpResponse, LineStream};
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::connector::{HttpMcpTransport, McpConnector, McpHttpPerforming, McpTransport};
use perry_brain::mcp::server::PROTOCOL_VERSION;
use url::Url;

type Canned = (u16, &'static str, String, Option<&'static str>);

#[derive(Default)]
struct FakeHttpPerformer {
    requests: Mutex<Vec<HttpRequest>>,
    responses: Mutex<VecDeque<Canned>>,
}

impl FakeHttpPerformer {
    fn with(responses: Vec<Canned>) -> Arc<Self> {
        Arc::new(Self { requests: Mutex::default(), responses: Mutex::new(responses.into()) })
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl McpHttpPerforming for FakeHttpPerformer {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        let url = request.url.clone();
        self.requests.lock().unwrap().push(request);
        Ok((HttpResponse::new(url, 200, Vec::new()), Vec::new()))
    }

    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        let url = request.url.clone();
        self.requests.lock().unwrap().push(request);
        let (status, content_type, body, session_id) =
            self.responses.lock().unwrap().pop_front().unwrap_or((200, "application/json", String::new(), None));
        let mut fields = vec![("Content-Type".to_owned(), content_type.to_owned())];
        if let Some(session_id) = session_id {
            fields.push(("Mcp-Session-Id".to_owned(), session_id.to_owned()));
        }
        let lines: Vec<Result<String, BrainError>> = body.split('\n').map(|line| Ok(line.to_owned())).collect();
        Ok((HttpResponse::new(url, status, fields), futures::stream::iter(lines).boxed()))
    }
}

fn fake_initialize_result() -> JsonValue {
    obj([
        ("protocolVersion", s(PROTOCOL_VERSION)),
        ("capabilities", obj([("tools", JsonValue::empty_object())])),
        ("serverInfo", obj([("name", s("Fake Tools")), ("version", s("1.0"))])),
    ])
}

fn json_response(result: JsonValue, id: f64) -> String {
    obj([("jsonrpc", s("2.0")), ("id", JsonValue::Number(id)), ("result", result)]).to_json_string()
}

fn endpoint() -> Url {
    Url::parse("http://127.0.0.1:9999/mcp").unwrap()
}

fn transport(performer: &Arc<FakeHttpPerformer>) -> Arc<HttpMcpTransport> {
    Arc::new(HttpMcpTransport::new(endpoint(), BTreeMap::new(), None, performer.clone()).unwrap())
}

#[tokio::test]
async fn test_plain_json_round_trip() {
    let performer = FakeHttpPerformer::with(vec![
        (200, "application/json", json_response(fake_initialize_result(), 1.0), Some("sess-1")),
        (202, "application/json", String::new(), None),
        (200, "application/json", json_response(obj([("tools", JsonValue::Array(Vec::new()))]), 2.0), None),
    ]);
    let conn = McpConnector::new(transport(&performer), "test");
    conn.initialize().await.unwrap();
    let _ = conn.list_tools().await.unwrap();

    let requests = performer.requests();
    assert_eq!(requests.len(), 3);
    let list_request = &requests[2];
    assert_eq!(list_request.header("Mcp-Session-Id"), Some("sess-1"));
    assert_eq!(list_request.header("Accept"), Some("application/json, text/event-stream"));
}

#[tokio::test]
async fn test_sse_response_ends_on_matching_id() {
    let sse = "event: message\n\
               data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"n\":1}}\n\
               \n\
               event: message\n\
               data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"t1\",\"description\":\"x\",\"inputSchema\":{\"type\":\"object\"}}]}}\n";
    let performer = FakeHttpPerformer::with(vec![
        (200, "application/json", json_response(fake_initialize_result(), 1.0), None),
        (202, "application/json", String::new(), None),
        (200, "text/event-stream", sse.to_owned(), None),
    ]);
    let conn = McpConnector::new(transport(&performer), "test");
    conn.initialize().await.unwrap();
    let tools = conn.list_tools().await.unwrap();
    assert_eq!(tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>(), ["t1"]);
}

#[tokio::test]
async fn test_sse_no_matching_id_throws() {
    let sse = "data: {\"jsonrpc\":\"2.0\",\"id\":99,\"result\":{}}\n\n";
    let performer = FakeHttpPerformer::with(vec![(200, "text/event-stream", sse.to_owned(), None)]);
    assert!(transport(&performer).request("tools/list", None).await.is_err());
}

#[tokio::test]
async fn test_error_and_status_propagation() {
    let performer = FakeHttpPerformer::with(vec![
        (
            200,
            "application/json",
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"nope"}}"#.to_owned(),
            None,
        ),
        (503, "application/json", "{}".to_owned(), None),
    ]);
    let transport = transport(&performer);
    match transport.request("x", None).await {
        Err(BrainError::Mcp(error)) => assert_eq!(error.code, -32601),
        other => panic!("{other:?}"),
    }
    match transport.request("y", None).await {
        Err(BrainError::Mcp(error)) => assert!(error.message.contains("503")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_loopback_policy() {
    assert!(HttpMcpTransport::with_defaults(Url::parse("http://example.com/mcp").unwrap()).is_err());
    assert!(HttpMcpTransport::with_defaults(Url::parse("https://mcp.example.com/mcp").unwrap()).is_ok());
}
