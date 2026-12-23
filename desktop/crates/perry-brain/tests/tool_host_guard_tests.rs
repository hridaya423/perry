mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{RecordingExecutor, obj, s, tool_schema};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::{ApprovalHandler, PerryToolHost, ToolApproval, ToolContext, ToolExecutor};
use perry_core::TrustTier;

fn host_with(executor: &Arc<RecordingExecutor>) -> Arc<PerryToolHost> {
    Arc::new(PerryToolHost::new(vec![executor.clone() as Arc<dyn ToolExecutor>]))
}

#[tokio::test]
async fn test_a_tool_not_offered_on_the_surface_never_runs() {
    let executor = RecordingExecutor::new(
        ToolSpec::new("notes.read", "read", tool_schema(vec![], &[])).surfaces(&[ToolSurface::Talk]),
    );
    let host = host_with(&executor);
    assert!(host.specs(ToolSurface::Agent).is_empty());
    let result = host
        .handle(ToolCall::new("c1", "notes.read", JsonValue::empty_object()), ToolContext::new(ToolSurface::Agent))
        .await;
    assert!(result.is_error);
    assert_eq!(executor.call_count(), 0);
    let offered = host
        .handle(ToolCall::new("c2", "notes.read", JsonValue::empty_object()), ToolContext::new(ToolSurface::Talk))
        .await;
    assert!(!offered.is_error);
    assert_eq!(executor.call_count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_stop_ends_a_pending_approval_without_running_the_tool() {
    let executor =
        RecordingExecutor::new(ToolSpec::new("files.move", "move", tool_schema(vec![], &[])).tier(TrustTier::Orange));
    let host = host_with(&executor);
    let asked = Arc::new(tokio::sync::Notify::new());
    let context = {
        let asked = asked.clone();
        ToolContext::new(ToolSurface::Agent).approving(move |_, _| {
            asked.notify_one();
            std::future::pending::<ToolApproval>()
        })
    };
    let task = perry_brain::cancel::spawn(async move {
        host.handle(ToolCall::new("c1", "files.move", JsonValue::empty_object()), context).await
    });
    tokio::time::timeout(Duration::from_secs(5), asked.notified()).await.expect("the approval card is shown");
    task.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), task.join())
        .await
        .expect("Stop must end an unanswered approval")
        .expect("the tool call returns");
    assert!(result.is_error);
    assert_eq!(executor.call_count(), 0);
}

#[test]
fn test_fractional_numbers_are_not_integers() {
    let schema = tool_schema(vec![("count", obj([("type", s("integer"))]))], &["count"]);
    assert_eq!(PerryToolHost::validate(&obj([("count", JsonValue::Number(2.0))]), &schema), None);
    assert_eq!(
        PerryToolHost::validate(&obj([("count", JsonValue::Number(1.5))]), &schema).as_deref(),
        Some("arguments.count: expected integer")
    );
}

#[tokio::test]
async fn test_an_always_allow_grant_never_skips_red_confirmation() {
    let store = Arc::new(ToolConsentStore::new(None));
    store.grant_always("files.delete", "t1").unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let ask: ApprovalHandler = {
        let asked = asked.clone();
        Arc::new(move |_, _| {
            asked.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { ToolApproval::Denied })
        })
    };
    let approve = store.approving(Some("t1".into()), ask);
    let red = ToolSpec::new("files.delete", "", JsonValue::empty_object()).tier(TrustTier::Red);
    let answer = approve(ToolCall::new("1", "files.delete", JsonValue::empty_object()), red).await;
    assert_eq!(answer, ToolApproval::Denied);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let orange = ToolSpec::new("files.delete", "", JsonValue::empty_object()).tier(TrustTier::Orange);
    let answer = approve(ToolCall::new("2", "files.delete", JsonValue::empty_object()), orange).await;
    assert_eq!(answer, ToolApproval::ApprovedOnce);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}
