mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{RecordingExecutor, obj, s, tool_schema};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{PerryToolHost, ToolApproval, ToolContext, ToolExecutor};
use perry_core::TrustTier;

fn echo_spec() -> ToolSpec {
    ToolSpec::new("echo", "echoes", tool_schema(vec![("text", obj([("type", s("string"))]))], &["text"]))
}

fn recording(name: &str, tier: TrustTier, surfaces: &[ToolSurface]) -> Arc<RecordingExecutor> {
    RecordingExecutor::new(ToolSpec::new(name, name, tool_schema(vec![], &[])).tier(tier).surfaces(surfaces))
}

fn host(specs: &[(&str, TrustTier, &[ToolSurface])]) -> (PerryToolHost, Vec<Arc<RecordingExecutor>>) {
    let executors: Vec<Arc<RecordingExecutor>> =
        specs.iter().map(|(name, tier, surfaces)| recording(name, *tier, surfaces)).collect();
    let host = PerryToolHost::new(executors.iter().map(|executor| executor.clone() as Arc<dyn ToolExecutor>).collect());
    (host, executors)
}

fn call(name: &str) -> ToolCall {
    ToolCall::new("c1", name, JsonValue::empty_object())
}

fn names(specs: Vec<ToolSpec>) -> Vec<String> {
    specs.into_iter().map(|spec| spec.name).collect()
}

fn agent() -> ToolContext {
    ToolContext::new(ToolSurface::Agent)
}

#[tokio::test]
async fn test_runtime_groups_add_and_remove_tools_without_shadowing_built_ins() {
    let (host, built_ins) = host(&[("files.read", TrustTier::Green, &[ToolSurface::Agent])]);
    let added: Vec<Arc<RecordingExecutor>> = ["mcp.notes.search", "files.read"]
        .iter()
        .map(|name| recording(name, TrustTier::Green, &[ToolSurface::Agent]))
        .collect();
    host.set_executors(added.iter().map(|executor| executor.clone() as Arc<dyn ToolExecutor>).collect(), "notes");
    assert_eq!(names(host.specs(ToolSurface::Agent)), ["files.read", "mcp.notes.search"]);

    host.handle(call("mcp.notes.search"), agent()).await;
    host.handle(call("files.read"), agent()).await;
    assert_eq!(added[0].call_count(), 1);
    assert_eq!(added[1].call_count(), 0);
    assert_eq!(built_ins[0].call_count(), 1);

    host.set_executors(Vec::new(), "notes");
    assert_eq!(names(host.specs(ToolSurface::Agent)), ["files.read"]);
    let removed = host.handle(call("mcp.notes.search"), agent()).await;
    assert!(removed.is_error);
}

#[tokio::test]
async fn test_unknown_tool() {
    let (host, _) = host(&[("echo", TrustTier::Green, &[ToolSurface::Agent])]);
    assert!(host.handle(call("nope"), agent()).await.is_error);
}

#[tokio::test]
async fn test_cancellation_during_approval_prevents_execution() {
    let (host, executors) = host(&[("files.delete", TrustTier::Orange, &[ToolSurface::Agent])]);
    let host = Arc::new(host);
    let task = perry_brain::cancel::spawn(async move {
        host.handle(
            call("files.delete"),
            agent().approving(|_, _| {
                if let Some(token) = perry_brain::cancel::current() {
                    token.cancel();
                }
                async { ToolApproval::ApprovedOnce }
            }),
        )
        .await
    });
    let result = task.join().await.unwrap();
    assert!(result.is_error);
    assert_eq!(executors[0].call_count(), 0);
}

#[tokio::test]
async fn test_suggestions_cannot_use_screen_or_write_tools_even_if_registered() {
    let both: &[ToolSurface] = &[ToolSurface::Agent, ToolSurface::Suggestions];
    let (host, executors) = host(&[
        ("integrations.read", TrustTier::Green, both),
        ("integrations.write", TrustTier::Orange, both),
        ("screen.observe", TrustTier::Green, both),
        ("ui.click", TrustTier::Yellow, both),
    ]);
    assert_eq!(names(host.specs(ToolSurface::Suggestions)), ["integrations.read"]);
    for name in ["integrations.write", "screen.observe", "ui.click"] {
        assert!(host.handle(call(name), ToolContext::new(ToolSurface::Suggestions)).await.is_error);
    }
    assert!(executors.iter().all(|executor| executor.call_count() == 0));
}

#[tokio::test]
async fn test_unknown_key_rejected() {
    let executor = RecordingExecutor::new(echo_spec());
    let host = PerryToolHost::new(vec![executor.clone()]);
    let result = host
        .handle(ToolCall::new("c1", "echo", obj([("text", s("hi")), ("evil", JsonValue::Bool(true))])), agent())
        .await;
    assert!(result.is_error);
    assert_eq!(executor.call_count(), 0);
}

#[tokio::test]
async fn test_missing_required_rejected() {
    let executor = RecordingExecutor::new(echo_spec());
    let host = PerryToolHost::new(vec![executor.clone()]);
    assert!(host.handle(call("echo"), agent()).await.is_error);
    assert_eq!(executor.call_count(), 0);
}

#[test]
fn test_nested_violation_names_path() {
    let schema = obj([
        ("type", s("object")),
        (
            "properties",
            obj([(
                "rect",
                obj([
                    ("type", s("object")),
                    ("properties", obj([("w", obj([("type", s("number"))]))])),
                    ("required", JsonValue::Array(vec![s("w")])),
                ]),
            )]),
        ),
    ]);
    let detail = PerryToolHost::validate(&obj([("rect", obj([("w", s("wide"))]))]), &schema);
    assert_eq!(detail.as_deref(), Some("arguments.rect.w: expected number"));
}

#[test]
fn test_unknown_keys_follow_additional_properties() {
    let declared = obj([("type", s("object")), ("properties", obj([("q", obj([("type", s("string"))]))]))]);
    let open = obj([("type", s("object"))]);
    let explicitly_open = obj([
        ("type", s("object")),
        ("properties", JsonValue::empty_object()),
        ("additionalProperties", JsonValue::Bool(true)),
    ]);
    let closed = obj([("type", s("object")), ("additionalProperties", JsonValue::Bool(false))]);
    let arguments = obj([("extra", s("x"))]);

    assert_eq!(PerryToolHost::validate(&arguments, &declared).as_deref(), Some("arguments: unknown key \"extra\""));
    assert!(PerryToolHost::validate(&arguments, &open).is_none());
    assert!(PerryToolHost::validate(&arguments, &explicitly_open).is_none());
    assert_eq!(PerryToolHost::validate(&arguments, &closed).as_deref(), Some("arguments: unknown key \"extra\""));
}

#[tokio::test]
async fn test_talk_surface_runs_an_agent_tool() {
    let (host, executors) = host(&[("ui.click", TrustTier::Yellow, &[ToolSurface::Agent])]);
    let result = host.handle(call("ui.click"), ToolContext::new(ToolSurface::Talk)).await;
    assert!(!result.is_error);
    assert_eq!(executors[0].call_count(), 1);
}

#[tokio::test]
async fn test_guide_surface_rejects_act_tool() {
    let (host, executors) = host(&[("ui.click", TrustTier::Yellow, &[ToolSurface::Agent, ToolSurface::Guide])]);
    let result = host.handle(call("ui.click"), ToolContext::new(ToolSurface::Guide)).await;
    assert!(result.is_error);
    assert_eq!(executors[0].call_count(), 0);
}

#[test]
fn test_specs_for_talk_include_agent_tools() {
    let (host, _) = host(&[
        ("ui.click", TrustTier::Yellow, &[ToolSurface::Agent]),
        ("ring", TrustTier::Green, &[ToolSurface::Talk]),
        ("screen.observe", TrustTier::Green, &[ToolSurface::Talk, ToolSurface::Agent]),
    ]);
    assert_eq!(names(host.specs(ToolSurface::Talk)), ["ring", "screen.observe", "ui.click"]);
    assert_eq!(names(host.specs(ToolSurface::Agent)), ["screen.observe", "ui.click"]);
}

#[tokio::test]
async fn test_orange_requires_approver() {
    let (host, executors) = host(&[("files.delete", TrustTier::Orange, &[ToolSurface::Agent])]);
    let denied = host.handle(call("files.delete"), agent()).await;
    assert!(denied.is_error);
    assert_eq!(executors[0].call_count(), 0);

    let asked = Arc::new(AtomicBool::new(false));
    let flag = asked.clone();
    let allowed = host
        .handle(
            call("files.delete"),
            agent().approving(move |_, _| {
                flag.store(true, Ordering::SeqCst);
                async { ToolApproval::ApprovedOnce }
            }),
        )
        .await;
    assert!(!allowed.is_error);
    assert!(asked.load(Ordering::SeqCst));
    assert_eq!(executors[0].call_count(), 1);
}

#[tokio::test]
async fn test_approval_denied() {
    let (host, executors) = host(&[("files.delete", TrustTier::Orange, &[ToolSurface::Agent])]);
    let result = host.handle(call("files.delete"), agent().approving(|_, _| async { ToolApproval::Denied })).await;
    assert!(result.is_error);
    assert_eq!(executors[0].call_count(), 0);
}

#[tokio::test]
async fn test_red_requires_typed_confirmation_and_approval() {
    let (host, executors) = host(&[("files.emptyTrash", TrustTier::Red, &[ToolSurface::Agent])]);
    let no_typed =
        host.handle(call("files.emptyTrash"), agent().approving(|_, _| async { ToolApproval::ApprovedOnce })).await;
    assert!(no_typed.is_error);
    let no_approver = host.handle(call("files.emptyTrash"), agent().red_confirmed(true)).await;
    assert!(no_approver.is_error);
    let ok = host
        .handle(
            call("files.emptyTrash"),
            agent().red_confirmed(true).approving(|_, _| async { ToolApproval::ApprovedOnce }),
        )
        .await;
    assert!(!ok.is_error);
    assert_eq!(executors[0].call_count(), 1);
    let card_path =
        host.handle(call("files.emptyTrash"), agent().approving(|_, _| async { ToolApproval::ApprovedTyped })).await;
    assert!(!card_path.is_error);
    assert_eq!(executors[0].call_count(), 2);
}

#[tokio::test]
async fn test_executor_throw_becomes_error_result() {
    let executor = RecordingExecutor::new(ToolSpec::new("boom", "b", tool_schema(vec![], &[])));
    executor.set_body(|_| async { Err(BrainError::other("Boom")) });
    let host = PerryToolHost::new(vec![executor]);
    assert!(host.handle(call("boom"), agent()).await.is_error);
}
