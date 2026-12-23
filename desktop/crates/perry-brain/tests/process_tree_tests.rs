mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::fake_binary;
use futures::StreamExt;
use perry_brain::codex::process::{CodexAppServerConfiguration, CodexAppServerProcess};
use perry_brain::mcp::connector::{McpTransport, StdioMcpTransport};
use perry_brain::model_types::{ModelMessage, ModelProvider, ModelTier};
use perry_brain::providers::acp_agent::{AcpAgent, AcpAgentProvider};
use perry_brain::providers::claude_code::ClaudeCodeProvider;
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoop, AgentLoopEvent, Budgets};
use perry_brain::tools::tool_host::{PerryToolHost, ToolContext};
use perry_platform::process::is_alive;

struct Agent {
    directory: tempfile::TempDir,
    shim: PathBuf,
    pids: PathBuf,
}

/// The Unix shim is written by a separate `cp`: a file this process wrote can fail to exec with
/// ETXTBSY while a concurrent fork still holds its write descriptor.
fn agent() -> Agent {
    let directory = tempfile::tempdir().unwrap();
    let pids = directory.path().join("pids");
    let fake = fake_binary();
    let shim = if cfg!(windows) {
        let shim = directory.path().join("agent.cmd");
        std::fs::write(
            &shim,
            format!("@\"{}\" tree \"{}\"\r\n@exit /b %ERRORLEVEL%\r\n", fake.display(), pids.display()),
        )
        .unwrap();
        shim
    } else {
        let shim = directory.path().join("agent");
        let source = directory.path().join("agent.source");
        std::fs::write(&source, format!("#!/bin/sh\n\"{}\" tree \"{}\"\nexit $?\n", fake.display(), pids.display()))
            .unwrap();
        assert!(std::process::Command::new("cp").arg(&source).arg(&shim).status().unwrap().success());
        make_executable(&shim);
        shim
    };
    Agent { directory, shim, pids }
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) {}

async fn started_pair(pids: &Path) -> (u32, u32) {
    for _ in 0..600 {
        if let Ok(text) = std::fs::read_to_string(pids) {
            let numbers: Vec<u32> = text.split_whitespace().filter_map(|part| part.parse().ok()).collect();
            if let [parent, grandchild] = numbers[..] {
                assert!(is_alive(parent), "the agent exited on its own");
                assert!(is_alive(grandchild), "the agent's helper exited on its own");
                return (parent, grandchild);
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the agent never started its helper");
}

async fn assert_gone((parent, grandchild): (u32, u32)) {
    for _ in 0..200 {
        if !is_alive(parent) && !is_alive(grandchild) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("after Stop the agent is alive: {}, its helper is alive: {}", is_alive(parent), is_alive(grandchild));
}

async fn stop_loop_and_check(provider: Arc<dyn ModelProvider>, agent: &Agent) {
    let loop_ = AgentLoop::new(provider, Arc::new(PerryToolHost::new(Vec::new())), Budgets::default(), false);
    let events =
        loop_.run("s", vec![ModelMessage::user_text("hi")], ToolContext::new(ToolSurface::Agent), ModelTier::Deep);
    let collected = tokio::spawn(events.collect::<Vec<AgentLoopEvent>>());
    let pair = started_pair(&agent.pids).await;
    loop_.interrupt();
    let events =
        tokio::time::timeout(Duration::from_secs(10), collected).await.expect("the run ends after Stop").unwrap();
    assert_eq!(events.last(), Some(&AgentLoopEvent::Finished(AgentFinish::Interrupted)));
    assert_gone(pair).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_stop_ends_claude_code_and_the_processes_it_started() {
    let agent = agent();
    let provider = Arc::new(ClaudeCodeProvider::new(&agent.shim, None, None));
    stop_loop_and_check(provider, &agent).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_stop_ends_an_acp_agent_and_the_processes_it_started() {
    let agent = agent();
    let command = agent.shim.to_string_lossy().into_owned();
    let provider = Arc::new(AcpAgentProvider::new(
        &AcpAgent::new("Fake", command, Vec::new()).id("fake"),
        agent.shim.clone(),
        None,
        None,
    ));
    stop_loop_and_check(provider, &agent).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_terminating_the_codex_app_server_ends_the_processes_it_started() {
    let agent = agent();
    let mut configuration = CodexAppServerConfiguration::new(
        &agent.shim,
        agent.directory.path().join("codex-home"),
        agent.directory.path().join("work"),
    );
    configuration.process_arguments = Some(Vec::new());
    let process = CodexAppServerProcess::new(configuration);
    let starting = {
        let process = process.clone();
        tokio::spawn(async move { process.connection().await.is_ok() })
    };
    let pair = started_pair(&agent.pids).await;
    tokio::time::timeout(Duration::from_secs(10), process.terminate()).await.expect("terminate returns");
    assert!(!tokio::time::timeout(Duration::from_secs(10), starting).await.expect("the startup ends").unwrap());
    assert_gone(pair).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_closing_a_stdio_mcp_server_ends_the_processes_it_started() {
    let agent = agent();
    let transport = Arc::new(StdioMcpTransport::new(&agent.shim.to_string_lossy(), &[], None, None).unwrap());
    let request = {
        let transport = transport.clone();
        tokio::spawn(async move { transport.request("initialize", None).await.is_ok() })
    };
    let pair = started_pair(&agent.pids).await;
    tokio::time::timeout(Duration::from_secs(10), transport.close()).await.expect("close returns");
    assert!(!tokio::time::timeout(Duration::from_secs(10), request).await.expect("the request ends").unwrap());
    assert_gone(pair).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_dropping_a_stdio_mcp_server_ends_the_processes_it_started() {
    let agent = agent();
    let transport = StdioMcpTransport::new(&agent.shim.to_string_lossy(), &[], None, None).unwrap();
    let pair = started_pair(&agent.pids).await;
    drop(transport);
    assert_gone(pair).await;
}
