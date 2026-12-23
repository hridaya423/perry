use std::path::{Path, PathBuf};

use perry_platform::identity::{AnchoredFileSystem, Directory, FileKind, SystemAnchoredFileSystem};

fn link_directory(link: &Path, target: &Path) {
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

fn resolved_temp() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = SystemAnchoredFileSystem.resolve(temp.path());
    (temp, root)
}

fn open(path: &Path) -> Box<dyn Directory> {
    let (mut directory, names) = SystemAnchoredFileSystem.open_root(path).unwrap();
    for name in names {
        directory = directory.open_directory(&name).unwrap();
    }
    directory
}

#[test]
fn entry_names_that_leave_the_directory_are_refused() {
    let (_temp, root) = resolved_temp();
    std::fs::create_dir(root.join("inner")).unwrap();
    let inner = open(&root.join("inner"));
    for name in ["..", ".", "", "a/b", "a\0b"] {
        assert!(inner.open_directory(name).is_err(), "open_directory({name:?})");
        assert!(inner.identity_at(name).is_err(), "identity_at({name:?})");
        assert!(inner.create_file(name).is_err(), "create_file({name:?})");
        assert!(inner.create_directory(name).is_err(), "create_directory({name:?})");
    }
    let parent = open(&root);
    assert!(parent.rename_exclusive("inner", inner.as_ref(), "..").is_err());
    assert!(parent.rename_exclusive("..", inner.as_ref(), "moved").is_err());
    assert!(root.join("inner").is_dir());
}

#[test]
#[cfg(windows)]
fn windows_path_syntax_in_an_entry_name_is_refused() {
    let (_temp, root) = resolved_temp();
    std::fs::create_dir(root.join("a")).unwrap();
    let directory = open(&root);
    for name in [r"a\b", "a:b", r"a\..\b"] {
        assert!(directory.create_file(name).is_err(), "create_file({name:?})");
        assert!(directory.create_directory(name).is_err(), "create_directory({name:?})");
        assert!(directory.open_directory(name).is_err(), "open_directory({name:?})");
    }
    assert_eq!(std::fs::read_dir(root.join("a")).unwrap().count(), 0);
}

#[test]
fn a_root_path_with_dot_components_is_refused() {
    let (_temp, root) = resolved_temp();
    std::fs::create_dir_all(root.join("a").join("b")).unwrap();
    for path in [root.join("a").join("..").join("a"), root.join("a").join("b").join("..")] {
        assert!(SystemAnchoredFileSystem.open_root(&path).is_err(), "{}", path.display());
    }
    assert!(SystemAnchoredFileSystem.open_root(&root.join("a").join("b")).is_ok());
}

#[test]
fn identity_of_a_link_is_the_link_itself() {
    let (_temp, root) = resolved_temp();
    let target = root.join("target");
    std::fs::create_dir(&target).unwrap();
    let link = root.join("link");
    link_directory(&link, &target);

    let of_link = SystemAnchoredFileSystem.identity(&link).unwrap();
    let of_target = SystemAnchoredFileSystem.identity(&target).unwrap();
    assert_eq!(of_link.kind, FileKind::Link);
    assert_eq!(of_target.kind, FileKind::Directory);
    assert!(!of_link.same_file(&of_target));
    assert_eq!(open(&root).identity_at("link").unwrap(), of_link);
    assert!(open(&root).open_directory("link").is_err());
}
