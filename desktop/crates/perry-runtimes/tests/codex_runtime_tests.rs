mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::*;
use perry_runtimes::cli_runtime::CommandRunner;
use perry_runtimes::codex_runtime::CodexRuntime;
use perry_runtimes::runtime_status::RuntimeAuthenticationStatus;
use perry_runtimes::{BoxFuture, CancellationToken, RuntimeError};

fn echo_locator() -> perry_runtimes::cli_runtime::ExecutableLocator {
    Arc::new(|| Ok(PathBuf::from("/bin/echo")))
}

fn runner<F>(body: F) -> CommandRunner
where
    F: Fn(Vec<String>) -> Result<String, RuntimeError> + Send + Sync + 'static,
{
    Arc::new(move |_executable: PathBuf, arguments: Vec<String>, _cancel: CancellationToken| {
        let result = body(arguments);
        Box::pin(async move { result }) as BoxFuture<'static, Result<String, RuntimeError>>
    })
}

#[test]
fn test_login_status_recognizes_pinned_stderr_messages() {
    for status in ["Logged in using ChatGPT", "Logged in using access token", "Logged in using an API key - ***"] {
        assert_eq!(
            CodexRuntime::authentication_status_from(&format!("{status}\n"), 0),
            RuntimeAuthenticationStatus::Authenticated
        );
    }
    assert_eq!(CodexRuntime::authentication_status_from("Not logged in\n", 1), RuntimeAuthenticationStatus::Missing);
}

#[test]
fn test_login_status_rejects_malformed_and_contradictory_results() {
    for status in [
        "",
        "Not logged in",
        "not really logged in",
        "Logged in using an API key - ",
        "Logged in using ChatGPT\nNot logged in",
        "Logged in using ChatGPT\nLogged in using ChatGPT",
    ] {
        assert!(
            matches!(CodexRuntime::authentication_status_from(status, 0), RuntimeAuthenticationStatus::Unknown { .. }),
            "Unexpected login result must not claim authentication"
        );
    }
    assert!(!CodexRuntime::authentication_status_from("Logged in using ChatGPT", 1).is_usable());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancelled_login_inspection_does_not_launch_or_publish_status() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    match CodexRuntime::authentication_status(Path::new("/must-not-run/codex"), None, &cancel).await {
        Err(RuntimeError::Cancelled) => {}
        Err(error) => panic!("Expected cancellation, received {error}"),
        Ok(_) => panic!("Canceled inspection must throw"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_authentication_status_ignores_valid_login_text_on_stdout() {
    let fixture =
        AuthenticationProcessFixture::new(FixtureOptions { stdout: "Logged in using ChatGPT", ..Default::default() });

    let status =
        CodexRuntime::authentication_status(&fixture.executable, Some(&fixture.codex_home), &CancellationToken::new())
            .await
            .unwrap();

    assert!(fixture.was_launched());
    assert_eq!(status, RuntimeAuthenticationStatus::unknown("Codex returned an unrecognized login status"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_authentication_status_does_not_expose_process_failure_output() {
    let fixture = AuthenticationProcessFixture::new(FixtureOptions {
        stdout: SEEDED_SECRET,
        stderr: SEEDED_SECRET,
        exit_code: 37,
        ..Default::default()
    });

    let status =
        CodexRuntime::authentication_status(&fixture.executable, Some(&fixture.codex_home), &CancellationToken::new())
            .await
            .unwrap();

    assert!(fixture.was_launched());
    let RuntimeAuthenticationStatus::Unknown { reason } = status else {
        panic!("A failed authentication process must remain unknown");
    };
    assert_eq!(reason, "Codex returned an unrecognized login status");
    assert!(!reason.contains(SEEDED_SECRET));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_launch_failure_does_not_expose_executable_path() {
    let fixture = AuthenticationProcessFixture::new(FixtureOptions::default());
    let missing = fixture.executable.join(SEEDED_SECRET);

    let status = CodexRuntime::authentication_status(&missing, Some(&fixture.codex_home), &CancellationToken::new())
        .await
        .unwrap();

    assert!(!fixture.was_launched());
    assert_eq!(status, RuntimeAuthenticationStatus::unknown("Codex could not verify its official login state"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancelled_authentication_status_after_launch_propagates_cancellation() {
    let fixture =
        AuthenticationProcessFixture::new(FixtureOptions { waits_for_cancellation: true, ..Default::default() });
    let executable = fixture.executable.clone();
    let codex_home = fixture.codex_home.clone();
    let cancel = CancellationToken::new();
    let task = tokio::spawn({
        let cancel = cancel.clone();
        async move { CodexRuntime::authentication_status(&executable, Some(&codex_home), &cancel).await }
    });

    let launched = fixture.wait_until_launched(Duration::from_secs(2)).await;
    cancel.cancel();
    assert!(launched, "Authentication fixture did not launch");

    match task.await.unwrap() {
        Err(RuntimeError::Cancelled) => {}
        Err(error) => panic!("Expected cancellation, received {error}"),
        Ok(_) => panic!("Cancellation after launch must propagate"),
    }
}

#[tokio::test]
async fn test_run_coding_task_requires_workspace_boundary() {
    let runtime = CodexRuntime::new(
        echo_locator(),
        Some(runner(|_| panic!("coding task must not invoke Codex without a workspace"))),
        CodexRuntime::DEFAULT_TIMEOUT,
        None,
        None,
    );

    match runtime.run_coding_task("do everything", &CancellationToken::new()).await {
        Ok(_) => panic!("expected workspace requirement"),
        Err(RuntimeError::Execution(error)) => {
            assert_eq!(error.message, "delegated execution requires an explicit workspace boundary")
        }
        Err(error) => panic!("unexpected error: {error}"),
    }
}

#[test]
fn test_final_message_extracts_agent_message_from_jsonl() {
    let output = concat!(
        "{\"msg\":{\"type\":\"thread.started\",\"thread_id\":\"t1\"}}\n",
        "{\"msg\":{\"type\":\"turn.started\"}}\n",
        "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"reasoning\",\"text\":\"thinking\"}}}\n",
        "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"{\\\"actions\\\":[]}\"}}}",
    );
    assert_eq!(CodexRuntime::final_message(output).as_deref(), Some(r#"{"actions":[]}"#));
}

#[test]
fn test_final_message_returns_last_when_multiple() {
    let output = concat!(
        "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"first\"}}}\n",
        "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"second\"}}}",
    );
    assert_eq!(CodexRuntime::final_message(output).as_deref(), Some("second"));
}

#[test]
fn test_final_message_ignores_garbage_lines() {
    let output = concat!(
        "not json at all\n",
        "{\"unrelated\":true}\n",
        "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"answer\"}}}",
    );
    assert_eq!(CodexRuntime::final_message(output).as_deref(), Some("answer"));
}

#[test]
fn test_final_message_nil_when_no_agent_message() {
    assert_eq!(CodexRuntime::final_message("{\"msg\":{\"type\":\"turn.started\"}}"), None);
    assert_eq!(CodexRuntime::final_message(""), None);
}

#[test]
fn test_final_message_joins_content_blocks() {
    let output = "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"content\":[{\"text\":\"1. One\"},{\"text\":\"\\n2. Two\"}]}}}";
    assert_eq!(CodexRuntime::final_message(output).as_deref(), Some("1. One\n2. Two"));
}

#[tokio::test]
async fn test_run_coding_task_runs_workspace_write_sandbox() {
    let observed_arguments = Arc::new(LockedValue::new(Vec::<String>::new()));
    let observed = observed_arguments.clone();
    let runtime = CodexRuntime::new(
        echo_locator(),
        Some(runner(move |arguments| {
            observed.set(arguments);
            Ok("{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"done\"}}}"
                .into())
        })),
        5.0,
        Some(std::env::temp_dir()),
        None,
    );
    let result = runtime.run_coding_task("tidy up", &CancellationToken::new()).await.unwrap();
    assert_eq!(result, "done");
    let arguments = observed_arguments.get();
    let Some(sandbox_index) = arguments.iter().position(|argument| argument == "-s") else {
        panic!("expected -s flag");
    };
    assert_eq!(arguments[sandbox_index + 1], "workspace-write");
    assert!(arguments.iter().any(|argument| argument == "--ignore-user-config"));
}

#[test]
fn test_locator_rejects_unverified_override_and_path() {
    let resources = TempDirectory::new("perry-codex-resources");
    let bundled_suffix = Path::new("CodexRuntime").join("bin").join("codex");
    let error = CodexRuntime::bundled_locator(&resources.path).expect_err("expected CLIUnavailableError");
    assert!(error.searched_paths.iter().any(|path| path.contains(bundled_suffix.to_str().unwrap())));
    assert!(!error.searched_paths.iter().any(|path| path == "/bin/codex"));
    let bundled = resources.path.join(bundled_suffix).with_extension(std::env::consts::EXE_EXTENSION);
    assert_eq!(
        error.searched_paths,
        vec![bundled.to_string_lossy().into_owned()],
        "bundled_locator takes no environment, so PERRY_CODEX_PATH and PATH cannot reach it: it searches only the bundle"
    );
}
