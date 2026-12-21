mod brain_support;

use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpDataLoading, HttpRequest, HttpResponse};
use perry_brain::providers::acp_agent::AcpAgent;
use perry_contract::state::brain::AcpAvailabilityRow;
use perry_engine::brain::controller::BrainController;
use perry_engine::brain::profiles::ModelProfile;

struct ScriptedData {
    status: u16,
    body: String,
    requests: Mutex<Vec<HttpRequest>>,
}

impl ScriptedData {
    fn new(status: u16, body: &str) -> Arc<Self> {
        Arc::new(Self { status, body: body.to_owned(), requests: Mutex::default() })
    }
}

#[async_trait]
impl HttpDataLoading for ScriptedData {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        let response = HttpResponse::new(request.url.clone(), self.status, Vec::new());
        self.requests.lock().unwrap().push(request);
        Ok((response, self.body.clone().into_bytes()))
    }
}

fn brain_with(
    data: Arc<ScriptedData>,
    configure: impl FnOnce(&mut perry_engine::brain::controller::BrainOptions),
) -> BrainController {
    let mut options = brain_support::options(brain_support::defaults());
    options.data_loader = data;
    configure(&mut options);
    BrainController::new(options)
}

fn executable(directory: &Path, name: &str) -> std::path::PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, "#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

#[test]
fn installed_agents_list_resolves_known_agents_from_the_search_paths() {
    let root = tempfile::tempdir().unwrap();
    executable(root.path(), "goose");
    executable(root.path(), "gemini");
    let paths = vec![root.path().to_string_lossy().into_owned()];
    let brain = brain_with(ScriptedData::new(200, ""), |options| options.acp_search_paths = paths);
    let ids = || brain.slice().installed_agents.into_iter().map(|agent| agent.id).collect::<Vec<_>>();
    assert_eq!(ids(), ["gemini", "goose"]);

    let custom = AcpAgent::new("Mine", executable(root.path(), "my-agent").to_string_lossy(), vec!["acp".into()]);
    brain.set_acp_agent(custom.clone());
    assert_eq!(ids(), ["gemini", "goose", custom.id.as_str()]);

    let gone = AcpAgent::new("Gone", root.path().join("missing").to_string_lossy(), Vec::new());
    brain.set_acp_agent(gone);
    assert_eq!(ids(), ["gemini", "goose"]);
}

#[test]
fn no_installed_agents_when_no_search_path_holds_one() {
    let root = tempfile::tempdir().unwrap();
    let paths = vec![root.path().to_string_lossy().into_owned()];
    let brain = brain_with(ScriptedData::new(200, ""), |options| options.acp_search_paths = paths);
    assert!(brain.slice().installed_agents.is_empty());
}

#[test]
fn has_key_is_false_when_the_secret_is_missing() {
    let brain = brain_with(ScriptedData::new(200, ""), |options| {
        options.read_credential = Arc::new(|account| match account {
            "kept" => Ok(Some("sk-kept".to_owned())),
            "empty" => Ok(Some(String::new())),
            "broken" => Err(BrainError::other("locked")),
            _ => Ok(None),
        });
    });
    let profile =
        |id: &str| ModelProfile::new(Some(id.into()), "openai", "https://api.openai.com", "m", None, Some(id.into()));
    for id in ["kept", "missing", "empty", "broken"] {
        brain.add_profile(profile(id), None).unwrap();
    }
    brain.refresh_profile_keys();
    let keys: Vec<(String, bool)> = brain.slice().profiles.into_iter().map(|row| (row.id, row.has_key)).collect();
    assert_eq!(
        keys,
        [("kept".into(), true), ("missing".into(), false), ("empty".into(), false), ("broken".into(), false)]
    );
}

#[test]
fn a_saved_key_counts_and_a_removed_profile_leaves_no_state() {
    let brain = brain_with(ScriptedData::new(200, ""), |options| {
        options.read_credential = Arc::new(|_| Ok(None));
    });
    let profile = ModelProfile::new(Some("p".into()), "openai", "https://api.openai.com", "m", None, None);
    brain.add_profile(profile.clone(), Some("sk-new")).unwrap();
    assert!(brain.slice().profiles[0].has_key);
    brain.refresh_profile_keys();
    assert!(!brain.slice().profiles[0].has_key);
    brain.remove_profile(&profile).unwrap();
    assert!(brain.slice().profiles.is_empty());
}

#[tokio::test]
async fn list_models_fills_profile_models_from_the_service() {
    let data = ScriptedData::new(200, r#"{"data":[{"id":"zeta"},{"id":"alpha"},{"id":"alpha"}]}"#);
    let brain = brain_with(data.clone(), |_| {});
    brain.list_profile_models("custom", "https://models.example.invalid/v1", " sk-typed ").await;
    let state = brain.slice().profile_models;
    assert_eq!(state.models, ["alpha", "zeta"]);
    assert_eq!(state.error, None);
    assert!(!state.loading);
    assert_eq!((state.preset_id.as_str(), state.base_url.as_str()), ("custom", "https://models.example.invalid/v1"));
    let requests = data.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.host_str(), Some("models.example.invalid"));
    assert!(requests[0].url.path().ends_with("/models"), "{}", requests[0].url);
    assert_eq!(requests[0].header("Authorization"), Some("Bearer sk-typed"));
}

#[tokio::test]
async fn list_models_reports_a_failed_request_plainly() {
    let data = ScriptedData::new(401, r#"{"error":{"message":"bad key"}}"#);
    let brain = brain_with(data, |_| {});
    brain.list_profile_models("openai", "https://api.openai.com", "sk-wrong").await;
    let state = brain.slice().profile_models;
    assert!(state.models.is_empty());
    assert!(!state.loading);
    assert_eq!(state.error.as_deref(), Some("Couldn’t load the list. Type a brain ID instead."));
}

#[tokio::test]
async fn list_models_says_so_when_the_service_sends_no_list() {
    let brain = brain_with(ScriptedData::new(200, r#"{"data":[]}"#), |_| {});
    brain.list_profile_models("custom", "https://models.example.invalid/v1", "").await;
    let state = brain.slice().profile_models;
    assert!(state.models.is_empty());
    assert_eq!(state.error.as_deref(), Some("The service sent no list. Type a brain ID instead."));
}

#[tokio::test]
async fn list_models_never_sends_a_key_to_an_unsafe_endpoint() {
    let data = ScriptedData::new(200, r#"{"data":[{"id":"m"}]}"#);
    let brain = brain_with(data.clone(), |_| {});
    for address in ["http://models.example.invalid/v1", "not a url", "mailto:someone@example.com", ""] {
        brain.list_profile_models("custom", address, "sk-secret").await;
        let state = brain.slice().profile_models;
        assert!(state.models.is_empty(), "{address}");
        assert!(state.error.is_some(), "{address}");
    }
    assert!(data.requests.lock().unwrap().is_empty());
    brain.list_profile_models("custom", "http://127.0.0.1:11434/v1", "").await;
    assert_eq!(brain.slice().profile_models.models, ["m"]);
}

const REGISTRY: &str = r#"{"agents":[
  {"id":"node-agent","name":"Node Agent","version":"1.0.0","description":"Runs through npx.",
   "distribution":{"npx":{"package":"node-agent@1","args":["--acp"]}}},
  {"id":"py-agent","name":"Py Agent","version":"2.0.0","description":"Runs through uvx.",
   "distribution":{"uvx":{"package":"py-agent"}}},
  {"id":"sumless","name":"Sumless","version":"1.0.0","description":"No checksum.",
   "distribution":{"binary":{"darwin-aarch64":{"archive":"https://example.invalid/a.tar","cmd":"a"},
                             "linux-x86_64":{"archive":"https://example.invalid/a.tar","cmd":"a"},
                             "windows-x86_64":{"archive":"https://example.invalid/a.zip","cmd":"a.exe"},
                             "linux-aarch64":{"archive":"https://example.invalid/a.tar","cmd":"a"}}}}
]}"#;

#[tokio::test]
async fn the_registry_list_marks_what_this_machine_can_run() {
    let root = tempfile::tempdir().unwrap();
    executable(root.path(), if cfg!(windows) { "npx.exe" } else { "npx" });
    let paths = vec![root.path().to_string_lossy().into_owned()];
    let brain = brain_with(ScriptedData::new(200, REGISTRY), |options| options.acp_search_paths = paths);
    assert_eq!(brain.slice().acp_registry.entries, None);
    brain.load_acp_registry().await;
    let state = brain.slice().acp_registry;
    assert_eq!((state.loading, state.error.clone(), state.installing.clone()), (false, None, None));
    let rows = state.entries.expect("loaded");
    let availability = |id: &str| rows.iter().find(|row| row.id == id).map(|row| row.availability.clone());
    match availability("node-agent") {
        Some(AcpAvailabilityRow::Ready { agent }) => {
            assert_eq!(agent.id, "registry.node-agent");
            assert_eq!(agent.arguments, ["-y", "node-agent@1", "--acp"]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(availability("py-agent"), Some(AcpAvailabilityRow::Unavailable { reason: "Needs uv (uvx).".into() }));
    assert_eq!(
        availability("sumless"),
        Some(AcpAvailabilityRow::Unavailable {
            reason: "The registry gives no checksum, so Perry won’t download it.".into()
        })
    );
}

#[tokio::test]
async fn a_registry_that_cannot_be_loaded_says_so_and_can_be_tried_again() {
    let brain = brain_with(ScriptedData::new(503, ""), |_| {});
    brain.load_acp_registry().await;
    let state = brain.slice().acp_registry;
    assert_eq!(state.entries, None);
    assert!(!state.loading);
    assert_eq!(state.error.as_deref(), Some("Couldn’t load the list. Try again."));
}

#[tokio::test(flavor = "current_thread")]
async fn check_again_lists_every_coding_agent_with_its_status_and_commands() {
    use futures::FutureExt;
    use perry_contract::state::brain::RuntimeCommandRow;
    use perry_engine::brain::runtimes::{RuntimeAuthenticationCommand, RuntimeSetupRecord, RuntimeSetupSnapshot};
    use perry_runtimes::runtime_status::RuntimeAuthenticationStatus;
    let brain = brain_with(ScriptedData::new(200, ""), |_| {});
    let command = |arguments: &[&str]| {
        RuntimeAuthenticationCommand::new(
            "/opt/codex",
            arguments.iter().map(|&a| a.to_owned()).collect(),
            Default::default(),
        )
    };
    let snapshot = RuntimeSetupSnapshot {
        summary: "I found 1 of 2 coding agents.".into(),
        records: vec![
            RuntimeSetupRecord {
                id: "cli.codex".into(),
                name: "Codex".into(),
                status: "Installed, not signed in".into(),
                is_ready: false,
                authentication: Some(RuntimeAuthenticationStatus::Missing),
                sign_in_command: Some(command(&["login"])),
                sign_out_command: Some(command(&["logout"])),
                authenticates_in_app: true,
            },
            RuntimeSetupRecord {
                id: "direct".into(),
                name: "Direct".into(),
                status: "Ready".into(),
                is_ready: true,
                authentication: Some(RuntimeAuthenticationStatus::Configured),
                sign_in_command: None,
                sign_out_command: None,
                authenticates_in_app: false,
            },
        ],
        looked: true,
    };
    let (sign_in, sign_out) = (command(&["login"]).shell_text(), command(&["logout"]).shell_text());
    let mut catalog = brain.runtime_catalog(None, std::path::PathBuf::new());
    catalog.setup_loader = Some(Arc::new(move || {
        let snapshot = snapshot.clone();
        async move { Ok(snapshot) }.boxed()
    }));
    assert!(brain.slice().runtime_commands.is_empty());
    assert_eq!(brain.slice().runtime_summary, "");
    brain.refresh_setup_states(&catalog).await;
    assert_eq!(
        brain.slice().runtime_commands,
        [
            RuntimeCommandRow {
                name: "Codex".into(),
                status: "Installed, not signed in".into(),
                ready: false,
                sign_in_here: true,
                sign_in: Some(sign_in),
                sign_out: Some(sign_out),
            },
            RuntimeCommandRow {
                name: "Direct".into(),
                status: "Ready".into(),
                ready: true,
                sign_in_here: false,
                sign_in: None,
                sign_out: None,
            },
        ]
    );
    assert_eq!(brain.slice().runtime_summary, "I found 1 of 2 coding agents.");
}
