mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use perry_runtimes::cli_runtime::{
    CliRuntime, DEFAULT_MAXIMUM_OUTPUT_BYTES, ProcessProfile, locate_executable, process_environment, run_process,
};
use perry_runtimes::runtime_status::RuntimeAuthenticationStatus;
use perry_runtimes::{CancellationToken, RuntimeError};

fn unknown(reason: &str) -> RuntimeAuthenticationStatus {
    RuntimeAuthenticationStatus::unknown(reason)
}

fn environment(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
}

#[test]
fn test_login_status_requires_typed_json_and_matching_exit_status() {
    assert_eq!(
        CliRuntime::authentication_status_from(r#"{"loggedIn":true}"#, 0),
        RuntimeAuthenticationStatus::Authenticated
    );
    assert_eq!(
        CliRuntime::authentication_status_from(r#"{"loggedIn":false}"#, 1),
        RuntimeAuthenticationStatus::Missing
    );
    for output in [r#"{"loggedIn":1}"#, r#"{"loggedIn":"true"}"#, "{}", "not json", r#"{"loggedIn":null}"#] {
        assert!(
            matches!(CliRuntime::authentication_status_from(output, 0), RuntimeAuthenticationStatus::Unknown { .. }),
            "Malformed login status must stay unknown"
        );
    }
    assert!(!CliRuntime::authentication_status_from(r#"{"loggedIn":true}"#, 1).is_usable());
    assert!(
        matches!(
            CliRuntime::authentication_status_from(r#"{"loggedIn":false}"#, 0),
            RuntimeAuthenticationStatus::Unknown { .. }
        ),
        "A contradictory exit status must stay unknown"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancelled_login_inspection_does_not_launch_or_publish_status() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result = CliRuntime::authentication_status(&PathBuf::from("/must-not-run/claude"), &cancel).await;
    match result {
        Err(RuntimeError::Cancelled) => {}
        Err(error) => panic!("Expected cancellation, received {error}"),
        Ok(_) => panic!("Canceled inspection must throw"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_authentication_status_ignores_valid_json_on_stderr() {
    let fixture =
        AuthenticationProcessFixture::new(FixtureOptions { stderr: r#"{"loggedIn":true}"#, ..Default::default() });

    let status = CliRuntime::authentication_status(&fixture.executable, &CancellationToken::new()).await.unwrap();

    assert!(fixture.was_launched());
    assert_eq!(status, unknown("Claude Code returned an unrecognized login status"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_authentication_status_does_not_expose_process_failure_output() {
    let fixture = AuthenticationProcessFixture::new(FixtureOptions {
        stdout: SEEDED_SECRET,
        stderr: SEEDED_SECRET,
        exit_code: 37,
        ..Default::default()
    });

    let status = CliRuntime::authentication_status(&fixture.executable, &CancellationToken::new()).await.unwrap();

    assert!(fixture.was_launched());
    let RuntimeAuthenticationStatus::Unknown { reason } = status else {
        panic!("A failed authentication process must remain unknown");
    };
    assert_eq!(reason, "Claude Code returned an unrecognized login status");
    assert!(!reason.contains(SEEDED_SECRET));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_launch_failure_does_not_expose_executable_path() {
    let fixture = AuthenticationProcessFixture::new(FixtureOptions::default());
    let missing = fixture.executable.join(SEEDED_SECRET);

    let status = CliRuntime::authentication_status(&missing, &CancellationToken::new()).await.unwrap();

    assert!(!fixture.was_launched());
    assert_eq!(status, unknown("Claude Code could not verify its official login state"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancelled_authentication_status_after_launch_propagates_cancellation() {
    let fixture =
        AuthenticationProcessFixture::new(FixtureOptions { waits_for_cancellation: true, ..Default::default() });
    let executable = fixture.executable.clone();
    let cancel = CancellationToken::new();
    let task = tokio::spawn({
        let cancel = cancel.clone();
        async move { CliRuntime::authentication_status(&executable, &cancel).await }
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

/// Windows waits out a CLI that Defender holds back on its first run; Linux and macOS keep
/// Swift's 3 s.
#[tokio::test(flavor = "multi_thread")]
async fn test_authentication_status_waits_out_a_slow_first_run_on_windows() {
    let fixture = AuthenticationProcessFixture::new(FixtureOptions {
        stdout: r#"{"loggedIn":true}"#,
        delay_seconds: 5.0,
        ..Default::default()
    });

    let status = CliRuntime::authentication_status(&fixture.executable, &CancellationToken::new()).await.unwrap();

    assert!(fixture.was_launched());
    let expected = if cfg!(windows) {
        RuntimeAuthenticationStatus::Authenticated
    } else {
        unknown("Claude Code could not verify its official login state")
    };
    assert_eq!(status, expected);
}

#[test]
fn test_locator_throws_with_searched_paths_when_missing() {
    let home = format!("/nonexistent-home-{}", uuid::Uuid::new_v4());
    let error = locate_executable(&environment(&[("HOME", &home)])).unwrap_err();
    let expected = if cfg!(windows) {
        format!(r"{home}\.local\bin\claude.exe")
    } else if cfg!(target_os = "macos") {
        "/opt/homebrew/bin/claude".to_owned()
    } else {
        "/usr/local/bin/claude".to_owned()
    };
    assert!(error.to_string().contains(&expected), "{error}");
}

#[test]
fn test_codex_profile_uses_dedicated_runtime_home() {
    let runtime_home = PathBuf::from("/tmp/perry-codex-home");
    let environment = process_environment(
        &environment(&[("HOME", "/Users/test"), ("CODEX_HOME", "/Users/test/.codex")]),
        &ProcessProfile::Codex { runtime_home: runtime_home.clone() },
    );

    assert_eq!(environment.get("HOME").map(String::as_str), Some("/Users/test"));
    assert_eq!(environment.get("CODEX_HOME").map(String::as_str), Some(runtime_home.to_str().unwrap()));
}

#[test]
fn test_process_environment_drops_unrelated_secrets() {
    let environment = process_environment(
        &environment(&[
            ("HOME", "/Users/test"),
            ("PATH", "/usr/bin"),
            ("LANG", "en_US.UTF-8"),
            ("AWS_SECRET_ACCESS_KEY", "secret"),
            ("OPENAI_API_KEY", "secret"),
        ]),
        &ProcessProfile::Standard,
    );

    let (path, shell) = if cfg!(windows) {
        (r"C:\Windows\System32;C:\Windows;C:\Windows\System32\Wbem;C:\Windows\System32\WindowsPowerShell\v1.0", None)
    } else if cfg!(target_os = "macos") {
        ("/usr/bin:/bin:/usr/sbin:/sbin", Some("/bin/zsh"))
    } else {
        ("/usr/bin:/bin:/usr/sbin:/sbin", Some("/bin/bash"))
    };
    assert_eq!(environment.get("HOME").map(String::as_str), Some("/Users/test"));
    assert_eq!(environment.get("PATH").map(String::as_str), Some(path));
    assert_eq!(environment.get("SHELL").map(String::as_str), shell);
    assert_eq!(environment.get("DISABLE_AUTOUPDATER").map(String::as_str), Some("1"));
    assert_eq!(environment.get("LANG").map(String::as_str), Some("en_US.UTF-8"));
    assert_eq!(environment.get("AWS_SECRET_ACCESS_KEY"), None);
    assert_eq!(environment.get("OPENAI_API_KEY"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_run_process_terminates_on_timeout() {
    warm_fixture();
    let started = Instant::now();
    let result = run_process(
        &fixture_executable(),
        &args(&["sleep", "30"]),
        0.4,
        None,
        &ProcessProfile::Standard,
        DEFAULT_MAXIMUM_OUTPUT_BYTES,
        &CancellationToken::new(),
    )
    .await;
    match result {
        Err(RuntimeError::Execution(error)) => assert_eq!(error.message, "CLI execution exceeded its timeout"),
        Err(error) => panic!("Expected an execution timeout, got {error}"),
        Ok(_) => panic!("A timed-out process must throw"),
    }
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_non_zero_exit_throws_with_stderr() {
    let fixture = AuthenticationProcessFixture::new(FixtureOptions {
        stdout: "partial output",
        stderr: "claude failed loudly",
        exit_code: 1,
        ..Default::default()
    });
    let executable = fixture.executable.clone();
    let runtime = CliRuntime::new(Some(Arc::new(move || Ok(executable.clone()))), None, 5.0, None);

    match runtime.invoke(&["anything"], &CancellationToken::new()).await {
        Ok(output) => panic!("expected failure, got {output:?}"),
        Err(error) => {
            let message = error.to_string();
            assert!(message.contains("exited"), "{message}");
            assert!(message.contains("claude failed loudly"), "{message}");
        }
    }
    assert!(fixture.was_launched());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_default_runner_returns_trimmed_stdout() {
    let fixture = AuthenticationProcessFixture::new(FixtureOptions {
        stdout: " \t final answer \n",
        stderr: "progress noise",
        ..Default::default()
    });
    let executable = fixture.executable.clone();
    let runtime = CliRuntime::new(Some(Arc::new(move || Ok(executable.clone()))), None, 5.0, None);

    let output = runtime.invoke(&["-p", "question"], &CancellationToken::new()).await.unwrap();

    assert_eq!(output, "final answer");
    assert!(fixture.was_launched());
}

#[cfg(windows)]
#[test]
fn test_an_npm_install_is_run_as_the_program_its_shim_starts() {
    let directory = tempfile::tempdir().unwrap();
    let npm = directory.path().join("npm");
    let native = npm.join(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe");
    std::fs::create_dir_all(native.parent().unwrap()).unwrap();
    std::fs::write(&native, "").unwrap();
    std::fs::write(npm.join("claude.cmd"), "").unwrap();
    let home = directory.path().to_string_lossy().into_owned();
    let environment = [("HOME".to_owned(), home.clone()), ("APPDATA".to_owned(), home)].into();
    assert_eq!(perry_runtimes::cli_runtime::locate_executable(&environment).unwrap(), native);
    std::fs::remove_file(npm.join("claude.cmd")).unwrap();
    assert!(perry_runtimes::cli_runtime::locate_executable(&environment).is_err(), "a leftover without its shim");
}
