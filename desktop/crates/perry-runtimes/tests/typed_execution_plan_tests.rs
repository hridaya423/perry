use std::collections::BTreeSet;

use perry_core::action_policy::{ActionId, ApprovalScope, IdempotencyPolicy};
use perry_core::task_id::TaskId;
use perry_core::trust_guard::TrustTier;
use perry_runtimes::action_policy_table::{Capabilities, ExecutionPlanValidator, OperationKind, ResourceClaim};
use perry_runtimes::execution_plan::{
    ComputerCommand, Direction, ExecutableAction, ExecutableIdentity, ExecutionPlan, ExecutionScope, FileTransform,
    IntegrationCommand, KeyModifier, Operation, Postcondition, SandboxConfinement, SandboxedCommand, ScrollUnit,
    Selector, WindowIdentity, canonical_json, is_safe_trash_entry_name,
};
use perry_runtimes::file_url::FileUrl;
use serde_json::{Value, json};
use uuid::Uuid;

fn workspace() -> FileUrl {
    FileUrl::from_path("/private/tmp/perry-plan-fixture", true)
}

fn identity(path: &str, version: &str, digit: char) -> ExecutableIdentity {
    ExecutableIdentity::new(FileUrl::from_path(path, false), version, digit.to_string().repeat(64))
}

fn action(
    id: &str,
    summary: &str,
    approval: ApprovalScope,
    operation: Operation,
    postcondition: Postcondition,
) -> ExecutableAction {
    ExecutableAction::new(id, summary, approval, operation, postcondition).unwrap()
}

fn required_scopes(actions: &[ExecutableAction]) -> BTreeSet<ExecutionScope> {
    actions.iter().flat_map(|action| action.operation.required_scopes()).collect()
}

fn decode_plan(value: &Value) -> Result<ExecutionPlan, perry_runtimes::RuntimeError> {
    ExecutionPlan::decode(&serde_json::to_vec(value).unwrap())
}

#[test]
fn test_every_action_family_round_trips_with_executable_parameters() {
    let text = "  e\u{301}\r\n\t🍐\n  ";
    let window = WindowIdentity::new("com.apple.TextEdit", 123, 456, 7);
    let operations: Vec<(Operation, Postcondition)> = vec![
        (
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: text.into() },
            },
            Postcondition::FileContents(text.into()),
        ),
        (
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::CreateDirectory { path: "reports".into() },
            },
            Postcondition::DirectoryExists,
        ),
        (
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::Rename { path: "old.txt".into(), destination: "new.txt".into() },
            },
            Postcondition::RenamedItem { device: 1, inode: 42 },
        ),
        (
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::MoveToTrash { path: "discard.txt".into() },
            },
            Postcondition::TrashedItem { device: 1, inode: 43 },
        ),
        (
            Operation::Computer {
                window,
                command: ComputerCommand::TypeText {
                    text: text.into(),
                    target: Selector::AccessibilityId("editor".into()),
                },
            },
            Postcondition::ElementValue(text.into()),
        ),
        (
            Operation::Integration {
                account_id: "workspace-one:user-two".into(),
                command: IntegrationCommand::SlackSendMessage { channel_id: "C123".into(), text: text.into() },
            },
            Postcondition::IntegrationResource { identifier: "message-123".into(), expected_text: text.into() },
        ),
        (
            Operation::Shell {
                workspace: workspace(),
                executable: identity("/opt/perry/codex", "fixture-1", 'a'),
                confinement: SandboxConfinement::WorkspaceReadWrite,
                command: SandboxedCommand::CodingTask {
                    runtime_id: "codex".into(),
                    prompt: format!("Write exactly: {text}"),
                },
            },
            Postcondition::WorkspaceFileContents { path: "generated.txt".into(), contents: text.into() },
        ),
        (
            Operation::AskUser { prompt: "Which report?".into(), choices: vec!["Monthly".into(), "Annual".into()] },
            Postcondition::Answered,
        ),
    ];
    let actions: Vec<ExecutableAction> = operations
        .into_iter()
        .enumerate()
        .map(|(index, (operation, postcondition))| {
            action(
                &format!("action-{index}"),
                &format!("Fixture {index}"),
                ApprovalScope::Action,
                operation,
                postcondition,
            )
        })
        .collect();
    let scopes = required_scopes(&actions);
    let plan =
        ExecutionPlan::new(TaskId::new("original-task"), "Preserve every executable field", actions, scopes).unwrap();
    let encoded = plan.canonical_data();
    let decoded = ExecutionPlan::decode(&encoded).unwrap();

    assert_eq!(decoded.plan_id(), plan.plan_id());
    assert_eq!(
        decoded.actions().iter().map(|action| &action.id).collect::<Vec<_>>(),
        plan.actions().iter().map(|action| &action.id).collect::<Vec<_>>()
    );
    assert_eq!(decoded.canonical_data(), encoded);
    assert_eq!(decoded.approval_digest(), plan.approval_digest());
    let Operation::Transform { command: FileTransform::CreateUtf8File { path, contents }, .. } =
        &decoded.actions()[0].operation
    else {
        panic!("File action changed family");
    };
    assert_eq!(path, "report.txt");
    assert_eq!(contents.as_bytes(), text.as_bytes());
}

#[test]
fn test_approval_digest_changes_for_byte_distinct_contents_and_target_identity() {
    let identifier = Uuid::new_v4();
    let plan = |text: &str, workspace: FileUrl| {
        let action = action(
            "write",
            "Write",
            ApprovalScope::Action,
            Operation::Transform {
                workspace,
                command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: text.into() },
            },
            Postcondition::FileContents(text.into()),
        );
        ExecutionPlan::with_id(identifier, TaskId::new("task"), "Write", vec![action], [ExecutionScope::WorkspaceWrite])
            .unwrap()
    };
    let composed = plan("é", workspace());
    let decomposed = plan("e\u{301}", workspace());
    let retargeted = plan("é", workspace().appending("other", false));

    assert_ne!(composed.approval_digest(), decomposed.approval_digest());
    assert_ne!(composed.approval_digest(), retargeted.approval_digest());
}

fn question_plan() -> ExecutionPlan {
    let action = action(
        "question",
        "Ask",
        ApprovalScope::Action,
        Operation::AskUser { prompt: "Continue?".into(), choices: vec![] },
        Postcondition::Answered,
    );
    ExecutionPlan::new(TaskId::new("task"), "Ask", vec![action], []).unwrap()
}

#[test]
fn test_malformed_plan_and_operation_are_rejected_by_decoder() {
    let original: Value = serde_json::from_slice(&question_plan().canonical_data()).unwrap();
    let changes: [fn(&mut Value); 5] = [
        |value| value["schemaVersion"] = json!(99),
        |value| value["taskID"] = json!(""),
        |value| value["requestedScopes"] = json!(["unknown"]),
        |value| value["actions"] = json!([]),
        |value| value["actions"][0]["operation"] = json!({"delegateAutonomously": {"prompt": "anything"}}),
    ];
    for change in changes {
        let mut value = original.clone();
        change(&mut value);
        assert!(decode_plan(&value).is_err(), "{value}");
    }
}

#[test]
fn test_file_action_rejects_traversal_wrong_postcondition_and_missing_approval() {
    for path in ["../secret", "/outside", "folder/../secret", "folder//file", ""] {
        assert!(
            ExecutableAction::new(
                "write",
                "Write",
                ApprovalScope::Action,
                Operation::Transform {
                    workspace: workspace(),
                    command: FileTransform::CreateUtf8File { path: path.into(), contents: "value".into() },
                },
                Postcondition::FileContents("value".into()),
            )
            .is_err(),
            "{path}"
        );
    }
    assert!(
        ExecutableAction::new(
            "write",
            "Write",
            ApprovalScope::None,
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::CreateDirectory { path: "folder".into() }
            },
            Postcondition::DirectoryExists,
        )
        .is_err()
    );
    assert!(
        ExecutableAction::new(
            "write",
            "Write",
            ApprovalScope::Action,
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::CreateUtf8File { path: "file".into(), contents: "é".into() },
            },
            Postcondition::FileContents("e\u{301}".into()),
        )
        .is_err()
    );
}

#[test]
fn test_read_write_shell_cannot_omit_workspace_write_scope() {
    let action = action(
        "shell",
        "Generate report",
        ApprovalScope::Action,
        Operation::Shell {
            workspace: workspace(),
            executable: identity("/opt/perry/codex", "fixture", 'a'),
            confinement: SandboxConfinement::WorkspaceReadWrite,
            command: SandboxedCommand::CodingTask { runtime_id: "codex".into(), prompt: "Generate report".into() },
        },
        Postcondition::WorkspaceFileContents { path: "report.txt".into(), contents: "report".into() },
    );
    assert!(
        ExecutionPlan::new(
            TaskId::new("task"),
            "Generate report",
            vec![action.clone()],
            [ExecutionScope::SandboxedExecution]
        )
        .is_err()
    );
    let plan = ExecutionPlan::new(
        TaskId::new("task"),
        "Generate report",
        vec![action],
        [ExecutionScope::SandboxedExecution, ExecutionScope::WorkspaceWrite],
    )
    .unwrap();
    assert_eq!(
        plan.requested_scopes(),
        &BTreeSet::from([ExecutionScope::SandboxedExecution, ExecutionScope::WorkspaceWrite])
    );
}

#[test]
fn test_keyboard_and_window_level_commands_keep_their_target_semantics() {
    let commands = vec![
        ComputerCommand::Hotkey {
            key: "s".into(),
            modifiers: vec![KeyModifier::Command, KeyModifier::Shift],
            target: None,
        },
        ComputerCommand::PressKey { key: "return".into(), modifiers: vec![], target: None },
        ComputerCommand::PressKey {
            key: "tab".into(),
            modifiers: vec![KeyModifier::Shift],
            target: Some(Selector::AccessibilityId("editor".into())),
        },
        ComputerCommand::Scroll { direction: Direction::Down, amount: 3, unit: ScrollUnit::Page, target: None },
    ];
    let window = WindowIdentity::new("com.apple.TextEdit", 12, 34, 56);
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/swift-golden/round-trip-encodings.json");
    let golden: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let swift = golden["keyboardActions"].as_array().unwrap();
    assert_eq!(swift.len(), commands.len());
    for (command, swift_action) in commands.into_iter().zip(swift) {
        let action = action(
            "keyboard",
            "Operate exact window",
            ApprovalScope::Action,
            Operation::Computer { window: window.clone(), command: command.clone() },
            Postcondition::VisualChange { baseline_sha256: "a".repeat(64) },
        );
        let swift_data = swift_action.as_str().unwrap().as_bytes();
        assert_eq!(
            canonical_json(&action.to_json()),
            canonical_json(&serde_json::from_slice(swift_data).unwrap()),
            "{command:?}"
        );
        assert_eq!(ExecutableAction::decode(swift_data).unwrap(), action);
        let decoded = ExecutableAction::decode(&serde_json::to_vec(&action.to_json()).unwrap()).unwrap();
        let Operation::Computer { window: decoded_window, command: decoded_command } = decoded.operation else {
            panic!("Computer operation changed family");
        };
        assert_eq!(decoded_window, window);
        assert_eq!(decoded_command, command);
    }
}

#[test]
fn test_remaining_command_variants_round_trip_through_plan_decoder() {
    let window = WindowIdentity::new("com.apple.TextEdit", 12, 34, 56);
    let point = Selector::WindowPixels { x: 12.5, y: 27.25 };
    let computer_commands = vec![
        ComputerCommand::Click(point.clone()),
        ComputerCommand::RightClick(point.clone()),
        ComputerCommand::DoubleClick(Selector::AccessibilityId("document".into())),
        ComputerCommand::Drag {
            from: point,
            to: Selector::WindowPixels { x: 110.0, y: 220.0 },
            duration_milliseconds: 250,
            steps: 12,
        },
    ];
    let integration_commands = vec![
        IntegrationCommand::NotionCreatePage { parent_id: "parent".into(), title: "e\u{301}".into() },
        IntegrationCommand::NotionUpdatePage { page_id: "page".into(), title: "Updated".into() },
        IntegrationCommand::NotionAppendBlock { block_id: "block".into(), text: "line one\nline two".into() },
        IntegrationCommand::LinearUpdateIssue { issue_id: "issue".into(), title: "Updated".into() },
    ];
    let mut actions: Vec<ExecutableAction> = computer_commands
        .into_iter()
        .enumerate()
        .map(|(index, command)| {
            action(
                &format!("computer-{index}"),
                "Computer action",
                ApprovalScope::Action,
                Operation::Computer { window: window.clone(), command },
                Postcondition::VisualChange { baseline_sha256: "b".repeat(64) },
            )
        })
        .collect();
    actions.extend(integration_commands.into_iter().enumerate().map(|(index, command)| {
        action(
            &format!("integration-{index}"),
            "Integration action",
            ApprovalScope::Action,
            Operation::Integration { account_id: "account".into(), command },
            Postcondition::IntegrationResource { identifier: "resource".into(), expected_text: "Expected".into() },
        )
    }));
    actions.push(action(
        "registered-command",
        "Inspect workspace",
        ApprovalScope::Action,
        Operation::Shell {
            workspace: workspace(),
            executable: identity("/opt/perry/tool", "1", 'c'),
            confinement: SandboxConfinement::WorkspaceReadOnly,
            command: SandboxedCommand::RegisteredCommand {
                arguments: vec!["--inspect".into(), "a file.txt".into(), "".into()],
            },
        },
        Postcondition::WorkspaceFileContents { path: "report.txt".into(), contents: "Exact\r\n".into() },
    ));
    let plan = ExecutionPlan::new(
        TaskId::new("all-command-variants"),
        "Preserve command parameters",
        actions,
        [ExecutionScope::ComputerControl, ExecutionScope::IntegrationWrite, ExecutionScope::SandboxedExecution],
    )
    .unwrap();
    let encoded = plan.canonical_data();
    let restored = ExecutionPlan::decode(&encoded).unwrap();
    assert_eq!(restored.actions().len(), 9);
    assert_eq!(restored.canonical_data(), encoded);
}

#[test]
fn test_unknown_plan_and_action_fields_are_rejected() {
    let mut fields: Value = serde_json::from_slice(&question_plan().canonical_data()).unwrap();
    fields["unrecognizedEffect"] = json!("run a shell command");
    assert!(decode_plan(&fields).is_err());
    fields.as_object_mut().unwrap().remove("unrecognizedEffect");
    fields["actions"][0]["unrecognizedEffect"] = json!("run a shell command");
    assert!(decode_plan(&fields).is_err());
    fields["actions"][0].as_object_mut().unwrap().remove("unrecognizedEffect");
    fields["actions"][0]["operation"] =
        json!({"askUser": {"prompt": "Continue?", "choices": [], "shell": "unexpected"}});
    assert!(decode_plan(&fields).is_err());
    fields["actions"][0]["operation"] = json!({"askUser": {"prompt": "Continue?", "choices": []}});
    fields["actions"][0]["postcondition"] = json!({"answered": {"unrecognizedEvidence": true}});
    assert!(decode_plan(&fields).is_err());
}

#[test]
fn test_policy_floors_reject_weak_approval_on_risky_operations() {
    let risky_operations = vec![
        (
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::MoveToTrash { path: "old.txt".into() },
            },
            Postcondition::TrashedItem { device: 1, inode: 2 },
        ),
        (
            Operation::Integration {
                account_id: "account".into(),
                command: IntegrationCommand::SlackSendMessage { channel_id: "C1".into(), text: "hi".into() },
            },
            Postcondition::IntegrationResource { identifier: "r".into(), expected_text: "hi".into() },
        ),
    ];
    for (operation, postcondition) in risky_operations {
        let kind = operation.kind().raw_value();
        assert!(
            ExecutableAction::new("risky", "Risky", ApprovalScope::Plan, operation, postcondition).is_err(),
            "{kind} accepted plan-scoped approval below its floor"
        );
    }
    for scope in [ApprovalScope::None, ApprovalScope::Plan] {
        assert!(
            ExecutableAction::new(
                "question",
                "Ask",
                scope,
                Operation::AskUser { prompt: "Continue?".into(), choices: vec!["a".into()] },
                Postcondition::Answered,
            )
            .is_err()
        );
    }
    let window = WindowIdentity::new("com.apple.TextEdit", 1, 2, 3);
    let reversible_operations = vec![
        (
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::CreateUtf8File { path: "a.txt".into(), contents: "x".into() },
            },
            Postcondition::FileContents("x".into()),
        ),
        (
            Operation::Computer { window, command: ComputerCommand::Click(Selector::WindowPixels { x: 1.0, y: 1.0 }) },
            Postcondition::VisualChange { baseline_sha256: "a".repeat(64) },
        ),
    ];
    for (operation, postcondition) in reversible_operations {
        for scope in [ApprovalScope::Plan, ApprovalScope::Action] {
            let result = ExecutableAction::new("ok", "OK", scope, operation.clone(), postcondition.clone());
            assert!(result.is_ok(), "{} rejected {scope:?} approval", operation.kind().raw_value());
        }
    }
}

#[test]
fn test_policy_table_derives_tier_reversibility_and_claims_from_one_table() {
    let window = WindowIdentity::new("Com.Example.Editor", 1, 2, 3);
    let cases: Vec<(Operation, TrustTier, ApprovalScope, bool, BTreeSet<ResourceClaim>)> = vec![
        (
            Operation::Computer { window, command: ComputerCommand::Click(Selector::WindowPixels { x: 0.0, y: 0.0 }) },
            TrustTier::Yellow,
            ApprovalScope::Plan,
            false,
            BTreeSet::from([ResourceClaim::Application { bundle_id: "com.example.editor".into() }]),
        ),
        (
            Operation::Integration {
                account_id: "acct".into(),
                command: IntegrationCommand::LinearUpdateIssue { issue_id: "i".into(), title: "t".into() },
            },
            TrustTier::Orange,
            ApprovalScope::Action,
            false,
            BTreeSet::from([ResourceClaim::Integration { account_id: "acct".into() }]),
        ),
        (
            Operation::Shell {
                workspace: workspace(),
                executable: identity("/opt/x", "1", 'a'),
                confinement: SandboxConfinement::WorkspaceReadWrite,
                command: SandboxedCommand::CodingTask { runtime_id: "r".into(), prompt: "p".into() },
            },
            TrustTier::Yellow,
            ApprovalScope::Plan,
            false,
            BTreeSet::from([ResourceClaim::Workspace(workspace())]),
        ),
        (
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::Rename { path: "a".into(), destination: "b".into() },
            },
            TrustTier::Yellow,
            ApprovalScope::Plan,
            true,
            BTreeSet::from([ResourceClaim::Workspace(workspace())]),
        ),
        (
            Operation::Transform { workspace: workspace(), command: FileTransform::MoveToTrash { path: "a".into() } },
            TrustTier::Orange,
            ApprovalScope::Action,
            false,
            BTreeSet::from([ResourceClaim::Workspace(workspace())]),
        ),
        (
            Operation::AskUser { prompt: "p".into(), choices: vec!["a".into()] },
            TrustTier::Green,
            ApprovalScope::Action,
            true,
            BTreeSet::new(),
        ),
    ];
    for (operation, tier, floor, reversible, claims) in cases {
        let kind = operation.kind().raw_value();
        let policy = operation.policy();
        assert_eq!(policy.trust_tier, tier, "{kind}");
        assert_eq!(policy.minimum_approval, floor, "{kind}");
        assert_eq!(policy.reversible, reversible, "{kind}");
        assert_eq!(policy.claims, claims, "{kind}");
    }
}

#[test]
fn test_publication_gate_rejects_actions_the_surface_cannot_honor() {
    let window = WindowIdentity::new("com.example.Editor", 1, 2, 3);
    let make_action = |id: &str, timeout: f64, operation: Operation, postcondition: Postcondition| {
        ExecutableAction::create(
            ActionId::new(id),
            id.into(),
            timeout,
            ApprovalScope::Action,
            IdempotencyPolicy::NonIdempotent,
            operation,
            postcondition,
        )
        .unwrap()
    };
    let write = make_action(
        "write",
        30.0,
        Operation::Transform {
            workspace: workspace(),
            command: FileTransform::CreateUtf8File { path: "a.txt".into(), contents: "x".into() },
        },
        Postcondition::FileContents("x".into()),
    );
    let click = make_action(
        "click",
        30.0,
        Operation::Computer { window, command: ComputerCommand::Click(Selector::WindowPixels { x: 1.0, y: 1.0 }) },
        Postcondition::VisualChange { baseline_sha256: "a".repeat(64) },
    );
    let slack_operation = Operation::Integration {
        account_id: "workspace-one:user-two".into(),
        command: IntegrationCommand::SlackSendMessage { channel_id: "C1".into(), text: "hi".into() },
    };
    let slack_postcondition = Postcondition::IntegrationResource { identifier: "m".into(), expected_text: "hi".into() };
    let slack = make_action("slack", 30.0, slack_operation.clone(), slack_postcondition.clone());
    let registered = make_action(
        "registered",
        30.0,
        Operation::Shell {
            workspace: workspace(),
            executable: identity("/opt/x", "1", 'a'),
            confinement: SandboxConfinement::WorkspaceReadOnly,
            command: SandboxedCommand::RegisteredCommand { arguments: vec!["--inspect".into()] },
        },
        Postcondition::WorkspaceFileContents { path: "out.txt".into(), contents: "o".into() },
    );
    let slow = make_action(
        "slow",
        3600.0,
        Operation::Transform { workspace: workspace(), command: FileTransform::CreateDirectory { path: "d".into() } },
        Postcondition::DirectoryExists,
    );
    let plan = |actions: Vec<ExecutableAction>| {
        let scopes = required_scopes(&actions);
        ExecutionPlan::new(TaskId::new("task"), "goal", actions, scopes).unwrap()
    };
    let workspace_surface = Capabilities::new([OperationKind::Transform]).with_workspace(workspace());
    let integration_surface =
        |account: &str| Capabilities::new([OperationKind::Integration]).with_integration_accounts([account.to_owned()]);
    assert!(ExecutionPlanValidator::validate(&plan(vec![write.clone()]), &workspace_surface).is_ok());
    assert!(
        ExecutionPlanValidator::validate(&plan(vec![click]), &workspace_surface).is_err(),
        "unsupported operation passed"
    );
    assert!(
        ExecutionPlanValidator::validate(
            &plan(vec![write]),
            &Capabilities::new([OperationKind::Transform]).with_workspace(workspace().appending("other", false))
        )
        .is_err(),
        "foreign workspace claim passed"
    );
    assert!(
        ExecutionPlanValidator::validate(&plan(vec![slack.clone()]), &integration_surface("other-account")).is_err(),
        "unconfigured integration account passed"
    );
    assert!(
        ExecutionPlanValidator::validate(&plan(vec![slack]), &integration_surface("workspace-one:user-two")).is_ok()
    );
    assert!(
        ExecutionPlanValidator::validate(
            &plan(vec![registered]),
            &Capabilities::new(OperationKind::ALL).with_workspace(workspace())
        )
        .is_err(),
        "registered command reached publication"
    );
    assert!(
        ExecutionPlanValidator::validate(&plan(vec![slow]), &workspace_surface).is_err(),
        "timeout above the surface bound passed"
    );

    let idempotent_trash = ExecutableAction::create(
        ActionId::new("trash"),
        "trash".into(),
        30.0,
        ApprovalScope::Action,
        IdempotencyPolicy::Idempotent,
        Operation::Transform { workspace: workspace(), command: FileTransform::MoveToTrash { path: "old.txt".into() } },
        Postcondition::TrashedItem { device: 1, inode: 2 },
    )
    .unwrap();
    assert!(
        ExecutionPlanValidator::validate(&plan(vec![idempotent_trash]), &workspace_surface).is_err(),
        "a non-reversible action declared repeat-safe passed"
    );
    let keyed_slack = ExecutableAction::create(
        ActionId::new("keyed-slack"),
        "keyed-slack".into(),
        30.0,
        ApprovalScope::Action,
        IdempotencyPolicy::Keyed("send-1".into()),
        slack_operation,
        slack_postcondition,
    )
    .unwrap();
    assert!(
        ExecutionPlanValidator::validate(&plan(vec![keyed_slack]), &integration_surface("workspace-one:user-two"))
            .is_ok(),
        "keyed dedupe on a non-reversible action was rejected"
    );
}

#[test]
fn test_restore_rejects_trash_entry_names_that_leave_the_trash() {
    for unsafe_name in ["", ".", "..", "/etc", "a/b", "a\\b", "a\0b"] {
        assert!(!is_safe_trash_entry_name(unsafe_name), "{unsafe_name:?}");
        let restore = ExecutableAction::new(
            "restore",
            "Restore",
            ApprovalScope::Action,
            Operation::Transform {
                workspace: workspace(),
                command: FileTransform::RestoreFromTrash {
                    entry_name: unsafe_name.into(),
                    destination: "back.txt".into(),
                },
            },
            Postcondition::RenamedItem { device: 1, inode: 2 },
        );
        assert!(restore.is_err(), "{unsafe_name:?}");
    }
    for safe_name in ["report.txt", "...", "..report", "report 2.txt"] {
        assert!(is_safe_trash_entry_name(safe_name), "{safe_name:?}");
    }
}
