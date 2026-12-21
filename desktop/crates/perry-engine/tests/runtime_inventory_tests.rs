mod brain_support;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_engine::brain::runtimes::{
    ConfiguredDirectRuntime, RuntimeCliDefinition, RuntimeInventoryInspector, resolved,
};
use perry_runtimes::byok_agent_endpoint::ByokAgentEndpoint;
use perry_runtimes::runtime_status::{
    RuntimeAuthenticationStatus, RuntimeInstallationIdentity, RuntimeInstallationSource, RuntimeInstallationStatus,
};

const SEEDED_SECRET: &str = "seeded-secret";

struct Fixture {
    executable: PathBuf,
    installation: RuntimeInstallationStatus,
    authentication: RuntimeAuthenticationStatus,
    events: Vec<String>,
    observed_executables: Vec<PathBuf>,
    cancel_at: Option<String>,
    fail_at: Option<String>,
    authenticates_in_app: bool,
}

type Shared = Arc<Mutex<Fixture>>;

fn fixture() -> Shared {
    Arc::new(Mutex::new(Fixture {
        executable: PathBuf::from("/fixture/runtime"),
        installation: RuntimeInstallationStatus::Verified(RuntimeInstallationIdentity {
            source: RuntimeInstallationSource::OfficialCli,
            version: Some("1.0".into()),
            executable_path: None,
            artifact_sha256: None,
        }),
        authentication: RuntimeAuthenticationStatus::Configured,
        events: Vec::new(),
        observed_executables: Vec::new(),
        cancel_at: None,
        fail_at: None,
        authenticates_in_app: false,
    }))
}

fn stage(fixture: &Shared, name: &str, executable: PathBuf) -> Result<(), BrainError> {
    let mut state = fixture.lock().unwrap();
    state.events.push(name.into());
    state.observed_executables.push(executable);
    if state.cancel_at.as_deref() == Some(name) {
        cancel::current().expect("runs in a task").cancel();
    }
    if state.fail_at.as_deref() == Some(name) {
        return Err(BrainError::other(SEEDED_SECRET));
    }
    Ok(())
}

fn definition(fixture: &Shared) -> RuntimeCliDefinition {
    let locate = fixture.clone();
    let verify = fixture.clone();
    let authenticate = fixture.clone();
    RuntimeCliDefinition {
        name: "Fixture CLI".into(),
        uses_provider_authentication: false,
        unverified_message: "Fixture CLI could not be verified.".into(),
        locate: Arc::new(move || {
            let mut state = locate.lock().unwrap();
            state.events.push("locate".into());
            Ok(state.executable.clone())
        }),
        verify: Arc::new(move |executable| {
            let fixture = verify.clone();
            Box::pin(async move {
                stage(&fixture, "verify", executable)?;
                Ok(fixture.lock().unwrap().installation.clone())
            })
        }),
        authenticate: Arc::new(move |executable| {
            let fixture = authenticate.clone();
            Box::pin(async move {
                stage(&fixture, "authenticate", executable)?;
                Ok(fixture.lock().unwrap().authentication.clone())
            })
        }),
        id: "fixture.cli".into(),
        sign_in_arguments: vec!["login".into()],
        sign_out_arguments: vec!["logout".into()],
        environment: BTreeMap::from([("CODEX_HOME".to_owned(), "/fixture/private-home".to_owned())]),
        authenticates_in_app: fixture.lock().unwrap().authenticates_in_app,
    }
}

fn inspector(fixture: &Shared) -> RuntimeInventoryInspector {
    RuntimeInventoryInspector::new(Arc::new(|| Ok(None)), vec![definition(fixture)])
}

fn usable(status: Option<&RuntimeAuthenticationStatus>) -> bool {
    status.is_some_and(RuntimeAuthenticationStatus::is_usable)
}

fn events(fixture: &Shared) -> Vec<String> {
    fixture.lock().unwrap().events.clone()
}

#[tokio::test]
async fn test_inspection_resolves_once_and_uses_the_same_executable_for_every_stage() {
    let fixture = fixture();
    let directory = brain_support::temp_dir();
    let executable = directory.path().join("runtime");
    std::fs::write(&executable, "fixture").unwrap();
    let alias = directory.path().join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&executable, &alias).unwrap();
    #[cfg(windows)]
    if std::os::windows::fs::symlink_file(&executable, &alias).is_err() {
        std::fs::hard_link(&executable, &alias).unwrap();
    }
    fixture.lock().unwrap().executable = alias.clone();
    let setup = inspector(&fixture).inspect().await.unwrap();

    let target = if std::fs::symlink_metadata(&alias).unwrap().file_type().is_symlink() {
        resolved(&executable)
    } else {
        resolved(&alias)
    };
    assert_eq!(events(&fixture), ["locate", "verify", "authenticate"]);
    assert_eq!(fixture.lock().unwrap().observed_executables, vec![target.clone(); 2]);
    let record = setup.records.first().unwrap();
    assert_eq!(record.sign_in_command.as_ref().map(|command| &command.executable), Some(&target));
    assert_eq!(record.sign_out_command.as_ref().map(|command| &command.executable), Some(&target));
    assert_eq!(
        record.sign_in_command.as_ref().map(|command| command.environment.clone()),
        Some(BTreeMap::from([("CODEX_HOME".to_owned(), "/fixture/private-home".to_owned())]))
    );
}

#[tokio::test]
async fn test_rejected_installation_has_no_authentication_commands() {
    let fixture = fixture();
    fixture.lock().unwrap().installation = RuntimeInstallationStatus::Unverified { reason: "checksum mismatch".into() };
    let setup = inspector(&fixture).inspect().await.unwrap();

    assert_eq!(events(&fixture), ["locate", "verify"]);
    let record = setup.records.first().unwrap();
    assert_eq!(record.authentication, None);
    assert_eq!(record.sign_in_command, None);
    assert_eq!(record.sign_out_command, None);
    assert!(!usable(record.authentication.as_ref()));
}

#[tokio::test]
async fn test_configured_credentials_allow_running_without_claiming_readiness() {
    let fixture = fixture();
    let setup = inspector(&fixture).inspect().await.unwrap();
    let record = setup.records.first().unwrap();

    assert_eq!(record.authentication, Some(RuntimeAuthenticationStatus::Configured));
    assert!(usable(record.authentication.as_ref()));
    assert!(!record.is_ready);
}

#[tokio::test]
async fn test_cancellation_during_verification_or_authentication_returns_no_inventory() {
    for stage in ["verify", "authenticate"] {
        let fixture = fixture();
        fixture.lock().unwrap().cancel_at = Some(stage.into());
        let inspector = inspector(&fixture);
        let result = cancel::spawn(async move { inspector.inspect().await }).join().await.unwrap();
        match result {
            Err(BrainError::Cancelled) => {}
            Ok(_) => panic!("Cancellation must prevent a completed setup"),
            Err(error) => panic!("Expected cancellation, received {error}"),
        }
        if stage == "verify" {
            assert!(!events(&fixture).contains(&"authenticate".to_owned()));
        }
    }
}

#[tokio::test]
async fn test_every_inspection_refreshes_executable_and_authentication_state() {
    let fixture = fixture();
    let inspector = inspector(&fixture);
    inspector.inspect().await.unwrap();
    {
        let mut state = fixture.lock().unwrap();
        state.executable = PathBuf::from("/fixture/replacement");
        state.authentication = RuntimeAuthenticationStatus::Missing;
    }
    let setup = inspector.inspect().await.unwrap();

    let state = fixture.lock().unwrap();
    assert_eq!(state.events.iter().filter(|event| *event == "locate").count(), 2);
    assert_eq!(state.observed_executables.last(), Some(&resolved(&state.executable)));
    assert_eq!(setup.records.first().unwrap().authentication, Some(RuntimeAuthenticationStatus::Missing));
    assert_eq!(
        setup.records.first().unwrap().sign_in_command.as_ref().map(|command| command.executable.clone()),
        Some(resolved(&state.executable))
    );
}

#[tokio::test]
async fn test_official_and_custom_providers_produce_summaries() {
    let cases = [
        ("https://api.openai.com", "OpenAI"),
        ("https://api.anthropic.com", "Anthropic"),
        ("https://generativelanguage.googleapis.com", "Gemini"),
        ("https://openrouter.ai/api", "OpenRouter"),
        ("https://custom.example", "Custom"),
    ];
    for (url, summary_name) in cases {
        let fixture = fixture();
        let endpoint = ByokAgentEndpoint::new(url, "fixture-model");
        let inspector = RuntimeInventoryInspector::new(
            Arc::new(move || {
                Ok(Some(ConfiguredDirectRuntime { endpoint: endpoint.clone(), credential: "fixture-secret".into() }))
            }),
            vec![definition(&fixture)],
        );
        let setup = inspector.inspect().await.unwrap();
        assert_eq!(setup.summary, format!("{summary_name} key saved. I check it when a task starts."), "{url}");
    }
}

#[tokio::test]
async fn test_credential_failure_is_sanitized() {
    let setup = RuntimeInventoryInspector::new(Arc::new(|| Err(BrainError::other(SEEDED_SECRET))), Vec::new())
        .inspect()
        .await
        .unwrap();

    assert_eq!(
        setup.summary,
        format!("I couldn’t read your API key from the {}.", perry_core::machine::CREDENTIAL_STORE)
    );
    assert!(!setup.summary.contains(SEEDED_SECRET));
}

#[tokio::test]
async fn test_ordinary_probe_failures_keep_records_and_sanitize_errors() {
    for stage in ["verify", "authenticate"] {
        let fixture = fixture();
        fixture.lock().unwrap().fail_at = Some(stage.into());
        let setup = inspector(&fixture).inspect().await.unwrap();
        let record = setup.records.first().unwrap();
        assert!(!usable(record.authentication.as_ref()));
        assert!(!record.status.contains(SEEDED_SECRET));
        if stage == "verify" {
            assert!(!events(&fixture).contains(&"authenticate".to_owned()));
            assert_eq!(record.sign_in_command, None);
        } else {
            assert!(record.sign_in_command.is_some());
            assert_eq!(
                record.authentication,
                Some(RuntimeAuthenticationStatus::unknown("Fixture CLI authentication inspection failed"))
            );
        }
    }
}

#[test]
fn test_production_definitions_keep_codex_home_and_expected_adapters() {
    let home = PathBuf::from("/fixture/perry-private-codex");
    let definitions =
        RuntimeCliDefinition::production(Some(home.clone()), PathBuf::from("/fixture/resources"), None, None);
    assert_eq!(definitions.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Bundled Codex", "Claude Code"]);
    assert_eq!(definitions.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["cli.codex", "cli.claude-code"]);
    assert_eq!(definitions.iter().map(|d| d.authenticates_in_app).collect::<Vec<_>>(), [true, false]);
    assert_eq!(
        definitions[0].environment,
        BTreeMap::from([("CODEX_HOME".to_owned(), home.to_string_lossy().into_owned())])
    );
    assert_eq!(definitions[0].sign_in_arguments, ["login", "--device-auth"]);
}

#[tokio::test]
async fn test_in_app_authenticating_runtime_carries_no_copy_commands() {
    let fixture = fixture();
    {
        let mut state = fixture.lock().unwrap();
        state.authenticates_in_app = true;
        state.authentication = RuntimeAuthenticationStatus::Missing;
    }
    let setup = inspector(&fixture).inspect().await.unwrap();
    let record = setup.records.first().unwrap();

    assert!(record.authenticates_in_app);
    assert_eq!(record.authentication, Some(RuntimeAuthenticationStatus::Missing));
    assert_eq!(record.sign_in_command, None);
    assert_eq!(record.sign_out_command, None);
    assert!(!usable(record.authentication.as_ref()));
}

#[tokio::test]
async fn production_definitions_verify_codex_against_the_pin_and_claude_by_its_signer() {
    let directory = brain_support::temp_dir();
    let impostor = directory.path().join("runtime");
    std::fs::write(&impostor, "not the pinned build").unwrap();
    let definitions = RuntimeCliDefinition::production(
        Some(directory.path().join("codex-home")),
        directory.path().to_path_buf(),
        None,
        None,
    );
    assert_eq!(
        (definitions[0].verify)(impostor.clone()).await.unwrap(),
        RuntimeInstallationStatus::Unverified {
            reason: "bundled Codex checksum does not match the pinned artifact".into()
        }
    );
    let refused = if cfg!(target_os = "linux") {
        "Claude Code does not match a build Anthropic published"
    } else {
        "Claude Code is not signed by Anthropic"
    };
    assert_eq!(
        (definitions[1].verify)(impostor).await.unwrap(),
        RuntimeInstallationStatus::Unverified { reason: refused.into() }
    );
}

#[tokio::test]
async fn test_missing_private_codex_home_rejects_codex_and_explains_recovery() {
    let resources = brain_support::temp_dir();
    let bin = resources.path().join("CodexRuntime").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let codex = bin.join(if cfg!(windows) { "codex.exe" } else { "codex" });
    std::fs::write(&codex, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let definition = RuntimeCliDefinition::production(None, resources.path().to_path_buf(), None, None).remove(0);
    let status = (definition.verify)(PathBuf::from("/must-not-launch/runtime")).await.unwrap();

    assert_eq!(
        status,
        RuntimeInstallationStatus::Unverified { reason: "Codex’s private folder isn’t available".into() }
    );
    let inspected = definition.inspect().await.unwrap();
    let record = inspected.unwrap();
    assert!(!usable(record.authentication.as_ref()));
    assert_eq!(record.sign_in_command, None);
    assert!(record.status.contains("Check storage and folder permissions"));
}

#[tokio::test]
async fn a_verified_runtime_without_a_version_is_rejected() {
    for version in [None, Some(String::new())] {
        let fixture = fixture();
        fixture.lock().unwrap().installation = RuntimeInstallationStatus::Verified(RuntimeInstallationIdentity {
            source: RuntimeInstallationSource::OfficialCli,
            version,
            executable_path: None,
            artifact_sha256: None,
        });
        let setup = inspector(&fixture).inspect().await.unwrap();
        assert_eq!(events(&fixture), ["locate", "verify"]);
        let record = setup.records.first().unwrap();
        assert_eq!(record.status, "Fixture CLI could not be verified.");
        assert_eq!(record.authentication, None);
        assert_eq!(record.sign_in_command, None);
        assert!(!record.is_ready);
    }
}
