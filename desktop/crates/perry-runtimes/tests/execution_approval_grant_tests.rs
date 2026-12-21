use std::collections::BTreeSet;

use perry_core::Date;
use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_runtimes::ExecutionApprovalError;
use perry_runtimes::execution_approval_grant::{ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use serde_json::Value;
use uuid::Uuid;

fn id(raw: &str) -> ActionId {
    ActionId::new(raw)
}

fn none() -> BTreeSet<Uuid> {
    BTreeSet::new()
}

fn make_plan(plan_id: Option<Uuid>, contents: &str, first_requirement: ApprovalScope) -> ExecutionPlan {
    let workspace = FileUrl::from_path("/private/tmp/perry-grant-fixture", true);
    let first = ExecutableAction::new(
        "first",
        "Write first",
        first_requirement,
        Operation::Transform {
            workspace: workspace.clone(),
            command: FileTransform::CreateUtf8File { path: "first.txt".into(), contents: contents.into() },
        },
        Postcondition::FileContents(contents.into()),
    )
    .unwrap();
    let second = ExecutableAction::new(
        "second",
        "Write second",
        ApprovalScope::Action,
        Operation::Transform { workspace, command: FileTransform::CreateDirectory { path: "second".into() } },
        Postcondition::DirectoryExists,
    )
    .unwrap();
    ExecutionPlan::with_id(
        plan_id.unwrap_or_else(Uuid::new_v4),
        TaskId::new("task"),
        "Write files",
        vec![first, second],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap()
}

fn default_plan() -> ExecutionPlan {
    make_plan(None, "é", ApprovalScope::Action)
}

#[test]
fn test_action_grant_survives_encoding_but_cannot_authorize_another_action() {
    let plan = default_plan();
    let grant = ExecutionApprovalGrant::new(&plan, GrantScope::Action(id("first"))).unwrap();
    let restored = ExecutionApprovalGrant::decode(&grant.encode()).unwrap();

    let action = restored.authorized_action(&plan, &id("first"), &none()).unwrap();
    assert_eq!(action.id, id("first"));
    assert_eq!(restored.id, grant.id);
    assert_eq!(restored.issued_at, grant.issued_at);
    assert_eq!(
        restored.authorized_action(&plan, &id("second"), &none()).unwrap_err(),
        ExecutionApprovalError::ScopeMismatch
    );
}

#[test]
fn test_revocation_and_plan_replacement_invalidate_grant() {
    let plan = default_plan();
    let grant = ExecutionApprovalGrant::new(&plan, GrantScope::Action(id("first"))).unwrap();
    assert_eq!(
        grant.authorized_action(&plan, &id("first"), &[grant.id].into()).unwrap_err(),
        ExecutionApprovalError::Revoked
    );
    let replacement = default_plan();
    assert_eq!(
        grant.authorized_action(&replacement, &id("first"), &none()).unwrap_err(),
        ExecutionApprovalError::PlanMismatch
    );
    let changed = make_plan(Some(plan.plan_id()), "e\u{301}", ApprovalScope::Action);
    assert_eq!(
        grant.authorized_action(&changed, &id("first"), &none()).unwrap_err(),
        ExecutionApprovalError::PlanMismatch
    );
}

#[test]
fn test_plan_grant_does_not_replace_required_per_action_approval() {
    let plan = make_plan(None, "é", ApprovalScope::Plan);
    let grant = ExecutionApprovalGrant::new(&plan, GrantScope::Plan).unwrap();
    assert_eq!(grant.authorized_action(&plan, &id("first"), &none()).unwrap().id, id("first"));
    assert_eq!(
        grant.authorized_action(&plan, &id("second"), &none()).unwrap_err(),
        ExecutionApprovalError::ScopeMismatch
    );
    assert_eq!(
        ExecutionApprovalGrant::new(&plan, GrantScope::Action(id("first"))).unwrap_err(),
        ExecutionApprovalError::ScopeMismatch
    );
}

#[test]
fn test_grant_decoder_rejects_unrecognized_fields() {
    let grant = ExecutionApprovalGrant::new(&default_plan(), GrantScope::Action(id("first"))).unwrap();
    let mut fields: Value = serde_json::from_slice(&grant.encode()).unwrap();
    fields["allowUnapprovedActions"] = Value::Bool(true);
    assert!(ExecutionApprovalGrant::decode(&serde_json::to_vec(&fields).unwrap()).is_err());
}

#[test]
fn test_expired_and_future_grants_cannot_authorize() {
    let plan = default_plan();
    let expired_issued_at = Date::from_unix(1_000.0);
    let expired = ExecutionApprovalGrant::issue(
        &plan,
        GrantScope::Action(id("first")),
        expired_issued_at,
        Some(expired_issued_at.adding(60.0)),
    )
    .unwrap();
    assert_eq!(expired.authorized_action(&plan, &id("first"), &none()).unwrap_err(), ExecutionApprovalError::Expired);

    let future_issued_at = Date::now().adding(60.0);
    let future = ExecutionApprovalGrant::issue(
        &plan,
        GrantScope::Action(id("first")),
        future_issued_at,
        Some(future_issued_at.adding(60.0)),
    )
    .unwrap();
    assert_eq!(future.authorized_action(&plan, &id("first"), &none()).unwrap_err(), ExecutionApprovalError::Future);
}

#[test]
fn test_grant_rejects_invalid_duration() {
    let plan = default_plan();
    let issued_at = Date::now();
    assert_eq!(
        ExecutionApprovalGrant::issue(
            &plan,
            GrantScope::Action(id("first")),
            issued_at,
            Some(issued_at.adding(ExecutionApprovalGrant::MAXIMUM_VALIDITY_DURATION + 1.0)),
        )
        .unwrap_err(),
        ExecutionApprovalError::InvalidDuration
    );
}

#[test]
fn test_grant_expires_at_its_expiry_instant() {
    let plan = default_plan();
    let issued_at = Date::from_unix(1_000.0);
    let grant =
        ExecutionApprovalGrant::issue(&plan, GrantScope::Action(id("first")), issued_at, Some(issued_at.adding(60.0)))
            .unwrap();

    assert_eq!(grant.validate_for_execution(issued_at), Ok(()));
    assert_eq!(grant.validate_for_execution(issued_at.adding(59.5)), Ok(()));
    assert_eq!(grant.validate_for_execution(grant.expires_at), Err(ExecutionApprovalError::Expired));
}

#[test]
fn test_grant_decoder_requires_a_64_digit_lower_case_digest() {
    let grant = ExecutionApprovalGrant::new(&default_plan(), GrantScope::Action(id("first"))).unwrap();
    let fields: Value = serde_json::from_slice(&grant.encode()).unwrap();
    let digest = fields["planDigest"].as_str().unwrap().to_owned();
    assert_eq!(digest.len(), 64);
    assert!(ExecutionApprovalGrant::decode(&grant.encode()).is_ok());
    for bad in [format!("{digest}0"), digest[..63].to_owned(), digest.to_uppercase(), format!("{}g", &digest[..63])] {
        let mut changed = fields.clone();
        changed["planDigest"] = Value::String(bad.clone());
        assert!(
            matches!(
                ExecutionApprovalGrant::decode(&serde_json::to_vec(&changed).unwrap()),
                Err(perry_runtimes::RuntimeError::Approval(ExecutionApprovalError::MalformedGrant))
            ),
            "{bad}"
        );
    }
}
