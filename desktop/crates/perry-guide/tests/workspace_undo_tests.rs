use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_core::action_policy::ActionId;
use perry_guide::task_coordinator::TaskCoordinator;
use perry_guide::workspace_run_journal::WorkspaceRunJournal;
use perry_guide::workspace_undo::{WorkspaceUndoEngine, WorkspaceUndoError};
use perry_platform::identity::{AnchoredFileSystem, Directory, FileIdentity, SystemAnchoredFileSystem};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionEffect, WorkspaceFileExecutionReceipt};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Fixture {
    root: tempfile::TempDir,
    workspace: PathBuf,
    trash: PathBuf,
    store: PathBuf,
    engine: WorkspaceUndoEngine,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join(format!("perry-undo-ws-{}", Uuid::new_v4()));
        let trash = root.path().join(format!("perry-undo-trash-{}", Uuid::new_v4()));
        let store = root.path().join(format!("perry-undo-store-{}", Uuid::new_v4()));
        for directory in [&workspace, &trash, &store] {
            std::fs::create_dir_all(directory).unwrap();
        }
        let engine = WorkspaceUndoEngine::new(&workspace, Some(&trash));
        Self { root, workspace, trash, store, engine }
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.workspace.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    fn inverse(&self, receipts: &[WorkspaceFileExecutionReceipt]) -> Result<(), WorkspaceUndoError> {
        self.engine.inverse_plan(receipts, "undo", None).map(|_| ())
    }

    async fn run_inverse_plan(&self, receipts: &[WorkspaceFileExecutionReceipt]) {
        let plan = self.engine.inverse_plan(receipts, "Undo the task", None).unwrap();
        let journal = WorkspaceRunJournal::new(
            plan.clone(),
            &FileUrl::from_native(&self.workspace, true),
            Arc::new(TaskCoordinator::in_directory(&self.store)),
            Some(&FileUrl::from_native(&self.trash, true)),
        );
        for action in plan.actions() {
            journal.perform(action, &CancellationToken::new()).await.unwrap();
        }
    }
}

fn receipt(effect: WorkspaceFileExecutionEffect) -> WorkspaceFileExecutionReceipt {
    WorkspaceFileExecutionReceipt::new(Uuid::new_v4(), ActionId::new("a1"), "d".into(), effect)
}

fn identity(path: &Path) -> (u64, u64) {
    let identity = SystemAnchoredFileSystem.identity(path).unwrap();
    (identity.device, identity.inode)
}

fn renamed(source: &str, destination: &str, device: u64, inode: u64) -> WorkspaceFileExecutionEffect {
    WorkspaceFileExecutionEffect::Renamed { source: source.into(), destination: destination.into(), device, inode }
}

fn trashed(source: &str, entry_name: &str, device: u64, inode: u64) -> WorkspaceFileExecutionEffect {
    WorkspaceFileExecutionEffect::Trashed { source: source.into(), entry_name: entry_name.into(), device, inode }
}

fn created_file(path: &str, byte_count: i64) -> WorkspaceFileExecutionEffect {
    WorkspaceFileExecutionEffect::CreatedFile { path: path.into(), byte_count }
}

fn created_directory(path: &str) -> WorkspaceFileExecutionEffect {
    WorkspaceFileExecutionEffect::CreatedDirectory { path: path.into() }
}

fn legacy(path: &str, byte_count: i64) -> WorkspaceFileExecutionEffect {
    WorkspaceFileExecutionEffect::Legacy { path: path.into(), byte_count }
}

fn assert_conflicted(result: Result<(), WorkspaceUndoError>) {
    assert!(matches!(result, Err(WorkspaceUndoError::Conflicted(_))), "expected conflict, got {result:?}");
}

fn assert_not_undoable(result: Result<(), WorkspaceUndoError>) {
    assert!(matches!(result, Err(WorkspaceUndoError::NotUndoable(_))), "expected notUndoable, got {result:?}");
}

#[tokio::test]
async fn test_rename_inverse_restores_original_name() {
    let fixture = Fixture::new();
    let original = fixture.write("a.txt", "hello");
    let moved = fixture.workspace.join("b.txt");
    let (device, inode) = identity(&original);
    std::fs::rename(&original, &moved).unwrap();

    fixture.run_inverse_plan(&[receipt(renamed("a.txt", "b.txt", device, inode))]).await;

    assert!(fixture.workspace.join("a.txt").exists());
    assert!(!moved.exists());
    assert_eq!(identity(&fixture.workspace.join("a.txt")), (device, inode));
}

#[test]
fn test_rename_inverse_conflicts_when_item_was_replaced() {
    let fixture = Fixture::new();
    let original = fixture.write("a.txt", "hello");
    let moved = fixture.workspace.join("b.txt");
    let (device, inode) = identity(&original);
    std::fs::rename(&original, &moved).unwrap();
    std::fs::remove_file(&moved).unwrap();
    fixture.write("b.txt", "user edits");

    assert_conflicted(fixture.inverse(&[receipt(renamed("a.txt", "b.txt", device, inode))]));
    assert!(moved.exists(), "undo must not touch the replacement");
}

#[test]
fn test_rename_inverse_conflicts_when_original_name_occupied() {
    let fixture = Fixture::new();
    let original = fixture.write("a.txt", "hello");
    let moved = fixture.workspace.join("b.txt");
    let (device, inode) = identity(&original);
    std::fs::rename(&original, &moved).unwrap();
    fixture.write("a.txt", "new file using the old name");

    assert_conflicted(fixture.inverse(&[receipt(renamed("a.txt", "b.txt", device, inode))]));
    assert!(moved.exists());
}

#[tokio::test]
async fn test_trash_inverse_restores_entry() {
    let fixture = Fixture::new();
    let file = fixture.write("gone.txt", "hello");
    let (device, inode) = identity(&file);
    let entry = fixture.trash.join("Perry-entry");
    std::fs::rename(&file, &entry).unwrap();

    fixture.run_inverse_plan(&[receipt(trashed("gone.txt", "Perry-entry", device, inode))]).await;

    assert!(fixture.workspace.join("gone.txt").exists());
    assert!(!entry.exists());
    assert_eq!(identity(&fixture.workspace.join("gone.txt")), (device, inode));
}

#[test]
fn test_trash_inverse_conflicts_when_entry_is_gone() {
    let fixture = Fixture::new();
    assert_conflicted(fixture.inverse(&[receipt(trashed("gone.txt", "Perry-missing", 1, 2))]));
}

#[tokio::test]
async fn test_created_file_inverse_moves_unchanged_file_to_trash() {
    let fixture = Fixture::new();
    let file = fixture.write("made.txt", "hello");

    fixture.run_inverse_plan(&[receipt(created_file("made.txt", 5))]).await;

    assert!(!file.exists());
}

#[test]
fn test_created_file_inverse_conflicts_when_file_changed() {
    let fixture = Fixture::new();
    fixture.write("made.txt", "the user edited this");

    assert_conflicted(fixture.inverse(&[receipt(created_file("made.txt", 5))]));
    assert!(fixture.workspace.join("made.txt").exists());
}

#[tokio::test]
async fn test_created_directory_inverse_removes_empty_directory() {
    let fixture = Fixture::new();
    let directory = fixture.workspace.join("newdir");
    std::fs::create_dir(&directory).unwrap();

    fixture.run_inverse_plan(&[receipt(created_directory("newdir"))]).await;

    assert!(!directory.exists());
}

#[test]
fn test_created_directory_inverse_conflicts_when_no_longer_empty() {
    let fixture = Fixture::new();
    let directory = fixture.workspace.join("newdir");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(directory.join("note.txt"), "user file").unwrap();

    assert_conflicted(fixture.inverse(&[receipt(created_directory("newdir"))]));
    assert!(directory.exists());
}

#[tokio::test]
async fn test_undo_removes_a_folder_and_the_file_made_inside_it() {
    let fixture = Fixture::new();
    let folder = fixture.workspace.join("reports");
    std::fs::create_dir(&folder).unwrap();
    let file = fixture.write("reports/q3.txt", "hello");

    fixture
        .run_inverse_plan(&[receipt(created_directory("reports")), receipt(created_file("reports/q3.txt", 5))])
        .await;

    assert!(!file.exists());
    assert!(!folder.exists());
}

#[tokio::test]
async fn test_undo_reverses_a_rename_of_a_rename() {
    let fixture = Fixture::new();
    let last = fixture.write("c.txt", "hello");
    let (device, inode) = identity(&last);

    fixture
        .run_inverse_plan(&[
            receipt(renamed("a.txt", "b.txt", device, inode)),
            receipt(renamed("b.txt", "c.txt", device, inode)),
        ])
        .await;

    assert!(fixture.workspace.join("a.txt").exists());
    assert!(!last.exists());
}

#[test]
fn test_legacy_effect_is_not_undoable() {
    let fixture = Fixture::new();
    assert_eq!(fixture.engine.inverse_description(&receipt(legacy("x", 1))), None);
    assert_not_undoable(fixture.inverse(&[receipt(legacy("x", 1))]));
}

#[test]
fn test_traversal_path_is_rejected_before_any_filesystem_touch() {
    let fixture = Fixture::new();
    let outside = fixture.root.path().join("escape.txt");
    std::fs::write(&outside, "x").unwrap();

    assert_not_undoable(fixture.inverse(&[receipt(created_file("../escape.txt", 1))]));
    assert!(outside.exists());
}

#[test]
fn test_undoable_descriptions_only_list_real_inverses() {
    let fixture = Fixture::new();
    let engine = &fixture.engine;
    assert!(engine.inverse_description(&receipt(created_file("a", 1))).is_some());
    assert!(engine.inverse_description(&receipt(created_directory("d"))).is_some());
    assert!(engine.inverse_description(&receipt(renamed("a", "b", 1, 2))).is_some());
    assert!(engine.inverse_description(&receipt(trashed("a", "e", 1, 2))).is_some());
    assert!(engine.inverse_description(&receipt(legacy("a", 1))).is_none());
}

fn symlink_directory(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
    }
}

#[test]
fn receipt_path_through_a_linked_folder_conflicts() {
    let fixture = Fixture::new();
    let outside = fixture.root.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("b.txt"), "outside").unwrap();
    let (device, inode) = identity(&outside.join("b.txt"));
    symlink_directory(&fixture.workspace.join("linked"), &outside);

    assert_conflicted(fixture.inverse(&[receipt(renamed("linked/a.txt", "linked/b.txt", device, inode))]));
    assert_conflicted(fixture.inverse(&[receipt(created_file("linked/b.txt", 7))]));
    assert!(outside.join("b.txt").exists());
    assert!(!outside.join("a.txt").exists());
}

#[test]
fn trash_entry_that_is_a_link_conflicts() {
    let fixture = Fixture::new();
    let outside = fixture.root.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let (device, inode) = identity(&outside);
    symlink_directory(&fixture.trash.join("Perry-entry"), &outside);

    assert_conflicted(fixture.inverse(&[receipt(trashed("gone", "Perry-entry", device, inode))]));
    assert!(!fixture.workspace.join("gone").exists());
}

struct Redirecting {
    from: PathBuf,
    to: PathBuf,
}

impl AnchoredFileSystem for Redirecting {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemAnchoredFileSystem.identity(path)
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        if path == self.from { self.to.clone() } else { SystemAnchoredFileSystem.resolve(path) }
    }

    fn open_root(&self, path: &Path) -> std::io::Result<(Box<dyn Directory>, Vec<String>)> {
        SystemAnchoredFileSystem.open_root(path)
    }

    fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
        SystemAnchoredFileSystem.create_dir_all(path)
    }
}

#[test]
fn trash_entry_that_resolves_outside_the_trash_conflicts_whatever_its_kind() {
    let fixture = Fixture::new();
    let entry = fixture.trash.join("Perry-entry");
    std::fs::write(&entry, "hello").unwrap();
    let (device, inode) = identity(&entry);
    let resolved_trash = SystemAnchoredFileSystem.resolve(&fixture.trash);
    let files = Redirecting { from: resolved_trash.join("Perry-entry"), to: fixture.root.path().join("elsewhere") };
    let engine = WorkspaceUndoEngine::with_file_system(&fixture.workspace, Some(&fixture.trash), Arc::new(files));
    let effect = trashed("gone.txt", "Perry-entry", device, inode);

    assert!(fixture.inverse(&[receipt(effect.clone())]).is_ok());
    let result = engine.inverse_plan(&[receipt(effect)], "undo", None).map(|_| ());
    assert_conflicted(result);
}

#[test]
fn receipt_path_that_resolves_outside_the_workspace_conflicts_whatever_its_kind() {
    let fixture = Fixture::new();
    let file = fixture.write("made.txt", "hello");
    let resolved = SystemAnchoredFileSystem.resolve(&file);
    let files = Redirecting { from: resolved, to: fixture.root.path().join("elsewhere.txt") };
    let engine = WorkspaceUndoEngine::with_file_system(&fixture.workspace, Some(&fixture.trash), Arc::new(files));
    let effect = created_file("made.txt", 5);

    assert!(fixture.inverse(&[receipt(effect.clone())]).is_ok());
    assert_conflicted(engine.inverse_plan(&[receipt(effect)], "undo", None).map(|_| ()));
}

#[test]
fn windows_path_syntax_in_a_receipt_is_not_undoable() {
    let fixture = Fixture::new();
    let names = [r"a\..\..\x.txt", r"C:x.txt", r"report.txt:stream"];
    for name in names {
        let result = fixture.inverse(&[receipt(created_file(name, 1))]);
        if cfg!(windows) {
            assert_not_undoable(result);
        } else {
            assert!(!matches!(result, Err(WorkspaceUndoError::NotUndoable(_))), "{name}: {result:?}");
        }
    }
}

#[test]
fn renamed_item_that_is_now_a_link_conflicts_even_with_the_links_own_identity() {
    let fixture = Fixture::new();
    let inner = fixture.workspace.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let link = fixture.workspace.join("b");
    symlink_directory(&link, &inner);
    let (device, inode) = identity(&link);
    let resolved_link = SystemAnchoredFileSystem.resolve(&fixture.workspace).join("b");
    let files = Redirecting { from: resolved_link.clone(), to: resolved_link };
    let engine = WorkspaceUndoEngine::with_file_system(&fixture.workspace, Some(&fixture.trash), Arc::new(files));
    let effect = renamed("a", "b", device, inode);

    assert_conflicted(fixture.inverse(&[receipt(effect.clone())]));
    assert_conflicted(engine.inverse_plan(&[receipt(effect)], "undo", None).map(|_| ()));
    assert!(std::fs::symlink_metadata(&link).is_ok());
    assert!(!fixture.workspace.join("a").exists());
}
