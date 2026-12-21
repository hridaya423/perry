use std::path::{Path, PathBuf};

use perry_brain::tools::file_tools::LocalWorkspaceFiles;

struct Fixture {
    _temporary: tempfile::TempDir,
    outside: PathBuf,
    root: PathBuf,
    backend: LocalWorkspaceFiles,
}

fn fixture() -> Fixture {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("workspace");
    let outside = temporary.path().join("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let backend = LocalWorkspaceFiles::new(&root).unwrap();
    Fixture { _temporary: temporary, outside, root, backend }
}

#[cfg(unix)]
fn link_file(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_file(target: &Path, link: &Path) {
    std::os::windows::fs::symlink_file(target, link)
        .expect("creating a symbolic link (Windows needs Developer Mode or an elevated session)");
}

#[cfg(unix)]
fn link_directory(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_directory(target: &Path, link: &Path) {
    std::os::windows::fs::symlink_dir(target, link)
        .expect("creating a symbolic link (Windows needs Developer Mode or an elevated session)");
}

#[test]
fn test_a_path_that_leaves_the_workspace_is_refused_even_when_it_leads_back_in() {
    let f = fixture();
    f.backend.write("notes.txt", "inside").unwrap();
    link_file(&f.root.join("notes.txt"), &f.outside.join("back-in.txt"));
    let error = f.backend.read("../outside/back-in.txt", 100).unwrap_err();
    assert_eq!(error.to_string(), "path escapes the workspace: ../outside/back-in.txt");
    assert!(f.backend.move_item("../outside/back-in.txt", "moved.txt").is_err());
    assert!(f.outside.join("back-in.txt").symlink_metadata().is_ok());
}

#[test]
fn test_writing_through_a_linked_folder_never_creates_a_file_outside() {
    let f = fixture();
    link_directory(&f.outside, &f.root.join("linked"));
    let error = f.backend.write("linked/escaped.txt", "x").unwrap_err();
    assert_eq!(error.to_string(), "path escapes the workspace: linked/escaped.txt");
    assert!(f.backend.overwrite("linked/escaped.txt", "x").is_err());
    f.backend.write("kept.txt", "x").unwrap();
    assert!(f.backend.move_item("kept.txt", "linked/moved.txt").is_err());
    assert!(!f.outside.join("escaped.txt").exists());
    assert!(!f.outside.join("moved.txt").exists());
}

#[test]
fn test_write_refuses_an_existing_file_and_names_the_overwrite_tool() {
    let f = fixture();
    f.backend.write("a.txt", "first").unwrap();
    let error = f.backend.write("a.txt", "second").unwrap_err();
    assert_eq!(error.to_string(), "already exists: a.txt — use files.overwrite");
    assert_eq!(f.backend.read("a.txt", 100).unwrap().0, "first");
}

#[test]
fn test_move_never_replaces_an_existing_file() {
    let f = fixture();
    f.backend.write("draft.txt", "draft").unwrap();
    f.backend.write("final.txt", "final").unwrap();
    let error = f.backend.move_item("draft.txt", "final.txt").unwrap_err();
    assert_eq!(error.to_string(), "destination exists: final.txt");
    assert_eq!(f.backend.read("final.txt", 100).unwrap().0, "final");
    assert_eq!(f.backend.read("draft.txt", 100).unwrap().0, "draft");
}

#[test]
fn test_trash_refuses_what_is_already_in_the_trash() {
    let f = fixture();
    f.backend.write("old.txt", "x").unwrap();
    let trashed = f.backend.trash("old.txt").unwrap();
    let error = f.backend.trash(&trashed).unwrap_err();
    assert_eq!(error.to_string(), format!("already in trash: {trashed}"));
    assert_eq!(f.backend.trash(".trash").unwrap_err().to_string(), "already in trash: .trash");
    assert!(f.root.join(&trashed).exists());
}

#[test]
fn test_writes_larger_than_the_cap_are_refused_before_touching_disk() {
    let f = fixture();
    let too_big = "x".repeat(LocalWorkspaceFiles::MAXIMUM_WRITE_BYTES + 1);
    assert_eq!(f.backend.write("big.txt", &too_big).unwrap_err().to_string(), "contents exceed 8388608 bytes");
    assert!(!f.root.join("big.txt").exists());
    assert_eq!(f.backend.overwrite("big.txt", &too_big).unwrap_err().to_string(), "contents exceed 8388608 bytes");
    assert!(!f.root.join("big.txt").exists());
    f.backend.write("fits.txt", &too_big[1..]).unwrap();
}
