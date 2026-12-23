mod brain_support;

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use perry_contract::state::brain::{ModelChoice, SetupState};
use perry_engine::brain::controller::{
    ANTHROPIC_WINDOWS_SIGNER, BrainController, LocateClaude, TrustClaude, is_signed_by_anthropic,
};
use perry_engine::brain::runtimes::{MODEL_CHOICES, RuntimeSetupRecord, RuntimeSetupSnapshot, resolved};
use perry_platform::child_process::is_executable_file;
use perry_platform::code_identity::Identity;
use perry_platform::testing::code_identity::FixedCodeIdentity;
use perry_runtimes::runtime_status::RuntimeAuthenticationStatus;

fn record(id: &str, authentication: Option<RuntimeAuthenticationStatus>) -> RuntimeSetupRecord {
    RuntimeSetupRecord {
        id: id.into(),
        name: id.into(),
        status: String::new(),
        is_ready: authentication == Some(RuntimeAuthenticationStatus::Authenticated),
        authentication,
        sign_in_command: None,
        sign_out_command: None,
        authenticates_in_app: false,
    }
}

fn snapshot(codex: Option<RuntimeSetupRecord>, claude: Option<RuntimeSetupRecord>) -> RuntimeSetupSnapshot {
    RuntimeSetupSnapshot {
        summary: String::new(),
        records: [codex, claude].into_iter().flatten().collect(),
        looked: true,
    }
}

fn ready(detail: &str) -> SetupState {
    SetupState::Ready { detail: detail.into() }
}

#[test]
fn test_claude_code_probe_results_map_to_setup_states() {
    let claude = |status| Some(record("cli.claude-code", status));
    let cases = [
        (claude(Some(RuntimeAuthenticationStatus::Authenticated)), ready("Signed in with Claude Code")),
        (claude(Some(RuntimeAuthenticationStatus::Missing)), SetupState::NeedsSignIn),
        (claude(Some(RuntimeAuthenticationStatus::Invalid { reason: "expired".into() })), SetupState::NeedsSignIn),
        (
            claude(Some(RuntimeAuthenticationStatus::Unknown { reason: "probe timed out".into() })),
            SetupState::Unchecked,
        ),
        (claude(Some(RuntimeAuthenticationStatus::Configured)), SetupState::Unchecked),
        (claude(None), SetupState::NotInstalled),
        (None, SetupState::NotInstalled),
    ];
    for (claude, expected) in cases {
        let label = format!("{:?}", claude.as_ref().map(|record| record.authentication.clone()));
        let states = snapshot(Some(record("cli.codex", Some(RuntimeAuthenticationStatus::Authenticated))), claude)
            .setup_states(None, false);
        assert_eq!(states.get(&ModelChoice::ClaudeCode), Some(&expected), "{label}");
    }
}

#[test]
fn test_chat_gpt_probe_results_map_to_setup_states() {
    let cases = [
        (Some(RuntimeAuthenticationStatus::Authenticated), Some("me@example.com"), ready("me@example.com")),
        (Some(RuntimeAuthenticationStatus::Authenticated), None, ready("Signed in with ChatGPT")),
        (Some(RuntimeAuthenticationStatus::Missing), None, SetupState::NeedsSignIn),
        (Some(RuntimeAuthenticationStatus::Unknown { reason: "timed out".into() }), None, SetupState::Unchecked),
        (None, None, SetupState::NotInstalled),
    ];
    for (authentication, email, expected) in cases {
        let label = format!("{authentication:?}");
        let states = snapshot(Some(record("cli.codex", authentication)), None).setup_states(email, false);
        assert_eq!(states.get(&ModelChoice::ChatGpt), Some(&expected), "{label}");
    }
}

#[test]
fn test_acp_agents_are_installed_never_signed_in() {
    let codex = || Some(record("cli.codex", Some(RuntimeAuthenticationStatus::Authenticated)));
    let installed = snapshot(codex(), None).setup_states(None, true);
    let missing = snapshot(codex(), None).setup_states(None, false);
    assert_eq!(installed.get(&ModelChoice::Acp), Some(&ready("Installed")));
    assert_eq!(missing.get(&ModelChoice::Acp), Some(&SetupState::NotInstalled));
}

#[test]
fn test_a_failed_inspection_leaves_cli_rows_unchecked() {
    let states = RuntimeSetupSnapshot {
        summary: "I couldn’t look for coding agents. Choose Check again.".into(),
        records: Vec::new(),
        looked: false,
    }
    .setup_states(None, false);
    assert_eq!(states.get(&ModelChoice::ChatGpt), Some(&SetupState::Unchecked));
    assert_eq!(states.get(&ModelChoice::ClaudeCode), Some(&SetupState::Unchecked));
}

#[test]
fn test_every_choice_has_a_state_and_starts_unchecked() {
    let brain = brain_support::brain(brain_support::defaults());
    let all: HashSet<ModelChoice> = MODEL_CHOICES.into_iter().collect();
    assert_eq!(brain.setup_states().keys().copied().collect::<HashSet<_>>(), all);
    assert!(brain.setup_states().values().all(|state| *state == SetupState::Unchecked));
    let states = snapshot(None, None).setup_states(None, false);
    assert_eq!(states.keys().copied().collect::<HashSet<_>>(), all);
}

fn impostor() -> (tempfile::TempDir, PathBuf) {
    let directory = brain_support::temp_dir();
    let impostor = directory.path().join(if cfg!(windows) { "claude.exe" } else { "claude" });
    std::fs::write(&impostor, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&impostor, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    (directory, impostor)
}

fn locate(path: PathBuf) -> LocateClaude {
    Arc::new(move || Ok(path.clone()))
}

#[test]
fn test_claude_code_binary_not_signed_by_anthropic_is_not_used() {
    let (_directory, impostor) = impostor();
    assert!(is_executable_file(&impostor));
    let unsigned = FixedCodeIdentity::default();
    let provider = BrainController::make_claude_code_provider(
        None,
        brain_support::defaults(),
        &locate(impostor),
        Some(&unsigned),
        None,
    );
    assert!(provider.is_none());
}

fn signed_by(path: &std::path::Path, signer: &str) -> FixedCodeIdentity {
    FixedCodeIdentity {
        identities: BTreeMap::from([(
            resolved(path),
            Identity { signer: Some(signer.into()), sha256: "0".repeat(64) },
        )]),
    }
}

#[test]
fn claude_code_signed_by_someone_else_is_not_used() {
    let (_directory, impostor) = impostor();
    let identity = signed_by(&impostor, "Example Corp");
    assert!(!is_signed_by_anthropic(Some(&identity), &impostor));
    assert!(!is_signed_by_anthropic(None, &impostor));
    assert!(
        BrainController::make_claude_code_provider(
            None,
            brain_support::defaults(),
            &locate(impostor),
            Some(&identity),
            None
        )
        .is_none()
    );
}

#[test]
fn claude_code_signed_by_anthropic_is_used_only_on_windows() {
    let (_directory, binary) = impostor();
    let identity = signed_by(&binary, ANTHROPIC_WINDOWS_SIGNER);
    assert_eq!(is_signed_by_anthropic(Some(&identity), &binary), cfg!(windows));
    let provider = BrainController::make_claude_code_provider(
        None,
        brain_support::defaults(),
        &locate(binary),
        Some(&identity),
        None,
    );
    assert_eq!(provider.is_some(), cfg!(windows));
}

fn counting_brain(path: PathBuf, trust: TrustClaude) -> BrainController {
    let mut options = brain_support::options(brain_support::defaults());
    options.locate_claude = locate(path);
    options.trust_claude = Some(trust);
    BrainController::new(options)
}

#[test]
fn test_another_brain_call_completes_while_a_slow_claude_code_check_runs() {
    let (_directory, binary) = impostor();
    let (started, started_receiver) = mpsc::channel();
    let (release, release_receiver) = mpsc::channel::<()>();
    let release_receiver = Mutex::new(release_receiver);
    let brain = counting_brain(
        binary,
        Arc::new(move |_| {
            started.send(()).unwrap();
            release_receiver.lock().unwrap().recv_timeout(Duration::from_secs(20)).is_ok()
        }),
    );
    let checking = {
        let brain = brain.clone();
        std::thread::spawn(move || brain.claude_code_available())
    };
    started_receiver.recv_timeout(Duration::from_secs(10)).expect("the check started");
    let (done, done_receiver) = mpsc::channel();
    {
        let brain = brain.clone();
        std::thread::spawn(move || {
            let states = brain.setup_states();
            let slice = brain.slice();
            done.send((states.len(), slice.selected_model)).unwrap();
        });
    }
    let answered = done_receiver.recv_timeout(Duration::from_secs(2));
    release.send(()).unwrap();
    assert!(answered.is_ok(), "a brain call waited on the Claude Code check");
    assert!(checking.join().unwrap());
}

#[test]
fn test_a_claude_code_file_that_changes_during_its_check_is_not_trusted() {
    let (_directory, binary) = impostor();
    let checks = Arc::new(AtomicUsize::new(0));
    let brain = counting_brain(binary.clone(), {
        let checks = checks.clone();
        Arc::new(move |path| {
            if checks.fetch_add(1, Ordering::SeqCst) == 0 {
                std::fs::OpenOptions::new().append(true).open(path).unwrap().write_all(b"# updated\n").unwrap();
            }
            true
        })
    });
    assert!(!brain.claude_code_available(), "a result for a file that changed during the check was kept");
    assert!(brain.claude_code_available());
    assert!(brain.claude_code_available());
    assert_eq!(checks.load(Ordering::SeqCst), 2, "an unchanged trusted file is not checked again");
    std::fs::OpenOptions::new().append(true).open(&binary).unwrap().write_all(b"# replaced\n").unwrap();
    assert!(brain.claude_code_available());
    assert_eq!(checks.load(Ordering::SeqCst), 3, "a changed file is checked again");
}

#[test]
fn test_claude_code_installed_after_perry_starts_is_found_without_a_relaunch() {
    let directory = brain_support::temp_dir();
    let binary = directory.path().join("claude");
    let checks = Arc::new(AtomicUsize::new(0));
    let brain = counting_brain(binary.clone(), {
        let checks = checks.clone();
        Arc::new(move |path| {
            checks.fetch_add(1, Ordering::SeqCst);
            path.exists()
        })
    });
    assert!(!brain.claude_code_available());
    assert!(!brain.claude_code_available());
    let unchanged = checks.load(Ordering::SeqCst);
    assert_eq!(unchanged, if cfg!(target_os = "linux") { 2 } else { 1 }, "Linux alone re-checks an untrusted file");
    std::fs::write(&binary, "#!/bin/sh\nexit 0\n").unwrap();
    assert!(brain.claude_code_available(), "the new install was not noticed");
}
