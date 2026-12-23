use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::{ApprovalHandler, ToolApproval};

fn directory() -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(uuid::Uuid::new_v4().to_string());
    (root, directory)
}

fn counting_ask(asked: Arc<AtomicUsize>, answer: ToolApproval) -> ApprovalHandler {
    Arc::new(move |_, _| {
        asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { answer })
    })
}

fn tool(id: &str, name: &str) -> (ToolCall, ToolSpec) {
    (ToolCall::new(id, name, JsonValue::empty_object()), ToolSpec::new(name, "", JsonValue::empty_object()))
}

#[test]
fn test_grant_persists_across_instances() {
    let (_root, dir) = directory();
    let store = ToolConsentStore::new(Some(dir.clone()));
    assert!(!store.is_granted("files.trash", "t1"));

    store.grant_always("files.trash", "t1").unwrap();
    assert!(store.is_granted("files.trash", "t1"));

    let reloaded = ToolConsentStore::new(Some(dir));
    assert!(reloaded.is_granted("files.trash", "t1"));
    assert!(!reloaded.is_granted("integrations.write", "t1"));
    assert!(!reloaded.is_granted("files.trash", "t2"));
}

#[test]
fn test_revoke() {
    let (_root, dir) = directory();
    let store = ToolConsentStore::new(Some(dir));
    store.grant_always("a", "t").unwrap();
    store.grant_always("b", "t").unwrap();
    store.revoke("t", Some("a")).unwrap();
    assert!(!store.is_granted("a", "t"));
    assert!(store.is_granted("b", "t"));
    store.revoke("t", None).unwrap();
    assert!(!store.is_granted("b", "t"));
}

#[tokio::test]
async fn test_approving_wrapper_auto_approves_granted() {
    let store = Arc::new(ToolConsentStore::new(None));
    store.grant_always("files.move", "t1").unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let approve = store.approving(Some("t1".into()), counting_ask(asked.clone(), ToolApproval::ApprovedOnce));
    let (call, spec) = tool("1", "files.move");
    assert_eq!(approve(call, spec).await, ToolApproval::ApprovedOnce);
    assert_eq!(asked.load(Ordering::SeqCst), 0);

    let (call, spec) = tool("2", "files.trash");
    assert_eq!(approve(call, spec).await, ToolApproval::ApprovedOnce);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_no_thread_id_never_auto_approves() {
    let store = Arc::new(ToolConsentStore::new(None));
    let asked = Arc::new(AtomicUsize::new(0));
    let approve = store.approving(None, counting_ask(asked.clone(), ToolApproval::Denied));
    let (call, spec) = tool("1", "x");
    assert_eq!(approve(call, spec).await, ToolApproval::Denied);
    assert!(asked.load(Ordering::SeqCst) > 0);
}
