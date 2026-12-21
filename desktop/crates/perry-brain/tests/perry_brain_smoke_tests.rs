mod common;

use std::process::Command;

fn smoke() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_perry-brain-smoke"));
    command.env_remove("PERRY_CODEX_HOME").env_remove("PERRY_CODEX_BIN");
    command
}

#[test]
fn test_smoke_streams_one_reply_from_the_codex_app_server() {
    let fake = common::fake_executable("codex");
    let home = tempfile::tempdir().unwrap();
    let output = smoke()
        .args(["--provider", "codex", "--codex-bin"])
        .arg(&fake.path)
        .arg("--codex-home")
        .arg(home.path())
        .arg("Say hello.")
        .env("SCENARIO", "b")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    assert!(stdout.starts_with("Hello from fake-codex"), "{stdout}");
    assert!(stdout.contains("\nusage in=30 out=9\n"), "{stdout}");
    assert!(stdout.contains("provider=codex stop=Some(EndTurn)"), "{stdout}");
}

#[test]
fn test_smoke_refuses_unknown_options_and_login_off_codex() {
    let unknown = smoke().arg("--bogus").output().unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&unknown.stderr), "unknown option: --bogus\n");
    let login = smoke().args(["--provider", "openai", "--login"]).output().unwrap();
    assert_eq!(login.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&login.stderr), "--login only applies to --provider codex\n");
    let local = smoke().args(["--provider", "ollama", "hi"]).output().unwrap();
    assert_eq!(local.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&local.stderr).contains("usage: ollama:<model>"));
}

#[test]
fn test_smoke_reports_the_on_device_model_unavailable_off_macos() {
    let output = smoke().args(["--provider", "apple", "hi"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("error: Apple Intelligence is not available on this device"), "{stdout}");
    assert!(stdout.contains("provider=apple stop=None"), "{stdout}");
}
