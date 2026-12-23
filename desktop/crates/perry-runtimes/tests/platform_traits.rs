use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_platform::child_process::testing::{ScriptedProcess, ScriptedProcessLauncher};
use perry_platform::child_process::{ProcessLauncher, SignalTarget, StopSignal};
use perry_platform::identity::testing::MemoryAnchoredFileSystem;
use perry_platform::identity::{AnchoredFileSystem, FileKind};
use perry_runtimes::cli_runtime::{DEFAULT_MAXIMUM_OUTPUT_BYTES, ProcessProfile, run_process_with, stop_process};
use perry_runtimes::execution_approval_grant::GrantScope;
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionEffect, WorkspaceFileRuntime};
use perry_runtimes::workspace_path::PathStyle;
use perry_runtimes::{CancellationToken, RuntimeError};

fn memory_workspace() -> (MemoryAnchoredFileSystem, WorkspaceFileRuntime) {
    let file_system = MemoryAnchoredFileSystem::default();
    file_system.create_dir_all(Path::new("/ws/.trash")).unwrap();
    let runtime = WorkspaceFileRuntime::with_file_system(
        &FileUrl::from_path("/ws", true),
        &FileUrl::from_path("/ws/.trash", true),
        Arc::new(file_system.clone()),
        PathStyle::Posix,
    );
    (file_system, runtime)
}

fn transform(command: FileTransform, postcondition: Postcondition) -> ExecutionPlan {
    let action = ExecutableAction::new(
        "step",
        "Step",
        ApprovalScope::Action,
        Operation::Transform { workspace: FileUrl::from_path("/ws", true), command },
        postcondition,
    )
    .unwrap();
    ExecutionPlan::new(TaskId::new("memory"), "Memory", vec![action], [ExecutionScope::WorkspaceWrite]).unwrap()
}

async fn run(
    runtime: &WorkspaceFileRuntime,
    plan: &ExecutionPlan,
) -> Result<WorkspaceFileExecutionEffect, RuntimeError> {
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(plan, GrantScope::Action(ActionId::new("step"))).unwrap();
    let receipt = runtime
        .execute_with_registry(plan, &ActionId::new("step"), grant.id, &registry, &CancellationToken::new())
        .await?;
    Ok(receipt.effect)
}

#[test]
fn memory_file_system_never_reuses_an_identity() {
    let file_system = MemoryAnchoredFileSystem::default();
    file_system.create_dir_all(Path::new("/ws")).unwrap();
    file_system.write(Path::new("/ws/a"), b"one").unwrap();
    let first = file_system.identity(Path::new("/ws/a")).unwrap();
    file_system.remove(Path::new("/ws/a")).unwrap();
    file_system.write(Path::new("/ws/a"), b"two").unwrap();
    let second = file_system.identity(Path::new("/ws/a")).unwrap();
    assert_eq!(first.kind, FileKind::File);
    assert!(!first.same_file(&second));
}

#[test]
fn memory_directory_refuses_links_existing_names_and_overwrites() {
    let file_system = MemoryAnchoredFileSystem::default();
    file_system.create_dir_all(Path::new("/ws/inner")).unwrap();
    file_system.create_dir_all(Path::new("/outside")).unwrap();
    file_system.symlink(Path::new("/ws/link"), Path::new("/outside")).unwrap();
    file_system.write(Path::new("/ws/existing"), b"keep").unwrap();
    let (root, names) = file_system.open_root(Path::new("/ws")).unwrap();
    let mut directory = root;
    for name in names {
        directory = directory.open_directory(&name).unwrap();
    }

    assert_eq!(directory.identity_at("link").unwrap().kind, FileKind::Link);
    assert!(directory.open_directory("link").is_err());
    assert!(directory.create_file("existing").is_err());
    assert!(directory.create_file("../escape").is_err());
    assert!(directory.create_file("a/b").is_err());
    directory.create_file("new").unwrap();
    let inner = directory.open_directory("inner").unwrap();
    assert!(directory.rename_exclusive("new", directory.as_ref(), "existing").is_err());
    directory.rename_exclusive("new", inner.as_ref(), "moved").unwrap();
    assert_eq!(file_system.read(Path::new("/ws/existing")).unwrap(), b"keep");
    assert!(file_system.exists(Path::new("/ws/inner/moved")));
    assert!(!file_system.exists(Path::new("/ws/new")));
}

#[tokio::test]
async fn workspace_runtime_runs_every_transform_against_the_memory_file_system() {
    let (file_system, runtime) = memory_workspace();

    let created = run(
        &runtime,
        &transform(
            FileTransform::CreateUtf8File { path: "notes.txt".into(), contents: "hello".into() },
            Postcondition::FileContents("hello".into()),
        ),
    )
    .await
    .unwrap();
    assert_eq!(created, WorkspaceFileExecutionEffect::CreatedFile { path: "notes.txt".into(), byte_count: 5 });
    assert_eq!(file_system.read(Path::new("/ws/notes.txt")).unwrap(), b"hello");

    let identity = file_system.identity(Path::new("/ws/notes.txt")).unwrap();
    let renamed = run(
        &runtime,
        &transform(
            FileTransform::Rename { path: "notes.txt".into(), destination: "final.txt".into() },
            Postcondition::RenamedItem { device: identity.device, inode: identity.inode },
        ),
    )
    .await
    .unwrap();
    assert!(matches!(renamed, WorkspaceFileExecutionEffect::Renamed { .. }));
    assert!(file_system.exists(Path::new("/ws/final.txt")));

    let trashed = run(
        &runtime,
        &transform(
            FileTransform::MoveToTrash { path: "final.txt".into() },
            Postcondition::TrashedItem { device: identity.device, inode: identity.inode },
        ),
    )
    .await
    .unwrap();
    let WorkspaceFileExecutionEffect::Trashed { entry_name, .. } = trashed else { panic!("expected a trash receipt") };
    assert!(file_system.exists(&Path::new("/ws/.trash").join(&entry_name)));
    assert!(!file_system.exists(Path::new("/ws/final.txt")));

    let restored = run(
        &runtime,
        &transform(
            FileTransform::RestoreFromTrash { entry_name: entry_name.clone(), destination: "back.txt".into() },
            Postcondition::RenamedItem { device: identity.device, inode: identity.inode },
        ),
    )
    .await
    .unwrap();
    assert!(matches!(restored, WorkspaceFileExecutionEffect::Restored { .. }));
    assert_eq!(file_system.read(Path::new("/ws/back.txt")).unwrap(), b"hello");

    let directory = run(
        &runtime,
        &transform(FileTransform::CreateDirectory { path: "reports".into() }, Postcondition::DirectoryExists),
    )
    .await
    .unwrap();
    assert_eq!(directory, WorkspaceFileExecutionEffect::CreatedDirectory { path: "reports".into() });
    assert_eq!(file_system.identity(Path::new("/ws/reports")).unwrap().kind, FileKind::Directory);
}

#[tokio::test]
async fn workspace_runtime_refuses_a_link_inside_the_memory_workspace() {
    let (file_system, runtime) = memory_workspace();
    file_system.create_dir_all(Path::new("/outside")).unwrap();
    file_system.symlink(Path::new("/ws/link"), Path::new("/outside")).unwrap();

    let result = run(
        &runtime,
        &transform(
            FileTransform::CreateUtf8File { path: "link/escaped.txt".into(), contents: "x".into() },
            Postcondition::FileContents("x".into()),
        ),
    )
    .await;

    assert!(matches!(result, Err(RuntimeError::Execution(_))), "{result:?}");
    assert!(!file_system.exists(Path::new("/outside/escaped.txt")));
}

#[tokio::test]
async fn scripted_launcher_returns_output_and_passes_only_the_filtered_environment() {
    let launcher = ScriptedProcessLauncher::new([ScriptedProcess {
        stdout: b"out".to_vec(),
        stderr: b"err".to_vec(),
        exit_code: 3,
        runs_until_signalled: false,
    }]);
    let output = run_process_with(
        &launcher,
        Path::new("/bin/tool"),
        &["a".into(), "b c".into()],
        5.0,
        Some(Path::new("/work")),
        &ProcessProfile::Standard,
        DEFAULT_MAXIMUM_OUTPUT_BYTES,
        &CancellationToken::new(),
    )
    .await
    .unwrap();

    assert_eq!((output.exit_code, output.stdout.as_str(), output.stderr.as_str()), (3, "out", "err"));
    let requests = launcher.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].arguments, ["a", "b c"]);
    assert_eq!(requests[0].working_directory.as_deref(), Some(Path::new("/work")));
    assert_eq!(requests[0].environment.get("DISABLE_AUTOUPDATER").map(String::as_str), Some("1"));
    assert!(requests[0].environment.keys().all(|key| !key.contains("API_KEY") && !key.contains("SECRET")));
}

#[tokio::test]
async fn scripted_process_that_never_exits_is_stopped_at_the_deadline() {
    let launcher = ScriptedProcessLauncher::new([ScriptedProcess { runs_until_signalled: true, ..Default::default() }]);
    let started = Instant::now();
    let result = run_process_with(
        &launcher,
        Path::new("/bin/tool"),
        &[],
        0.05,
        None,
        &ProcessProfile::Standard,
        DEFAULT_MAXIMUM_OUTPUT_BYTES,
        &CancellationToken::new(),
    )
    .await;
    match result {
        Err(RuntimeError::Execution(error)) => assert_eq!(error.message, "CLI execution exceeded its timeout"),
        other => panic!("expected a timeout, got {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn stop_process_asks_the_group_first_and_kills_only_what_is_left() {
    let launcher = ScriptedProcessLauncher::new([ScriptedProcess { runs_until_signalled: true, ..Default::default() }]);
    let child = launcher
        .launch(&perry_platform::child_process::LaunchRequest {
            executable: "/bin/tool".into(),
            arguments: vec![],
            working_directory: None,
            environment: Default::default(),
        })
        .unwrap();
    let group = child.group();
    let mut sent = Vec::new();
    stop_process(child.as_ref(), group, &mut |target, signal| {
        sent.push((target, signal));
        child.send(target, signal)
    })
    .unwrap();

    assert_eq!(sent, [(SignalTarget::Group(group.unwrap()), StopSignal::Terminate)]);
    assert!(!child.is_running());
}
