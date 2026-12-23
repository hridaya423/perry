use std::collections::BTreeSet;

use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_guide::codable::parse;
use perry_guide::workspace_journal::{Attempt, WorkspaceActionJournal};
use perry_runtimes::ExecutionApprovalError;
use perry_runtimes::execution_approval_grant::GrantScope;
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::strict_json::FromJson;
use perry_runtimes::workspace_file_runtime::WorkspaceFileExecutionReceipt;
use serde_json::{Value, json};
use uuid::Uuid;

fn make_plan_with(task_id: &str, plan_id: Uuid) -> ExecutionPlan {
    let workspace = FileUrl::from_path("/private/tmp/perry-strict-journal", true);
    let action = ExecutableAction::new(
        "write",
        "Write report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace,
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: "é".into() },
        },
        Postcondition::FileContents("é".into()),
    )
    .unwrap();
    ExecutionPlan::with_id(
        plan_id,
        TaskId::new(task_id),
        "Write report",
        vec![action],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap()
}

fn make_plan() -> ExecutionPlan {
    make_plan_with("strict-journal", Uuid::new_v4())
}

fn receipt_fields(plan: &ExecutionPlan) -> Value {
    json!({
        "planID": perry_core::uuid_string(plan.plan_id()),
        "actionID": "write",
        "planDigest": plan.approval_digest(),
        "path": "report.txt",
        "byteCount": 2,
    })
}

fn make_receipt_for(plan: &ExecutionPlan) -> WorkspaceFileExecutionReceipt {
    WorkspaceFileExecutionReceipt::from_json(&receipt_fields(plan)).unwrap()
}

fn make_receipt() -> WorkspaceFileExecutionReceipt {
    make_receipt_for(&make_plan())
}

fn attempt(plan: &ExecutionPlan) -> Attempt {
    let grant = ExecutionApprovalRegistry::new().issue(plan, GrantScope::Action(ActionId::new("write"))).unwrap();
    Attempt::new(0, grant)
}

fn make_prepared_journal() -> WorkspaceActionJournal {
    WorkspaceActionJournal::Prepared(attempt(&make_plan()))
}

fn make_verified_journal() -> WorkspaceActionJournal {
    let plan = make_plan();
    WorkspaceActionJournal::Verified(attempt(&plan), make_receipt_for(&plan))
}

fn keys(value: &Value) -> BTreeSet<&str> {
    value.as_object().unwrap().keys().map(String::as_str).collect()
}

#[test]
fn test_journal_rejects_unknown_phase_field() {
    let mut fields = make_prepared_journal().to_json().unwrap();
    fields["futurePhase"] = json!({});
    assert!(WorkspaceActionJournal::decode(&fields).is_err());
}

#[test]
fn test_prepared_literal_fixture_retains_original_associated_value_wrapper() {
    let plan = make_plan_with("fixture", Uuid::parse_str("00000000-0000-0000-0000-000000000003").unwrap());
    let plan_digest = plan.approval_digest();
    let fixture = format!(
        r#"{{
  "prepared": {{
    "_0": {{
      "id": "00000000-0000-0000-0000-000000000001",
      "actionIndex": 0,
      "grant": {{
        "id": "00000000-0000-0000-0000-000000000002",
        "taskID": "fixture",
        "planID": "00000000-0000-0000-0000-000000000003",
        "planDigest": "{plan_digest}",
        "scope": {{ "action": {{ "_0": "write" }} }},
        "issuedAt": 0
      }}
    }}
  }}
}}"#
    );

    let decoded = WorkspaceActionJournal::decode(&parse(fixture.as_bytes()).unwrap()).unwrap();
    assert!(decoded.attempt().grant.requires_reapproval);
    let registry = ExecutionApprovalRegistry::restoring_owned_grants([decoded.attempt().grant.clone()]);
    let result = registry.authorize(decoded.attempt().grant.id, &plan, &ActionId::new("write"));
    assert_eq!(result.err(), Some(ExecutionApprovalError::Expired), "A stale legacy grant was authorized");
    let fields = decoded.to_json().unwrap();
    assert_eq!(keys(&fields["prepared"]), BTreeSet::from(["_0"]));
}

#[test]
fn test_attempt_rejects_unknown_field() {
    let mut fields = make_prepared_journal().to_json().unwrap();
    fields["prepared"]["_0"]["unexpected"] = json!(true);
    assert!(WorkspaceActionJournal::decode(&fields).is_err());
}

#[test]
fn test_verified_journal_rejects_unknown_payload_field() {
    let mut fields = make_verified_journal().to_json().unwrap();
    fields["verified"]["unexpected"] = json!(true);
    assert!(WorkspaceActionJournal::decode(&fields).is_err());
}

#[test]
fn test_receipt_rejects_unknown_field() {
    let mut fields = make_receipt().to_json().unwrap();
    fields["unexpected"] = json!(true);
    assert!(WorkspaceFileExecutionReceipt::from_json(&fields).is_err());
}

#[test]
fn test_receipt_rejects_mixed_legacy_and_typed_effects() {
    let mut fields = make_receipt().to_json().unwrap();
    fields["effect"] = json!({"createdDirectory": {"path": "report.txt"}});
    assert!(WorkspaceFileExecutionReceipt::from_json(&fields).is_err());
}

#[test]
fn test_receipt_rejects_invalid_legacy_effect() {
    let plan = make_plan();
    let fields = json!({
        "planID": perry_core::uuid_string(plan.plan_id()),
        "actionID": "write",
        "planDigest": plan.approval_digest(),
        "path": "",
        "byteCount": -1,
    });
    assert!(WorkspaceFileExecutionReceipt::from_json(&fields).is_err());
}

#[test]
fn test_typed_receipt_effect_rejects_unknown_payload_field() {
    let plan = make_plan();
    let fields = json!({
        "planID": perry_core::uuid_string(plan.plan_id()),
        "actionID": "write",
        "planDigest": plan.approval_digest(),
        "effect": {"createdDirectory": {"path": "reports", "unexpected": true}},
    });
    assert!(WorkspaceFileExecutionReceipt::from_json(&fields).is_err());
}

#[test]
fn test_encoding_retains_associated_value_wire_shape() {
    let fields = make_verified_journal().to_json().unwrap();
    assert_eq!(keys(&fields), BTreeSet::from(["verified"]));
    let payload = &fields["verified"];
    assert_eq!(keys(payload), BTreeSet::from(["_0", "_1"]));
    assert_eq!(keys(&payload["_0"]), BTreeSet::from(["id", "actionIndex", "grant"]));
    assert_eq!(keys(&payload["_1"]), BTreeSet::from(["planID", "actionID", "planDigest", "path", "byteCount"]));
}
