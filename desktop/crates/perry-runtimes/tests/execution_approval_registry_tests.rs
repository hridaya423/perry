use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_runtimes::ExecutionApprovalError;
use perry_runtimes::execution_approval_grant::{ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use serde_json::Value;
use uuid::Uuid;

fn workspace() -> FileUrl {
    FileUrl::from_path("/private/tmp/perry-approval-registry", true)
}

fn write() -> ActionId {
    ActionId::new("write")
}

fn make_plan(plan_id: Option<Uuid>, contents: &str, workspace_url: Option<FileUrl>) -> ExecutionPlan {
    let target_workspace = workspace_url.unwrap_or_else(workspace);
    let action = ExecutableAction::new(
        "write",
        "Write a report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: target_workspace,
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: contents.into() },
        },
        Postcondition::FileContents(contents.into()),
    )
    .unwrap();
    ExecutionPlan::with_id(
        plan_id.unwrap_or_else(Uuid::new_v4),
        TaskId::new("task"),
        "Write a report",
        vec![action],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap()
}

#[test]
fn test_issue_stores_grant_and_authorize_returns_bound_action() {
    let plan = make_plan(None, "é", None);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(write())).unwrap();

    let action = registry.authorize(grant.id, &plan, &write()).unwrap();
    assert_eq!(action.id, write());
}

#[test]
fn test_forged_decoded_grant_with_current_digest_cannot_authorize() {
    let plan = make_plan(None, "é", None);
    let registry = ExecutionApprovalRegistry::new();
    let issued = registry.issue(&plan, GrantScope::Action(write())).unwrap();
    let mut fields: Value = serde_json::from_slice(&issued.encode()).unwrap();
    fields["id"] = Value::String(perry_core::uuid_string(Uuid::new_v4()));
    let forged = ExecutionApprovalGrant::decode(&serde_json::to_vec(&fields).unwrap()).unwrap();

    match registry.authorize(forged.id, &plan, &write()) {
        Ok(_) => panic!("A decoded grant must not register itself with the registry"),
        Err(error) => assert_eq!(error, ExecutionApprovalError::MalformedGrant),
    }
}

#[test]
fn test_revocation_removes_grant_and_uses_the_unknown_id_rejection() {
    let plan = make_plan(None, "é", None);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(write())).unwrap();

    registry.revoke(grant.id);

    match registry.authorize(grant.id, &plan, &write()) {
        Ok(_) => panic!("A revoked grant must not authorize an action"),
        Err(error) => assert_eq!(error, ExecutionApprovalError::MalformedGrant),
    }
}

#[test]
fn test_changed_target_or_bytes_invalidate_issued_grant() {
    let plan = make_plan(None, "é", None);
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(write())).unwrap();
    let changed_target = make_plan(Some(plan.plan_id()), "é", Some(workspace().appending("other", false)));
    let changed_bytes = make_plan(Some(plan.plan_id()), "e\u{301}", None);

    for changed_plan in [changed_target, changed_bytes] {
        match registry.authorize(grant.id, &changed_plan, &write()) {
            Ok(_) => panic!("A changed effect must not match the issued grant"),
            Err(error) => assert_eq!(error, ExecutionApprovalError::PlanMismatch),
        }
    }
}

#[test]
fn test_fresh_registry_rejects_grant_issued_by_another_instance() {
    let plan = make_plan(None, "é", None);
    let issuing_registry = ExecutionApprovalRegistry::new();
    let fresh_registry = ExecutionApprovalRegistry::new();
    let grant = issuing_registry.issue(&plan, GrantScope::Action(write())).unwrap();

    match fresh_registry.authorize(grant.id, &plan, &write()) {
        Ok(_) => panic!("A fresh registry must not know an old grant ID"),
        Err(error) => assert_eq!(error, ExecutionApprovalError::MalformedGrant),
    }
}
