mod common;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use perry_core::task_id::TaskId;
use perry_runtimes::action_policy_table::{Capabilities, ExecutionPlanValidator, OperationKind, ResourceClaim};
use perry_runtimes::cli_runtime::{CliRuntime, ProcessProfile, process_environment};
use perry_runtimes::codex_runtime::CodexRuntime;
use perry_runtimes::direct_ai_provider::DirectAiProvider;
use perry_runtimes::execution_approval_grant::ExecutionApprovalGrant;
use perry_runtimes::execution_plan::{ExecutableAction, ExecutionPlan, canonical_json};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_status::RuntimeAuthenticationStatus;
use perry_runtimes::workspace_file_plan_fabricator::WorkspaceFilePlanFabricator;
use perry_runtimes::workspace_file_runtime::WorkspaceFileExecutionReceipt;
use perry_runtimes::{CancellationToken, RuntimeError};
use serde_json::{Value, json};
use uuid::Uuid;

/// Cases where Rust deliberately decides differently from the Swift code, with the reason.
const DIVERGENCES: [(&str, &str, &str); 1] = [(
    "decode",
    "grapheme-traversal-path",
    "Swift splits paths on grapheme clusters, so `../\u{301}x` has no `..` component and passes, \
     though the filesystem sees `..`; Rust splits on the `/` scalar and rejects it",
)];

const WORKSPACE: &str = "/nonexistent-perry/plan fixture/ws";

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/swift-golden").join(name)
}

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(golden(name)).unwrap()
}

fn value(name: &str) -> Value {
    serde_json::from_slice(&bytes(name)).unwrap()
}

/// The value as Swift's sorted-key encoder writes it, so `30` and `30.0` compare equal as they do in Swift.
fn swift_bytes(value: &Value) -> String {
    String::from_utf8(canonical_json(value)).unwrap()
}

fn diverges(kind: &str, name: &str) -> bool {
    DIVERGENCES.iter().any(|(k, n, _)| *k == kind && *n == name)
}

fn outcome(error: &RuntimeError) -> String {
    match error {
        RuntimeError::ExecutablePlan(error) => format!("plan:{error}"),
        RuntimeError::Approval(error) => format!("approval:{error}"),
        RuntimeError::Decoding(_) => "decoding".into(),
        other => format!("other:{other}"),
    }
}

fn names(prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(golden(""))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with(prefix) && name.ends_with(".json"))
        .collect();
    names.sort();
    names
}

#[test]
fn canonical_plans_and_digests_match_swift_byte_for_byte() {
    let digests = value("digests.json");
    let plans = names("plan-");
    assert_eq!(plans.len(), 23);
    for file in plans {
        let data = bytes(&file);
        let plan = ExecutionPlan::decode(&data).unwrap_or_else(|error| panic!("{file}: {error}"));
        assert_eq!(String::from_utf8(plan.canonical_data()).unwrap(), String::from_utf8(data).unwrap(), "{file}");
        let name = file.trim_start_matches("plan-").trim_end_matches(".json");
        if let Some(digest) = digests.get(name) {
            assert_eq!(plan.approval_digest(), digest.as_str().unwrap(), "{file}");
        }
    }
    assert_eq!(digests.as_object().unwrap().len(), 22);
}

#[test]
fn plan_decoding_accepts_and_rejects_what_swift_does() {
    let results = value("decode-results.json");
    let results = results.as_array().unwrap();
    assert_eq!(results.len(), 39);
    for case in results {
        let name = case["name"].as_str().unwrap();
        let expected = case["result"].as_str().unwrap();
        let actual = match ExecutionPlan::decode(&bytes(&format!("decode-{name}.json"))) {
            Ok(plan) => format!("ok:{}", String::from_utf8(plan.canonical_data()).unwrap()),
            Err(error) => outcome(&error),
        };
        if diverges("decode", name) {
            assert_ne!(actual, expected, "{name} no longer diverges");
            assert_eq!(actual, r#"plan:invalid("workspace path must be relative without traversal")"#, "{name}");
        } else {
            assert_eq!(actual, expected, "{name}");
        }
    }
}

#[test]
fn actions_grants_and_receipts_read_swift_json_and_write_the_same_values() {
    for file in names("action-") {
        let action = ExecutableAction::decode(&bytes(&file)).unwrap();
        assert_eq!(swift_bytes(&action.to_json()), swift_bytes(&value(&file)), "{file}");
    }
    for file in ["grant-action.json", "grant-plan.json", "grant-legacy-reencoded.json"] {
        let grant = ExecutionApprovalGrant::decode(&bytes(file)).unwrap();
        assert_eq!(swift_bytes(&grant.to_json()), swift_bytes(&value(file)), "{file}");
        assert_eq!(ExecutionApprovalGrant::decode(&grant.encode()).unwrap(), grant, "{file}");
    }
    let legacy = ExecutionApprovalGrant::decode(&bytes("grant-legacy.json")).unwrap();
    assert_eq!(swift_bytes(&legacy.to_json()), swift_bytes(&value("grant-legacy-reencoded.json")));
    let receipts = names("receipt-");
    assert_eq!(receipts.len(), 7);
    for file in receipts.iter().filter(|file| *file != "receipt-results.json") {
        let receipt = WorkspaceFileExecutionReceipt::decode(&bytes(file)).unwrap();
        assert_eq!(swift_bytes(&receipt.to_json().unwrap()), swift_bytes(&value(file)), "{file}");
    }
    for case in value("receipt-results.json").as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let expected = case["result"].as_str().unwrap();
        match WorkspaceFileExecutionReceipt::decode(case["input"].as_str().unwrap().as_bytes()) {
            Ok(receipt) => {
                let swift: Value = serde_json::from_str(expected.strip_prefix("ok:").expect(name)).unwrap();
                assert_eq!(swift_bytes(&receipt.to_json().unwrap()), swift_bytes(&swift), "{name}");
            }
            Err(error) => assert_eq!(outcome(&error), expected, "{name}"),
        }
    }
}

#[test]
fn file_urls_encode_and_decode_like_foundation() {
    let cases = value("file-urls.json");
    assert_eq!(cases.as_array().unwrap().len(), 28);
    for case in cases.as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let is_directory = case["isDirectory"].as_bool().unwrap();
        let url = FileUrl::from_path(input, is_directory);
        let label = format!("{input:?} directory={is_directory}");
        assert_eq!(url.absolute_string(), case["absoluteString"], "{label}");
        assert_eq!(url.path(), case["path"], "{label}");
        assert_eq!(url.standardized_path(), case["standardizedPath"], "{label}");
        assert_eq!(url.appending("a b/c", false).absolute_string(), case["appended"], "{label}");
        assert_eq!(url.appending("d", true).absolute_string(), case["appendedDirectory"], "{label}");
    }
    for case in value("parsed-urls.json").as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let parsed = FileUrl::parse(input);
        assert_eq!(parsed.is_some(), case["valid"].as_bool().unwrap(), "{input}");
        if let Some(url) = parsed {
            assert_eq!(url.absolute_string(), case["absoluteString"], "{input}");
            assert_eq!(url.path(), case["path"], "{input}");
            assert_eq!(url.is_file_url(), case["isFileURL"].as_bool().unwrap(), "{input}");
            assert_eq!(url.host().map_or(Value::Null, Value::String), case["host"], "{input}");
        }
    }
}

fn status(status: RuntimeAuthenticationStatus) -> Value {
    json!({"explanation": status.explanation(), "isUsable": status.is_usable()})
}

#[test]
fn login_status_and_codex_output_parse_like_swift() {
    let cli = value("auth-cli.json");
    assert_eq!(cli.as_array().unwrap().len(), 13);
    for case in cli.as_array().unwrap() {
        let stdout = case["stdout"].as_str().unwrap();
        let exit_code = case["exitCode"].as_i64().unwrap() as i32;
        assert_eq!(status(CliRuntime::authentication_status_from(stdout, exit_code)), case["status"], "{stdout:?}");
    }
    let codex = value("auth-codex.json");
    assert_eq!(codex.as_array().unwrap().len(), 16);
    for case in codex.as_array().unwrap() {
        let stderr = case["stderr"].as_str().unwrap();
        let exit_code = case["exitCode"].as_i64().unwrap() as i32;
        assert_eq!(status(CodexRuntime::authentication_status_from(stderr, exit_code)), case["status"], "{stderr:?}");
    }
    let messages = value("final-messages.json");
    assert_eq!(messages.as_array().unwrap().len(), 14);
    for case in messages.as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        assert_eq!(CodexRuntime::final_message(input).map_or(Value::Null, Value::String), case["output"], "{input:?}");
    }
}

#[test]
fn policy_table_and_publication_gate_decide_like_swift() {
    let policies = value("policies.json");
    for (name, expected) in policies.as_object().unwrap() {
        let plan = ExecutionPlan::decode(&bytes(&format!("plan-{name}.json"))).unwrap();
        let operation = &plan.actions()[0].operation;
        let policy = operation.policy();
        let mut claims: Vec<String> = policy
            .claims
            .iter()
            .map(|claim| match claim {
                ResourceClaim::Workspace(url) => format!("workspace:{}", url.absolute_string()),
                ResourceClaim::Application { bundle_id } => format!("application:{bundle_id}"),
                ResourceClaim::Integration { account_id } => format!("integration:{account_id}"),
            })
            .collect();
        claims.sort();
        let actual = json!({
            "kind": operation.kind().raw_value(),
            "trustTier": policy.trust_tier.raw_value(),
            "minimumApproval": policy.minimum_approval.raw_value(),
            "reversible": policy.reversible,
            "claims": claims,
        });
        assert_eq!(&actual, expected, "{name}");
    }

    let every = ExecutionPlan::decode(&bytes("plan-every-family.json")).unwrap();
    let plan = |names: &[&str]| {
        let chosen: Vec<ExecutableAction> =
            every.actions().iter().filter(|action| names.contains(&action.id.raw_value())).cloned().collect();
        let scopes = chosen.iter().flat_map(|action| action.operation.required_scopes()).collect::<Vec<_>>();
        ExecutionPlan::with_id(
            Uuid::parse_str("99999999-2222-4333-8444-555555555555").unwrap(),
            TaskId::new("validation"),
            "validate",
            chosen,
            scopes,
        )
        .unwrap()
    };
    let workspace = FileUrl::from_path(WORKSPACE, true);
    let surface = |kinds: &[OperationKind]| Capabilities::new(kinds.iter().copied());
    let mut slow_bound = surface(&[OperationKind::Integration]).with_integration_accounts(["acct"]);
    slow_bound.max_action_timeout = 30.9;
    let cases: Vec<(&str, ExecutionPlan, Capabilities)> = vec![
        ("write-ok", plan(&["create-file"]), surface(&[OperationKind::Transform]).with_workspace(workspace.clone())),
        (
            "write-other-workspace",
            plan(&["create-file"]),
            surface(&[OperationKind::Transform]).with_workspace(workspace.appending("other", false)),
        ),
        ("write-no-workspace", plan(&["create-file"]), surface(&[OperationKind::Transform])),
        ("click-unsupported", plan(&["click"]), surface(&[OperationKind::Transform]).with_workspace(workspace.clone())),
        ("click-ok", plan(&["click"]), surface(&[OperationKind::Computer])),
        (
            "slack-unconfigured",
            plan(&["slack"]),
            surface(&[OperationKind::Integration]).with_integration_accounts(["other"]),
        ),
        (
            "slack-ok",
            plan(&["slack"]),
            surface(&[OperationKind::Integration]).with_integration_accounts(["workspace-one:user-two"]),
        ),
        ("registered", plan(&["registered-command"]), surface(&OperationKind::ALL).with_workspace(workspace.clone())),
        (
            "slow-default-bound",
            plan(&["notion-create"]),
            surface(&[OperationKind::Integration]).with_integration_accounts(["acct"]),
        ),
        ("slow-fractional-bound", plan(&["notion-create"]), slow_bound),
        (
            "idempotent-reversible",
            plan(&["create-directory"]),
            surface(&[OperationKind::Transform]).with_workspace(workspace.clone()),
        ),
        ("ask-ok", plan(&["ask"]), surface(&[OperationKind::AskUser])),
    ];
    let expected = value("validations.json");
    assert_eq!(expected.as_array().unwrap().len(), cases.len());
    for ((name, plan, capabilities), swift) in cases.iter().zip(expected.as_array().unwrap()) {
        assert_eq!(swift["name"], *name);
        let actual = match ExecutionPlanValidator::validate(plan, capabilities) {
            Ok(()) => "ok".to_owned(),
            Err(error) => format!("plan:{error}"),
        };
        assert_eq!(actual, swift["result"].as_str().unwrap(), "{name}");
    }
}

#[tokio::test]
async fn fabricator_plans_the_same_goals_as_swift() {
    let workspace = FileUrl::from_path(WORKSPACE, true);
    let cases = value("fabricated.json");
    assert_eq!(cases.as_array().unwrap().len(), 22);
    for case in cases.as_array().unwrap() {
        let goal = case["goal"].as_str().unwrap();
        let result = WorkspaceFilePlanFabricator
            .workspace_execution_plan(goal, &workspace, TaskId::new("fabricated"), &CancellationToken::new())
            .await;
        match result {
            Ok(Some(plan)) => {
                let canonical: Value = serde_json::from_slice(&plan.canonical_data()).unwrap();
                let mut subset = json!({
                    "goal": canonical["goal"],
                    "taskID": canonical["taskID"],
                    "requestedScopes": canonical["requestedScopes"],
                    "actions": canonical["actions"],
                });
                let mut swift = case["plan"].clone();
                for plan in [&mut subset, &mut swift] {
                    for action in plan["actions"].as_array_mut().unwrap() {
                        let id = action["id"].take();
                        let id = id.as_str().unwrap();
                        assert_eq!(
                            Uuid::parse_str(id).unwrap().hyphenated().encode_upper(&mut Uuid::encode_buffer()),
                            id
                        );
                    }
                }
                assert_eq!(swift_bytes(&subset), swift_bytes(&swift), "{goal:?}");
            }
            Ok(None) => assert_eq!(case["plan"], Value::Null, "{goal:?}"),
            Err(RuntimeError::Plan(error)) => {
                assert_eq!(case["error"].as_str(), Some(format!("plan error: {}", error.message).as_str()), "{goal:?}")
            }
            Err(error) => assert_eq!(case["error"].as_str(), Some(outcome(&error).as_str()), "{goal:?}"),
        }
    }
}

#[test]
fn child_environment_keeps_the_same_allow_list() {
    let input: HashMap<String, String> = [
        ("HOME", "/Users/test"),
        ("USER", "test"),
        ("LOGNAME", "test"),
        ("TMPDIR", "/tmp/x"),
        ("LANG", "en_US.UTF-8"),
        ("LC_ALL", "C"),
        ("HTTP_PROXY", "http://proxy"),
        ("HTTPS_PROXY", "https://proxy"),
        ("NO_PROXY", "localhost"),
        ("SSL_CERT_FILE", "/c"),
        ("SSL_CERT_DIR", "/d"),
        ("PATH", "/opt/evil"),
        ("SHELL", "/bin/fish"),
        ("AWS_SECRET_ACCESS_KEY", "s"),
        ("OPENAI_API_KEY", "s"),
        ("CODEX_HOME", "/Users/test/.codex"),
        ("DISABLE_AUTOUPDATER", "0"),
        ("home", "lower"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    for (file, profile) in [
        ("environment-standard.json", ProcessProfile::Standard),
        ("environment-codex.json", ProcessProfile::Codex { runtime_home: PathBuf::from("/tmp/perry codex") }),
    ] {
        let mut swift: BTreeMap<String, String> = serde_json::from_value(value(file)).unwrap();
        let mut rust = process_environment(&input, &profile);
        let (rust_path, rust_shell) = (rust.remove("PATH"), rust.remove("SHELL"));
        assert_eq!(swift.remove("PATH").as_deref(), Some("/usr/bin:/bin:/usr/sbin:/sbin"));
        assert_eq!(swift.remove("SHELL").as_deref(), Some("/bin/zsh"));
        assert_eq!(rust, swift, "{file}");
        if cfg!(windows) {
            assert!(rust_path.unwrap().ends_with(r"\System32\WindowsPowerShell\v1.0"));
            assert_eq!(rust_shell, None);
        } else {
            assert_eq!(rust_path.as_deref(), Some("/usr/bin:/bin:/usr/sbin:/sbin"));
            assert_eq!(rust_shell.as_deref(), Some(if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" }));
        }
    }
}

#[test]
fn direct_providers_match_swift() {
    for case in value("official-hosts.json").as_array().unwrap() {
        let host = case["host"].as_str().unwrap();
        let provider = DirectAiProvider::from_official_host(host).map(|provider| provider.raw_value().to_owned());
        assert_eq!(provider.map_or(Value::Null, Value::String), case["provider"], "{host:?}");
    }
    let providers: Vec<Value> = DirectAiProvider::ALL
        .iter()
        .map(|provider| {
            json!({
                "raw": provider.raw_value(),
                "runtimeID": provider.runtime_id(),
                "displayName": provider.display_name(),
                "defaultBaseURL": provider.default_base_url(),
            })
        })
        .collect();
    assert_eq!(Value::Array(providers), value("providers.json"));
}

#[tokio::test]
async fn rust_workspace_path_errors_match_swift() {
    use perry_core::action_policy::{ActionId, ApprovalScope};
    use perry_runtimes::execution_approval_grant::GrantScope;
    use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
    use perry_runtimes::execution_plan::{ExecutionScope, FileTransform, Operation, Postcondition};
    use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;

    let workspace = common::TempDirectory::new("perry-golden-workspace-");
    let outside = common::TempDirectory::new("perry-golden-outside-");
    std::fs::write(workspace.join("file.txt"), "file").unwrap();
    common::symlink_directory(&workspace.join("link"), &outside.path);
    let swift = value("workspace-errors.json");
    let cases = [
        ("file-parent", FileTransform::CreateUtf8File { path: "file.txt/child.txt".into(), contents: "x".into() }),
        ("link-parent", FileTransform::CreateUtf8File { path: "link/child.txt".into(), contents: "x".into() }),
        ("missing-parent", FileTransform::CreateUtf8File { path: "missing/child.txt".into(), contents: "x".into() }),
        ("file-parent-directory", FileTransform::CreateDirectory { path: "file.txt/child".into() }),
        ("link-parent-directory", FileTransform::CreateDirectory { path: "link/child".into() }),
    ];
    assert_eq!(swift.as_object().unwrap().len(), cases.len() + 2);
    for (name, command) in cases {
        let postcondition = match command {
            FileTransform::CreateDirectory { .. } => Postcondition::DirectoryExists,
            _ => Postcondition::FileContents("x".into()),
        };
        let action = ExecutableAction::new(
            "act",
            "Workspace error",
            ApprovalScope::Action,
            Operation::Transform { workspace: workspace.url(), command },
            postcondition,
        )
        .unwrap();
        let plan = ExecutionPlan::new(
            TaskId::new(format!("workspace-error-{name}")),
            "Workspace error",
            vec![action],
            [ExecutionScope::WorkspaceWrite],
        )
        .unwrap();
        let registry = ExecutionApprovalRegistry::new();
        let grant = registry.issue(&plan, GrantScope::Action(ActionId::new("act"))).unwrap();
        let result = WorkspaceFileRuntime::new(&workspace.url())
            .execute_with_registry(&plan, &ActionId::new("act"), grant.id, &registry, &CancellationToken::new())
            .await;
        let ours = result.map_or_else(|error| outcome(&error), |_| "ok".into());
        assert_eq!(Some(ours.as_str()), swift[name].as_str(), "{name}");
    }
    assert!(std::fs::read_dir(&outside.path).unwrap().next().is_none());

    let linked = outside.join("linked-workspace");
    common::symlink_directory(&linked, &workspace.path);
    for (name, plan_workspace, runtime_base) in
        [("linked-runtime", workspace.path.clone(), linked.clone()), ("linked-plan", linked.clone(), linked.clone())]
    {
        let action = ExecutableAction::new(
            "act",
            "Workspace error",
            ApprovalScope::Action,
            Operation::Transform {
                workspace: common::directory_url(&plan_workspace),
                command: FileTransform::CreateUtf8File { path: format!("{name}.txt"), contents: "x".into() },
            },
            Postcondition::FileContents("x".into()),
        )
        .unwrap();
        let plan = ExecutionPlan::new(
            TaskId::new(format!("workspace-error-{name}")),
            "Workspace error",
            vec![action],
            [ExecutionScope::WorkspaceWrite],
        )
        .unwrap();
        let registry = ExecutionApprovalRegistry::new();
        let grant = registry.issue(&plan, GrantScope::Action(ActionId::new("act"))).unwrap();
        let result = WorkspaceFileRuntime::new(&common::directory_url(&runtime_base))
            .execute_with_registry(&plan, &ActionId::new("act"), grant.id, &registry, &CancellationToken::new())
            .await;
        let ours = result.map_or_else(
            |error| outcome(&error),
            |_| if workspace.join(&format!("{name}.txt")).exists() { "ok" } else { "ok-missing" }.into(),
        );
        assert_eq!(Some(ours.as_str()), swift[name].as_str(), "{name}");
    }
}
