mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::{obj, s};
use perry_brain::error::BrainError;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::model_types::{ModelContentPart, ToolCall};
use perry_brain::perrys::memory_files::MemoryFiles;
use perry_brain::perrys::perry_store::{PerryStore, ScheduleKind};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::file_tools::{LocalWorkspaceFiles, file_tool_executors};
use perry_brain::tools::integration_tools::{
    IntegrationBackend, IntegrationOperation, IntegrationService, integration_tool_executors,
};
use perry_brain::tools::memory_tools::memory_tool_executors;
use perry_brain::tools::perry_tools::perry_tool_executors;
use perry_brain::tools::tool_host::{PerryToolHost, ToolApproval, ToolContext, ToolResult};

struct Fixture {
    _root: tempfile::TempDir,
    root: std::path::PathBuf,
    backend: LocalWorkspaceFiles,
}

fn fixture() -> Fixture {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&root).unwrap();
    let backend = LocalWorkspaceFiles::new(&root).unwrap();
    Fixture { _root: temporary, root, backend }
}

fn call(name: &str, args: Vec<(&str, JsonValue)>) -> ToolCall {
    ToolCall::new("c1", name, JsonValue::object(args))
}

fn file_host(backend: &LocalWorkspaceFiles) -> PerryToolHost {
    PerryToolHost::new(file_tool_executors(backend.clone()))
}

fn parse(result: &ToolResult) -> JsonValue {
    let Some(ModelContentPart::Text(text)) = result.content.first() else { panic!("expected text result") };
    JsonValue::parse(text.as_bytes()).unwrap()
}

fn agent() -> ToolContext {
    ToolContext::new(ToolSurface::Agent)
}

fn approved() -> ToolContext {
    agent().approving(|_, _| async { ToolApproval::ApprovedOnce })
}

#[test]
fn test_write_list_read_round_trip() {
    let f = fixture();
    f.backend.write("notes.txt", "hello").unwrap();
    let entries = f.backend.list(".").unwrap();
    assert_eq!(entries.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(), ["notes.txt"]);
    let (text, byte_count, truncated) = f.backend.read("notes.txt", 1024).unwrap();
    assert_eq!(text, "hello");
    assert!(!truncated);
    assert_eq!(byte_count, 5);
}

#[test]
fn test_write_refuses_existing() {
    let f = fixture();
    f.backend.write("a.txt", "1").unwrap();
    assert!(f.backend.write("a.txt", "2").is_err());
}

#[test]
fn test_overwrite_returns_previous_for_undo() {
    let f = fixture();
    f.backend.write("a.txt", "old").unwrap();
    assert_eq!(f.backend.overwrite("a.txt", "new").unwrap().as_deref(), Some("old"));
    assert_eq!(f.backend.read("a.txt", 1024).unwrap().0, "new");
}

#[test]
fn test_move_and_mkdir() {
    let f = fixture();
    f.backend.write("shot.png.txt", "x").unwrap();
    f.backend.make_directory("Shots").unwrap();
    f.backend.move_item("shot.png.txt", "Shots/shot.png.txt").unwrap();
    let entries = f.backend.list("Shots").unwrap();
    assert_eq!(entries.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(), ["Shots/shot.png.txt"]);
}

#[test]
fn test_trash_removes_file() {
    let f = fixture();
    f.backend.write("junk.txt", "x").unwrap();
    f.backend.trash("junk.txt").unwrap();
    assert!(f.backend.list(".").unwrap().is_empty());
}

#[test]
fn test_trash_is_restorable_via_move() {
    let f = fixture();
    f.backend.write("keep.txt", "x").unwrap();
    let trashed_to = f.backend.trash("keep.txt").unwrap();
    assert!(trashed_to.starts_with(".trash/"), "{trashed_to}");
    f.backend.move_item(&trashed_to, "keep.txt").unwrap();
    assert_eq!(f.backend.read("keep.txt", 10).unwrap().0, "x");
}

#[test]
fn test_escapes_rejected() {
    let f = fixture();
    assert!(f.backend.read("../outside.txt", 10).is_err());
    assert!(f.backend.read("/etc/hosts", 10).is_err());
    assert!(f.backend.write("../evil.txt", "x").is_err());
    assert!(f.backend.move_item("a", "../b").is_err());
}

fn system_hosts_file() -> std::path::PathBuf {
    if cfg!(windows) {
        std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
            .join(r"System32\drivers\etc\hosts")
    } else {
        std::path::PathBuf::from("/etc/hosts")
    }
}

#[cfg(unix)]
fn symlink(target: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn symlink(target: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

#[test]
fn test_symlink_escape_rejected() {
    let f = fixture();
    symlink(&system_hosts_file(), &f.root.join("link.txt"))
        .expect("creating a symbolic link (Windows needs Developer Mode or an elevated session)");
    assert!(f.backend.read("link.txt", 10).is_err());
}

#[test]
fn test_read_truncates() {
    let f = fixture();
    f.backend.write("big.txt", &"x".repeat(100)).unwrap();
    let (text, byte_count, truncated) = f.backend.read("big.txt", 10).unwrap();
    assert!(truncated);
    assert_eq!(perry_core::text::character_count(&text), 10);
    assert_eq!(byte_count, 100);
}

#[tokio::test]
async fn test_files_write_through_host_emits_undo() {
    let f = fixture();
    let result = file_host(&f.backend)
        .handle(call("files.write", vec![("path", s("n.txt")), ("contents", s("hi"))]), agent())
        .await;
    assert!(!result.is_error);
    let json = parse(&result);
    assert_eq!(json.at("undo").at("tool").str(), Some("files.trash"));
    assert_eq!(json.at("undo").at("arguments").at("path").str(), Some("n.txt"));
}

#[tokio::test]
async fn test_files_tools_denied_on_guide_surface() {
    let f = fixture();
    let host = file_host(&f.backend);
    for name in ["files.list", "files.read", "files.write", "files.trash"] {
        let result = host.handle(call(name, vec![("path", s("x"))]), ToolContext::new(ToolSurface::Guide)).await;
        assert!(result.is_error, "{name} should be denied on guide");
    }
}

#[tokio::test]
async fn test_files_trash_runs_without_asking_and_can_be_undone() {
    let f = fixture();
    f.backend.write("victim.txt", "x").unwrap();
    let result = file_host(&f.backend)
        .handle(call("files.trash", vec![("path", s("victim.txt"))]), ToolContext::new(ToolSurface::Talk))
        .await;
    assert!(!result.is_error);
    assert!(f.backend.list(".").unwrap().is_empty());
    assert_eq!(parse(&result).at("undo").at("tool").str(), Some("files.move"));
}

#[tokio::test]
async fn test_files_overwrite_runs_without_asking_and_keeps_the_old_contents_for_undo() {
    let f = fixture();
    f.backend.write("a.txt", "old").unwrap();
    let result = file_host(&f.backend)
        .handle(call("files.overwrite", vec![("path", s("a.txt")), ("contents", s("new"))]), agent())
        .await;
    assert!(!result.is_error);
    assert_eq!(f.backend.read("a.txt", 10).unwrap().0, "new");
    assert_eq!(parse(&result).at("undo").at("arguments").at("contents").str(), Some("old"));
}

#[tokio::test]
async fn test_files_unknown_key_rejected() {
    let f = fixture();
    let result = file_host(&f.backend)
        .handle(call("files.read", vec![("path", s("a")), ("surprise", JsonValue::Bool(true))]), agent())
        .await;
    assert!(result.is_error);
}

#[tokio::test]
async fn test_memory_read_write() {
    let f = fixture();
    let files = MemoryFiles::new(&f.root);
    let host = PerryToolHost::new(memory_tool_executors(files.clone(), None));
    host.handle(call("memory.write", vec![("section", s("profile")), ("text", s("likes terse answers"))]), agent())
        .await;
    let result = host.handle(call("memory.read", vec![("section", s("profile"))]), agent()).await;
    assert!(!result.is_error);
    let Some(ModelContentPart::Text(text)) = result.content.first() else { panic!("expected text") };
    assert_eq!(text, "likes terse answers");
    host.handle(
        call("memory.write", vec![("section", s("profile")), ("text", s(" +coffee")), ("mode", s("append"))]),
        agent(),
    )
    .await;
    assert_eq!(files.profile(), "likes terse answers +coffee");
}

type Calls = Arc<Mutex<Vec<(String, String, JsonValue)>>>;

struct FakeIntegrations {
    write_enabled: bool,
    calls: Calls,
}

#[async_trait]
impl IntegrationBackend for FakeIntegrations {
    async fn services(&self) -> Result<Vec<IntegrationService>, BrainError> {
        Ok(vec![
            IntegrationService {
                id: "notion".into(),
                name: "Notion".into(),
                connected: true,
                write_enabled: self.write_enabled,
                operations: vec![
                    IntegrationOperation::new("search", "Search pages", false).input_schema(obj([
                        ("type", s("object")),
                        ("properties", obj([("query", obj([("type", s("string"))]))])),
                    ])),
                    IntegrationOperation::new("create_page", "Create a page", true),
                ],
            },
            IntegrationService {
                id: "slack".into(),
                name: "Slack".into(),
                connected: false,
                write_enabled: false,
                operations: vec![],
            },
        ])
    }

    async fn perform(&self, service: &str, operation: &str, arguments: JsonValue) -> Result<JsonValue, BrainError> {
        self.calls.lock().unwrap().push((service.to_owned(), operation.to_owned(), arguments));
        Ok(obj([("ok", JsonValue::Bool(true))]))
    }
}

fn integration_host(write_enabled: bool, calls: Calls) -> PerryToolHost {
    PerryToolHost::new(integration_tool_executors(Arc::new(FakeIntegrations { write_enabled, calls })))
}

fn operations(calls: &Calls) -> Vec<String> {
    calls.lock().unwrap().iter().map(|(_, operation, _)| operation.clone()).collect()
}

#[tokio::test]
async fn test_integrations_list() {
    let result = integration_host(true, Calls::default()).handle(call("integrations.list", vec![]), agent()).await;
    let json = parse(&result);
    let ids: Vec<&str> =
        json.at("services").arr().unwrap().iter().filter_map(|service| service.at("id").str()).collect();
    assert_eq!(ids, ["notion"]);
}

#[tokio::test]
async fn test_integration_read_runs_read_op() {
    let calls = Calls::default();
    let result = integration_host(true, calls.clone())
        .handle(
            call(
                "integrations.read",
                vec![
                    ("service", s("notion")),
                    ("operation", s("search")),
                    ("arguments", obj([("query", s("launch"))])),
                ],
            ),
            agent(),
        )
        .await;
    assert!(!result.is_error);
    assert_eq!(operations(&calls), ["search"]);
}

#[tokio::test]
async fn test_integration_read_refuses_write_op() {
    let result = integration_host(true, Calls::default())
        .handle(call("integrations.read", vec![("service", s("notion")), ("operation", s("create_page"))]), agent())
        .await;
    assert!(result.is_error);
}

#[tokio::test]
async fn test_integration_write_needs_approval_and_enabled_flag() {
    let calls = Calls::default();
    let write = || call("integrations.write", vec![("service", s("notion")), ("operation", s("create_page"))]);
    let off = integration_host(false, calls.clone()).handle(write(), approved()).await;
    assert!(off.is_error);
    assert_eq!(calls.lock().unwrap().len(), 0);

    let on_host = integration_host(true, calls.clone());
    let no_approver = on_host.handle(write(), agent()).await;
    assert!(no_approver.is_error);
    assert_eq!(calls.lock().unwrap().len(), 0);

    let approved_result = on_host.handle(write(), approved()).await;
    assert!(!approved_result.is_error);
    assert_eq!(operations(&calls), ["create_page"]);
}

#[tokio::test]
async fn test_integration_inner_args_validated() {
    let result = integration_host(true, Calls::default())
        .handle(
            call(
                "integrations.read",
                vec![
                    ("service", s("notion")),
                    ("operation", s("search")),
                    ("arguments", obj([("bogus", JsonValue::Number(1.0))])),
                ],
            ),
            agent(),
        )
        .await;
    assert!(result.is_error);
}

#[tokio::test]
async fn test_perry_create_list_schedule() {
    let f = fixture();
    let store = PerryStore::new(&f.root);
    let opened: Arc<Mutex<Option<String>>> = Arc::default();
    let sink = opened.clone();
    let host = PerryToolHost::new(perry_tool_executors(
        store.clone(),
        Some(Arc::new(move |page| {
            *sink.lock().unwrap() = page;
            Box::pin(async {})
        })),
    ));

    let created =
        host.handle(call("perry.createPerry", vec![("job", s("clean my Desktop every morning"))]), agent()).await;
    assert!(!created.is_error);
    let created_json = parse(&created);
    assert_eq!(created_json.at("name").str(), Some("Tidy Desk"));

    let listed = host.handle(call("perry.list", vec![]), agent()).await;
    assert_eq!(parse(&listed).at("perrys").arr().map(Vec::len), Some(1));

    let id = created_json.at("id").str().unwrap().to_owned();
    let scheduled = host
        .handle(
            call(
                "perry.schedule",
                vec![
                    ("perry", s(&id)),
                    ("kind", s("daily")),
                    ("hour", JsonValue::Number(9.0)),
                    ("minute", JsonValue::Number(0.0)),
                ],
            ),
            agent(),
        )
        .await;
    assert!(!scheduled.is_error);
    assert_eq!(
        store.list().first().and_then(|perry| perry.schedule.as_ref()).map(|schedule| schedule.kind),
        Some(ScheduleKind::Daily { hour: 9, minute: 0 })
    );

    let cleared = host.handle(call("perry.schedule", vec![("perry", s(&id)), ("kind", s("off"))]), agent()).await;
    assert!(!cleared.is_error);
    assert!(store.list().first().and_then(|perry| perry.schedule.clone()).is_none());

    let opened_result = host.handle(call("perry.settings.open", vec![("page", s("perrys"))]), agent()).await;
    assert!(!opened_result.is_error);
    assert_eq!(opened.lock().unwrap().as_deref(), Some("perrys"));
}

#[tokio::test]
async fn test_perry_schedule_rejects_unknown_perry() {
    let f = fixture();
    let host = PerryToolHost::new(perry_tool_executors(PerryStore::new(&f.root), None));
    let result = host
        .handle(
            call(
                "perry.schedule",
                vec![("perry", s("Nobody")), ("kind", s("daily")), ("hour", JsonValue::Number(9.0))],
            ),
            agent(),
        )
        .await;
    assert!(result.is_error);
}

#[tokio::test]
async fn test_settings_open_without_handler_fails() {
    let f = fixture();
    let host = PerryToolHost::new(perry_tool_executors(PerryStore::new(&f.root), None));
    assert!(host.handle(call("perry.settings.open", vec![]), agent()).await.is_error);
}

#[tokio::test]
async fn test_perry_schedule_refuses_an_hour_too_large_for_an_integer() {
    let f = fixture();
    let store = PerryStore::new(&f.root);
    let host = PerryToolHost::new(perry_tool_executors(store.clone(), None));
    let created =
        host.handle(call("perry.createPerry", vec![("job", s("clean my Desktop every morning"))]), agent()).await;
    let id = parse(&created).at("id").str().unwrap().to_owned();
    let result = host
        .handle(
            call("perry.schedule", vec![("perry", s(&id)), ("kind", s("daily")), ("hour", JsonValue::Number(1e300))]),
            agent(),
        )
        .await;
    assert!(result.is_error);
    assert!(store.list().first().and_then(|perry| perry.schedule.clone()).is_none());
}
