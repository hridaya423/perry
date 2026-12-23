mod agent_support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_support::fake_workers;
use agent_support::recording_tool::RecordingTool;
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::scope::McpScopeHost;
use perry_brain::mcp::server::{McpBridge, socket_auth};
use perry_brain::tools::tool_host::{PerryToolHost, ToolExecutor};
use perry_core::TrustTier;
use perry_drivers::testing::FakeScreenWorker;
use std::rc::Rc;

use perry_contract::card::NotchAnswer;
use perry_engine::agent::approval::{Approver, ToolApprovalPresenter, serve};
use perry_engine::agent::mcp_socket::{AppMcpBridge, McpScopeRelay, McpSocketParts, PerryMcpSocket};
use perry_engine::agent::observations::AgentObservationStore;
use perry_engine::agent::worker_lease::ForegroundWorkerLease;
use perry_engine::browser::devtools::{BrowserError, ChromeDevTools};
use perry_engine::browser::lane::BrowserLane;
use perry_engine::executor::MainActor;
use perry_engine::notch::intent_card::IntentCardPresenter;
use perry_engine::notch::presentation::NotchPresentation;
use perry_engine::testing::shell::RecordingShell;
use perry_platform::testing::local_socket::MemoryLocalSocket;
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use uuid::Uuid;

struct Fixture {
    directory: PathBuf,
    sockets: Arc<MemoryLocalSocket>,
    socket: PerryMcpSocket,
    green: Arc<RecordingTool>,
    orange: Arc<RecordingTool>,
    host: Arc<PerryToolHost>,
}

fn fixture() -> Fixture {
    fixture_with(Approver::denying())
}

fn fixture_with(approver: Approver) -> Fixture {
    let directory = std::env::temp_dir().join(format!("perry-mcp-{}", Uuid::new_v4()));
    let sockets = Arc::new(MemoryLocalSocket::default());
    let green = RecordingTool::new("fixture.read", TrustTier::Green);
    let orange = RecordingTool::new("fixture.write", TrustTier::Orange);
    let host = Arc::new(PerryToolHost::new(vec![
        green.clone() as Arc<dyn ToolExecutor>,
        orange.clone() as Arc<dyn ToolExecutor>,
    ]));
    let browser = Arc::new(BrowserLane::new(
        ChromeDevTools::new(Arc::new(|| Box::pin(async { Err(BrowserError::NotRunning) }))),
        None,
    ));
    let socket = PerryMcpSocket::new(McpSocketParts {
        host: host.clone(),
        directory: directory.clone(),
        socket: sockets.clone(),
        workers: fake_workers(FakeScreenWorker::default()),
        lease: Arc::new(ForegroundWorkerLease::default()),
        observations: Arc::new(AgentObservationStore::default()),
        browser,
        approver,
        version: "test".into(),
    })
    .unwrap();
    Fixture { directory, sockets, socket, green, orange, host }
}

struct Client {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    write: WriteHalf<DuplexStream>,
}

impl Client {
    fn connect(fixture: &Fixture) -> Client {
        let stream = fixture.sockets.connect(fixture.socket.endpoint()).unwrap();
        let (read, write) = tokio::io::split(stream);
        Client { lines: BufReader::new(read).lines(), write }
    }

    async fn send(&mut self, line: &str) {
        let _ = self.write.write_all(format!("{line}\n").as_bytes()).await;
    }

    async fn next(&mut self) -> Option<JsonValue> {
        let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line()).await.ok()?.ok()??;
        Some(JsonValue::parse(line.as_bytes()).unwrap())
    }

    async fn closed(&mut self) -> bool {
        matches!(tokio::time::timeout(Duration::from_secs(5), self.lines.next_line()).await, Ok(Ok(None) | Err(_)))
    }

    async fn call(&mut self, id: i64, name: &str) -> Option<JsonValue> {
        self.send(&format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{{}}}}}}"#
        ))
        .await;
        self.next().await
    }
}

fn hello(token: &str) -> String {
    JsonValue::object([("token", JsonValue::string(token))]).to_json_string()
}

fn is_error(response: &JsonValue) -> bool {
    response.get("result").and_then(|result| result.get("isError")).and_then(JsonValue::as_bool) == Some(true)
}

#[tokio::test]
async fn test_a_client_with_the_minted_token_reaches_the_tools() {
    let fixture = fixture();
    fixture.socket.start().unwrap();
    let token = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
    let mut client = Client::connect(&fixture);
    client.send(&hello(token.trim())).await;
    client.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
    let listed = client.next().await.expect("a reply");
    let names: Vec<&str> = listed
        .get("result")
        .and_then(|result| result.get("tools"))
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .filter_map(|tool| tool.get("name").and_then(JsonValue::as_str))
        .collect();
    assert_eq!(names, ["fixture.read", "fixture.write"]);
    let called = client.call(2, "fixture.read").await.expect("a reply");
    assert!(!is_error(&called));
    assert_eq!(fixture.green.calls(), 1);
    fixture.socket.stop().await;
}

#[tokio::test]
async fn test_a_wrong_token_is_disconnected_without_an_answer() {
    let fixture = fixture();
    fixture.socket.start().unwrap();
    let token = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
    let mut wrong: Vec<char> = token.trim().chars().collect();
    wrong[0] = if wrong[0] == '0' { '1' } else { '0' };
    let mut client = Client::connect(&fixture);
    client.send(&hello(&wrong.into_iter().collect::<String>())).await;
    client.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
    assert!(client.closed().await);
    let mut missing = Client::connect(&fixture);
    missing.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
    assert!(missing.closed().await);
    fixture.socket.stop().await;
}

#[tokio::test]
async fn test_each_start_mints_a_new_token() {
    let fixture = fixture();
    fixture.socket.start().unwrap();
    let first = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
    fixture.socket.stop().await;
    fixture.socket.start().unwrap();
    let second = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
    assert_ne!(first, second);
    let mut stale = Client::connect(&fixture);
    stale.send(&hello(first.trim())).await;
    assert!(stale.closed().await);
    fixture.socket.stop().await;
}

#[tokio::test]
async fn test_orange_tools_called_over_mcp_need_approval() {
    let fixture = fixture();
    fixture.socket.start().unwrap();
    let token = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
    let mut client = Client::connect(&fixture);
    client.send(&hello(token.trim())).await;
    let called = client.call(1, "fixture.write").await.expect("a reply");
    assert!(is_error(&called), "{}", called.to_json_string());
    assert_eq!(fixture.orange.calls(), 0);
    fixture.socket.stop().await;
}

#[tokio::test]
async fn test_a_scope_token_works_until_the_scope_closes() {
    let fixture = fixture();
    fixture.socket.start().unwrap();
    let relay = McpScopeRelay::default();
    let bridge: Arc<dyn McpBridge> =
        Arc::new(AppMcpBridge { run_id: Uuid::new_v4(), host: fixture.host.clone(), approve: None });
    assert!(relay.open_scope(bridge.clone()).is_err(), "no socket, no scope");
    relay.set(Some(fixture.socket.clone()));
    let scope = relay.open_scope(bridge).unwrap();
    assert_eq!(scope.socket_path, fixture.socket.endpoint());
    let mut client = Client::connect(&fixture);
    client.send(&hello(&scope.token)).await;
    assert!(!is_error(&client.call(1, "fixture.read").await.expect("a reply")));
    assert_eq!(fixture.green.calls(), 1);
    scope.close();
    assert!(client.closed().await);
    let mut late = Client::connect(&fixture);
    late.send(&hello(&scope.token)).await;
    assert!(late.closed().await);
    fixture.socket.stop().await;
}

#[tokio::test]
async fn test_closing_admission_ends_open_connections_and_refuses_scopes() {
    let fixture = fixture();
    fixture.socket.start().unwrap();
    let token = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
    let mut client = Client::connect(&fixture);
    client.send(&hello(token.trim())).await;
    client.send(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).await;
    assert!(client.next().await.is_some());
    fixture.socket.close_admission();
    assert!(client.closed().await);
    let bridge: Arc<dyn McpBridge> =
        Arc::new(AppMcpBridge { run_id: Uuid::new_v4(), host: fixture.host.clone(), approve: None });
    assert!(fixture.socket.open_scope(bridge).is_err());
    assert!(fixture.socket.start().is_err(), "a closing socket does not restart before stop finishes");
    fixture.socket.stop().await;
    fixture.socket.start().unwrap();
    fixture.socket.stop().await;
}

#[tokio::test]
async fn test_an_oversized_line_closes_the_connection() {
    let fixture = fixture();
    fixture.socket.start().unwrap();
    let token = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
    let mut client = Client::connect(&fixture);
    client.send(&hello(token.trim())).await;
    let huge = "x".repeat(1_048_577);
    client.send(&huge).await;
    assert!(client.closed().await);
    fixture.socket.stop().await;
}

#[test]
fn test_orange_tools_called_over_mcp_run_once_the_card_is_approved() {
    MainActor::new().unwrap().block_on(async {
        let presentation = NotchPresentation::new();
        let cards = Rc::new(IntentCardPresenter::new(
            &presentation,
            Arc::new(MemoryWorkspace::default()),
            Rc::new(RecordingShell::default()),
        ));
        let (approver, requests) = Approver::channel();
        tokio::task::spawn_local(serve(Rc::new(ToolApprovalPresenter::new(cards)), requests));
        let fixture = fixture_with(approver);
        fixture.socket.start().unwrap();
        let token = std::fs::read_to_string(fixture.directory.join(socket_auth::TOKEN_FILE_NAME)).unwrap();
        let mut client = Client::connect(&fixture);
        client.send(&hello(token.trim())).await;
        client
            .send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fixture.write","arguments":{}}}"#)
            .await;
        let mut entry = None;
        for _ in 0..500 {
            entry = presentation.current();
            if entry.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let entry = entry.expect("the approval card shows");
        assert_eq!(fixture.orange.calls(), 0, "nothing runs before the answer");
        presentation.answer(entry.id, NotchAnswer::Approve);
        let called = client.next().await.expect("a reply");
        assert!(!is_error(&called), "{}", called.to_json_string());
        assert_eq!(fixture.orange.calls(), 1);
        fixture.socket.stop().await;
    });
}
