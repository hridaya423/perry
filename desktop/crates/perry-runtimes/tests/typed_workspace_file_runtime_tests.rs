mod common;

use std::path::{Path, PathBuf};

use common::*;
use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_runtimes::agent_runtime::{ActionExecutionEvidence, ActionExecutionResult, ExecutableActionExecutor};
use perry_runtimes::errors::ExecutionApprovalError;
use perry_runtimes::execution_approval_grant::{ApprovedExecutableAction, ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::runtime_types::{ScreenContext, TypedActionVerifier, VerificationStatus};
use perry_runtimes::workspace_file_runtime::{
    WorkspaceFileExecutionEffect, WorkspaceFileExecutionReceipt, WorkspaceFileRuntime, WorkspaceFileVerifier,
};
use perry_runtimes::{CancellationToken, RuntimeError};
use uuid::Uuid;

fn workspace_directory() -> TempDirectory {
    TempDirectory::new("perry-typed-workspace-runtime-")
}

fn id(value: &str) -> ActionId {
    ActionId::new(value)
}

fn transform_plan(task: String, goal: &str, action: ExecutableAction) -> ExecutionPlan {
    ExecutionPlan::new(TaskId::new(task), goal, vec![action], [ExecutionScope::WorkspaceWrite]).unwrap()
}

fn make_plan(workspace: &Path, path: &str, contents: &str) -> ExecutionPlan {
    let action = ExecutableAction::new(
        "write",
        "Create a UTF-8 file",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory_url(workspace),
            command: FileTransform::CreateUtf8File { path: path.into(), contents: contents.into() },
        },
        Postcondition::FileContents(contents.into()),
    )
    .unwrap();
    transform_plan("task".into(), "Create a UTF-8 file", action)
}

fn make_rename_plan(workspace: &Path, source: &str, destination: &str, device: u64, inode: u64) -> ExecutionPlan {
    let action = ExecutableAction::new(
        "rename",
        "Rename a workspace item",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory_url(workspace),
            command: FileTransform::Rename { path: source.into(), destination: destination.into() },
        },
        Postcondition::RenamedItem { device, inode },
    )
    .unwrap();
    transform_plan(format!("rename-task-{}", Uuid::new_v4().hyphenated()), "Rename a workspace item", action)
}

fn make_trash_plan(workspace: &Path, path: &str, device: u64, inode: u64) -> ExecutionPlan {
    let action = ExecutableAction::new(
        "trash",
        "Move a workspace item to Trash",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory_url(workspace),
            command: FileTransform::MoveToTrash { path: path.into() },
        },
        Postcondition::TrashedItem { device, inode },
    )
    .unwrap();
    transform_plan(format!("trash-task-{}", Uuid::new_v4().hyphenated()), "Move a workspace item to Trash", action)
}

fn runtime(workspace: &Path) -> WorkspaceFileRuntime {
    WorkspaceFileRuntime::new(&directory_url(workspace))
}

fn runtime_with_trash(workspace: &Path, trash: &Path) -> WorkspaceFileRuntime {
    WorkspaceFileRuntime::with_trash(&directory_url(workspace), &directory_url(trash))
}

async fn execute(
    runtime: &WorkspaceFileRuntime,
    plan: &ExecutionPlan,
    action: &str,
    grant: Uuid,
    registry: &ExecutionApprovalRegistry,
) -> Result<WorkspaceFileExecutionReceipt, RuntimeError> {
    runtime.execute_with_registry(plan, &id(action), grant, registry, &CancellationToken::new()).await
}

fn expect_execution_error<T: std::fmt::Debug>(result: Result<T, RuntimeError>, failure: &str) {
    match result {
        Err(RuntimeError::Execution(_)) => {}
        other => panic!("{failure}: {other:?}"),
    }
}

async fn verify(
    verifier: &WorkspaceFileVerifier,
    approved: &ApprovedExecutableAction,
    result: &ActionExecutionResult,
) -> VerificationStatus {
    verifier.verify(approved, result, &ScreenContext::empty(), CancellationToken::new()).await
}

fn approve(plan: &ExecutionPlan, action: &str) -> ApprovedExecutableAction {
    let grant = ExecutionApprovalGrant::new(plan, GrantScope::Action(id(action))).unwrap();
    ApprovedExecutableAction::new(plan, &id(action), grant).unwrap()
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

fn trash_receipt(result: &ActionExecutionResult) -> (String, u64, u64) {
    match &result.evidence {
        Some(ActionExecutionEvidence::WorkspaceFile(WorkspaceFileExecutionReceipt {
            effect: WorkspaceFileExecutionEffect::Trashed { entry_name, device, inode, .. },
            ..
        })) => (entry_name.clone(), *device, *inode),
        _ => panic!("typed execution must return a trash receipt"),
    }
}

fn outside_directory(prefix: &str) -> TempDirectory {
    TempDirectory::new(prefix)
}

#[tokio::test]
async fn test_create_utf8_file_returns_action_bound_receipt_and_exact_bytes() {
    let directory = workspace_directory();
    let contents = "  e\u{301}\r\n\t🍐\n  ";
    let plan = make_plan(&directory.path, "reports/report.txt", contents);
    std::fs::create_dir(directory.join("reports")).unwrap();
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();

    let receipt = execute(&runtime(&directory.path), &plan, "write", grant.id, &registry).await.unwrap();

    let expected = contents.as_bytes();
    let file = directory.path.join("reports").join("report.txt");
    assert_eq!(receipt.plan_id, plan.plan_id());
    assert_eq!(receipt.action_id, id("write"));
    assert_eq!(receipt.plan_digest, plan.approval_digest());
    assert_eq!(receipt.path(), "reports/report.txt");
    assert_eq!(receipt.byte_count(), expected.len() as i64);
    assert_eq!(
        receipt.effect,
        WorkspaceFileExecutionEffect::CreatedFile {
            path: "reports/report.txt".into(),
            byte_count: expected.len() as i64
        }
    );
    assert_eq!(WorkspaceFileExecutionReceipt::decode(&receipt.encode().unwrap()).unwrap(), receipt);
    assert_eq!(read(&file), expected);
    assert!(std::fs::symlink_metadata(&file).unwrap().file_type().is_file());
}

#[tokio::test]
async fn test_typed_executor_rejects_unapproved_action_before_side_effect() {
    let directory = workspace_directory();
    let plan = make_plan(&directory.path, "unapproved.txt", "blocked");
    let action = plan.actions().first().unwrap().clone();

    match runtime(&directory.path).execute_unapproved(&action).await {
        Ok(_) => panic!("unapproved typed execution must fail"),
        Err(RuntimeError::Approval(error)) => assert_eq!(error, ExecutionApprovalError::GrantRequired),
        Err(error) => panic!("unexpected error: {error}"),
    }

    assert!(!exists(&directory.join("unapproved.txt")));
}

#[tokio::test]
async fn test_typed_executor_returns_trash_receipt_and_verifier_checks_destination_identity() {
    let directory = workspace_directory();
    let trash = directory.join("Trash");
    std::fs::create_dir(&trash).unwrap();
    let source = directory.join("report.txt");
    std::fs::write(&source, "report").unwrap();
    let source_identity = identity(&source);
    let action = ExecutableAction::new(
        "trash",
        "Move report to Trash",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory.url(),
            command: FileTransform::MoveToTrash { path: "report.txt".into() },
        },
        Postcondition::TrashedItem { device: source_identity.device, inode: source_identity.inode },
    )
    .unwrap();
    let plan = transform_plan("trash-task".into(), "Move report to Trash", action);
    let approved = approve(&plan, "trash");
    let runtime = runtime_with_trash(&directory.path, &trash);
    let result = runtime.execute(&approved, CancellationToken::new()).await.unwrap();
    let verifier = WorkspaceFileVerifier::new(&directory.url(), Some(&directory_url(&trash)));

    let (entry_name, device, inode) = trash_receipt(&result);
    assert_eq!(device, source_identity.device);
    assert_eq!(inode, source_identity.inode);
    let verified = verify(&verifier, &approved, &result).await;
    assert_eq!(verified, VerificationStatus::verified("the trashed item was read back with its approved identity"));

    let unrelated = trash.join("unrelated");
    std::fs::write(&unrelated, "unrelated").unwrap();
    std::fs::remove_file(trash.join(&entry_name)).unwrap();
    std::fs::rename(&unrelated, trash.join(&entry_name)).unwrap();
    let swapped = verify(&verifier, &approved, &result).await;
    assert!(
        matches!(swapped, VerificationStatus::Unverified { .. }),
        "an unrelated Trash entry must not satisfy the receipt"
    );
}

#[tokio::test]
async fn test_default_trash_lands_in_workspace_trash_and_restores() {
    let directory = workspace_directory();
    let source = directory.join("report.txt");
    std::fs::write(&source, "report").unwrap();
    let source_identity = identity(&source);
    let device = source_identity.device;
    let inode = source_identity.inode;
    let trash_action = ExecutableAction::new(
        "trash",
        "Move report to the workspace trash",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory.url(),
            command: FileTransform::MoveToTrash { path: "report.txt".into() },
        },
        Postcondition::TrashedItem { device, inode },
    )
    .unwrap();
    let trash_plan = transform_plan("default-trash-task".into(), "Move report to the workspace trash", trash_action);
    let approved = approve(&trash_plan, "trash");
    let runtime = runtime(&directory.path);
    let verifier = WorkspaceFileVerifier::new(&directory.url(), None);

    assert!(!exists(&directory.join(".trash")));
    let result = runtime.execute(&approved, CancellationToken::new()).await.unwrap();
    let (entry_name, receipt_device, receipt_inode) = trash_receipt(&result);
    assert_eq!(receipt_device, device);
    assert_eq!(receipt_inode, inode);
    assert!(!exists(&source));
    assert!(exists(&directory.join(".trash").join(&entry_name)));
    let verified = verify(&verifier, &approved, &result).await;
    assert_eq!(verified, VerificationStatus::verified("the trashed item was read back with its approved identity"));

    let restore_action = ExecutableAction::new(
        "restore",
        "Restore report from the workspace trash",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory.url(),
            command: FileTransform::RestoreFromTrash {
                entry_name: entry_name.clone(),
                destination: "report.txt".into(),
            },
        },
        Postcondition::RenamedItem { device, inode },
    )
    .unwrap();
    let restore_plan =
        transform_plan("default-restore-task".into(), "Restore report from the workspace trash", restore_action);
    let restore_approved = approve(&restore_plan, "restore");
    runtime.execute(&restore_approved, CancellationToken::new()).await.unwrap();
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "report");
    assert!(!exists(&directory.join(".trash").join(&entry_name)));
}

#[tokio::test]
async fn test_verifier_rejects_receipt_from_another_execution_plan() {
    let directory = workspace_directory();
    let plan = make_plan(&directory.path, "cross-execution.txt", "receipt");
    let action = plan.actions().first().unwrap().clone();
    let approved = approve(&plan, "write");
    let result = runtime(&directory.path).execute(&approved, CancellationToken::new()).await.unwrap();
    let other_plan = transform_plan("other-task".into(), "Different execution", action);
    let other_approved = approve(&other_plan, "write");
    let status = verify(&WorkspaceFileVerifier::new(&directory.url(), None), &other_approved, &result).await;

    assert!(
        matches!(status, VerificationStatus::Unverified { .. }),
        "a receipt from another execution plan must not verify"
    );
}

#[tokio::test]
async fn test_verifier_rejects_unsafe_trash_receipt_entry_names() {
    let directory = workspace_directory();
    let trash = directory.join("Trash");
    let outside = directory.join("outside");
    std::fs::create_dir(&trash).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let outside_item = outside.join("item");
    std::fs::write(&outside_item, "outside").unwrap();
    symlink_directory(&trash.join("redirect"), &outside);
    let outside_identity = identity(&outside_item);

    let action = ExecutableAction::new(
        "trash",
        "Move report to Trash",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory.url(),
            command: FileTransform::MoveToTrash { path: "report.txt".into() },
        },
        Postcondition::TrashedItem { device: outside_identity.device, inode: outside_identity.inode },
    )
    .unwrap();
    let plan = transform_plan("unsafe-trash-task".into(), "Move report to Trash", action.clone());
    let approved = approve(&plan, "trash");
    let digest = plan.approval_digest();
    let verifier = WorkspaceFileVerifier::new(&directory.url(), Some(&directory_url(&trash)));
    let outside_item_path = outside_item.to_str().unwrap().to_owned();
    let entry_names = ["../outside/item", outside_item_path.as_str(), "", ".", "..", "nested/item", "redirect/item"];

    for entry_name in entry_names {
        let receipt = WorkspaceFileExecutionReceipt::new(
            plan.plan_id(),
            action.id.clone(),
            digest.clone(),
            WorkspaceFileExecutionEffect::Trashed {
                source: "report.txt".into(),
                entry_name: entry_name.into(),
                device: outside_identity.device,
                inode: outside_identity.inode,
            },
        );
        let result =
            ActionExecutionResult::with_evidence(&action, Some(ActionExecutionEvidence::WorkspaceFile(receipt)), false);
        let status = verify(&verifier, &approved, &result).await;
        assert!(
            matches!(status, VerificationStatus::Unverified { .. }),
            "unsafe Trash entry name was verified: {entry_name}"
        );
    }
}

#[tokio::test]
async fn test_create_directory_returns_action_bound_receipt_and_durable_directory() {
    let directory = workspace_directory();
    let action = ExecutableAction::new(
        "mkdir",
        "Create reports directory",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory.url(),
            command: FileTransform::CreateDirectory { path: "reports/2026".into() },
        },
        Postcondition::DirectoryExists,
    )
    .unwrap();
    let plan = transform_plan("mkdir-task".into(), "Create reports directory", action);
    std::fs::create_dir(directory.join("reports")).unwrap();
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("mkdir"))).unwrap();

    let receipt = execute(&runtime(&directory.path), &plan, "mkdir", grant.id, &registry).await.unwrap();

    let created = directory.path.join("reports").join("2026");
    assert!(exists(&created));
    assert!(std::fs::symlink_metadata(&created).unwrap().is_dir());
    assert_eq!(receipt.plan_id, plan.plan_id());
    assert_eq!(receipt.action_id, id("mkdir"));
    assert_eq!(receipt.plan_digest, plan.approval_digest());
    assert_eq!(receipt.path(), "reports/2026");
    assert_eq!(receipt.byte_count(), 0);
    assert_eq!(receipt.effect, WorkspaceFileExecutionEffect::CreatedDirectory { path: "reports/2026".into() });
    assert_eq!(WorkspaceFileExecutionReceipt::decode(&receipt.encode().unwrap()).unwrap(), receipt);
}

#[tokio::test]
async fn test_create_directory_rejects_symlink_parent_without_writing_outside_workspace() {
    let directory = workspace_directory();
    let outside = outside_directory("perry-typed-directory-outside-");
    symlink_directory(&directory.join("link"), &outside.path);
    let action = ExecutableAction::new(
        "mkdir",
        "Create escaped directory",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: directory.url(),
            command: FileTransform::CreateDirectory { path: "link/escaped".into() },
        },
        Postcondition::DirectoryExists,
    )
    .unwrap();
    let plan = transform_plan("mkdir-symlink-task".into(), "Create escaped directory", action);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("mkdir"))).unwrap();

    expect_execution_error(
        execute(&runtime(&directory.path), &plan, "mkdir", grant.id, &registry).await,
        "A symlink parent must not redirect directory creation",
    );
    assert!(!exists(&outside.join("escaped")));
}

#[tokio::test]
async fn test_rename_requires_source_identity_and_does_not_overwrite_destination() {
    let directory = workspace_directory();
    let source = directory.join("source.txt");
    let destination = directory.join("destination.txt");
    std::fs::write(&source, "source").unwrap();
    let source_info = identity(&source);
    let plan =
        make_rename_plan(&directory.path, "source.txt", "destination.txt", source_info.device, source_info.inode);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("rename"))).unwrap();

    let receipt = execute(&runtime(&directory.path), &plan, "rename", grant.id, &registry).await.unwrap();

    assert!(!exists(&source));
    assert_eq!(read(&destination), b"source");
    assert_eq!(receipt.path(), "destination.txt");
    assert_eq!(receipt.byte_count(), 0);
    assert_eq!(
        receipt.effect,
        WorkspaceFileExecutionEffect::Renamed {
            source: "source.txt".into(),
            destination: "destination.txt".into(),
            device: source_info.device,
            inode: source_info.inode,
        }
    );

    std::fs::write(&source, "replacement").unwrap();
    let replacement_info = identity(&source);
    let collision_plan = make_rename_plan(
        &directory.path,
        "source.txt",
        "destination.txt",
        replacement_info.device,
        replacement_info.inode,
    );
    let collision_grant = registry.issue(&collision_plan, GrantScope::Action(id("rename"))).unwrap();
    expect_execution_error(
        execute(&runtime(&directory.path), &collision_plan, "rename", collision_grant.id, &registry).await,
        "Rename must not overwrite an existing destination",
    );
    assert_eq!(read(&source), b"replacement");
    assert_eq!(read(&destination), b"source");
}

#[tokio::test]
async fn test_rename_rejects_changed_source_identity() {
    let directory = workspace_directory();
    let source = directory.join("source.txt");
    std::fs::write(&source, "source").unwrap();
    let source_info = identity(&source);
    let plan =
        make_rename_plan(&directory.path, "source.txt", "destination.txt", source_info.device, source_info.inode);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("rename"))).unwrap();
    std::fs::remove_file(&source).unwrap();
    std::fs::write(&source, "replacement").unwrap();

    expect_execution_error(
        execute(&runtime(&directory.path), &plan, "rename", grant.id, &registry).await,
        "A replacement source must not inherit rename approval",
    );
    assert_eq!(read(&source), b"replacement");
    assert!(!exists(&directory.join("destination.txt")));
}

#[tokio::test]
async fn test_move_to_trash_requires_source_identity_and_moves_exact_item() {
    let directory = workspace_directory();
    let trash = TempDirectory::new("perry-typed-trash-");
    let source = directory.join("obsolete.txt");
    std::fs::write(&source, "obsolete").unwrap();
    let source_info = identity(&source);
    let plan = make_trash_plan(&directory.path, "obsolete.txt", source_info.device, source_info.inode);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("trash"))).unwrap();

    let receipt =
        execute(&runtime_with_trash(&directory.path, &trash.path), &plan, "trash", grant.id, &registry).await.unwrap();

    assert!(!exists(&source));
    let trashed_items: Vec<PathBuf> =
        std::fs::read_dir(&trash.path).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert_eq!(trashed_items.len(), 1);
    let trashed = trashed_items.first().unwrap();
    assert_eq!(read(trashed), b"obsolete");
    let trashed_info = identity(trashed);
    assert_eq!(trashed_info.device, source_info.device);
    assert_eq!(trashed_info.inode, source_info.inode);
    assert_eq!(receipt.path(), "obsolete.txt");
    assert_eq!(receipt.byte_count(), 0);
    let WorkspaceFileExecutionEffect::Trashed { source: receipt_source, entry_name, device, inode } = &receipt.effect
    else {
        panic!("Trash receipt did not retain its typed effect");
    };
    assert_eq!(receipt_source, "obsolete.txt");
    assert_eq!(Some(entry_name.as_str()), trashed.file_name().and_then(|name| name.to_str()));
    assert_eq!(*device, source_info.device);
    assert_eq!(*inode, source_info.inode);
}

#[tokio::test]
async fn test_move_to_trash_rejects_replaced_source_identity() {
    let directory = workspace_directory();
    let trash = TempDirectory::new("perry-typed-trash-");
    let source = directory.join("obsolete.txt");
    std::fs::write(&source, "obsolete").unwrap();
    let source_info = identity(&source);
    let plan = make_trash_plan(&directory.path, "obsolete.txt", source_info.device, source_info.inode);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("trash"))).unwrap();
    std::fs::remove_file(&source).unwrap();
    std::fs::write(&source, "replacement").unwrap();

    expect_execution_error(
        execute(&runtime_with_trash(&directory.path, &trash.path), &plan, "trash", grant.id, &registry).await,
        "A replacement source must not inherit trash approval",
    );
    assert_eq!(read(&source), b"replacement");
    assert_eq!(std::fs::read_dir(&trash.path).unwrap().count(), 0);
}

#[tokio::test]
async fn test_authorization_denial_does_not_write() {
    let directory = workspace_directory();
    let plan = make_plan(&directory.path, "denied.txt", "denied");
    let registry = ExecutionApprovalRegistry::new();

    match execute(&runtime(&directory.path), &plan, "write", Uuid::new_v4(), &registry).await {
        Ok(_) => panic!("an unknown grant must not authorize a write"),
        Err(error) => {
            assert!(matches!(error, RuntimeError::Approval(ExecutionApprovalError::MalformedGrant)), "{error}")
        }
    }
    assert!(!exists(&directory.join("denied.txt")));
}

#[tokio::test]
async fn test_cancellation_after_authorization_does_not_write() {
    let directory = workspace_directory();
    let plan = make_plan(&directory.path, "cancelled.txt", "cancelled");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();
    let cancel = CancellationToken::new();
    cancel.cancel();

    match runtime(&directory.path).execute_with_registry(&plan, &id("write"), grant.id, &registry, &cancel).await {
        Err(RuntimeError::Cancelled) => {}
        other => panic!("cancellation after authorization must prevent the write: {other:?}"),
    }
    assert!(!exists(&directory.join("cancelled.txt")));
}

#[tokio::test]
async fn test_changed_workspace_is_rejected_before_any_write() {
    let directory = workspace_directory();
    let changed_workspace = directory.join("other-workspace");
    let plan = make_plan(&changed_workspace, "changed.txt", "changed");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();

    expect_execution_error(
        execute(&runtime(&directory.path), &plan, "write", grant.id, &registry).await,
        "a plan for another workspace must be rejected",
    );
    assert!(!exists(&directory.join("changed.txt")));
}

#[tokio::test]
async fn test_existing_file_remains_unchanged() {
    let directory = workspace_directory();
    let file = directory.join("existing.txt");
    std::fs::write(&file, "original").unwrap();
    let plan = make_plan(&directory.path, "existing.txt", "replacement");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();

    expect_execution_error(
        execute(&runtime(&directory.path), &plan, "write", grant.id, &registry).await,
        "an existing file must not be overwritten",
    );
    assert_eq!(read(&file), b"original");
}

#[tokio::test]
async fn test_symlink_escape_is_rejected_without_writing_outside_workspace() {
    let directory = workspace_directory();
    let outside = outside_directory("perry-typed-workspace-outside-");
    symlink_directory(&directory.join("link"), &outside.path);
    let plan = make_plan(&directory.path, "link/escaped.txt", "escape");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();

    expect_execution_error(
        execute(&runtime(&directory.path), &plan, "write", grant.id, &registry).await,
        "a symlink path must not escape the workspace",
    );
    assert!(!exists(&outside.join("escaped.txt")));
}

#[tokio::test]
async fn test_replaced_workspace_ancestor_cannot_redirect_write() {
    let directory = workspace_directory();
    let ancestor = directory.join("ancestor");
    let workspace = ancestor.join("workspace");
    let outside = directory.join("outside");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(outside.join("workspace")).unwrap();
    let runtime = runtime(&workspace);
    let plan = make_plan(&workspace, "redirected.txt", "private");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();
    std::fs::rename(&ancestor, directory.join("original")).unwrap();
    symlink_directory(&ancestor, &outside);

    expect_execution_error(
        execute(&runtime, &plan, "write", grant.id, &registry).await,
        "A replaced ancestor must not redirect the workspace binding",
    );
    assert!(!exists(&outside.join("workspace").join("redirected.txt")));
}

#[tokio::test]
async fn test_replacement_root_directory_cannot_inherit_approval() {
    let directory = workspace_directory();
    let workspace = directory.join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let runtime = runtime(&workspace);
    let plan = make_plan(&workspace, "report.txt", "private");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();
    std::fs::rename(&workspace, directory.join("original")).unwrap();
    std::fs::create_dir(&workspace).unwrap();

    expect_execution_error(
        execute(&runtime, &plan, "write", grant.id, &registry).await,
        "A new directory must not inherit the original workspace binding",
    );
    assert!(!exists(&workspace.join("report.txt")));
}

#[tokio::test]
async fn test_oversized_contents_are_rejected_before_file_creation() {
    let directory = workspace_directory();
    let plan = make_plan(&directory.path, "large.txt", &"x".repeat(8 * 1_024 * 1_024 + 1));
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("write"))).unwrap();
    expect_execution_error(
        execute(&runtime(&directory.path), &plan, "write", grant.id, &registry).await,
        "Oversized contents must not create a file",
    );
    assert!(!exists(&directory.join("large.txt")));
}

#[tokio::test]
async fn test_rename_rejects_a_link_approved_by_its_own_identity() {
    let directory = workspace_directory();
    let outside = outside_directory("perry-typed-link-target-");
    let link = directory.join("link");
    symlink_directory(&link, &outside.path);
    let link_info = identity(&link);
    let plan = make_rename_plan(&directory.path, "link", "moved", link_info.device, link_info.inode);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(id("rename"))).unwrap();

    expect_execution_error(
        execute(&runtime(&directory.path), &plan, "rename", grant.id, &registry).await,
        "A link must not be renamed even when the approval names its own identity",
    );
    assert!(exists(&link));
    assert!(!exists(&directory.join("moved")));
}
