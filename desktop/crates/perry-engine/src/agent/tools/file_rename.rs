//! Plan section 8 decision 8: `ui.setValue` on a file's name in File Explorer or a Linux file
//! manager renames the file with a file system rename, as `CuaDriverClient.renamedInFinder`
//! does through Finder on the Mac. The window title names the folder it shows.

use std::path::{Path, PathBuf};

const FILE_MANAGERS: [&str; 8] =
    ["explorer.exe", "org.gnome.nautilus", "nautilus", "org.kde.dolphin", "nemo", "thunar", "pcmanfm", "caja"];

/// Whether `app_id` is the system file manager.
pub fn is_file_manager(app_id: &str) -> bool {
    let id = app_id.trim_end_matches(".desktop").to_ascii_lowercase();
    FILE_MANAGERS.contains(&id.as_str())
}

/// The folders a file manager window may show by name: the Desktop, the home folder's own
/// folders, and the home folder itself.
pub fn known_folders(home: &Path) -> Vec<PathBuf> {
    let mut folders = vec![home.join("Desktop"), home.join("OneDrive").join("Desktop")];
    if let Ok(dirs) = std::fs::read_to_string(home.join(".config").join("user-dirs.dirs")) {
        for line in dirs.lines() {
            if let Some(value) = line.strip_prefix("XDG_DESKTOP_DIR=") {
                let value = value.trim_matches('"').replace("$HOME", &home.to_string_lossy());
                folders.insert(0, PathBuf::from(value));
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(home) {
        folders.extend(entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()));
    }
    folders.push(home.to_path_buf());
    folders
}

fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\'])
}

/// Renames `name` to `new_name` in the folder the window titled `title` shows. `None` when no
/// known folder matches the title or holds `name`, so the worker sets the value itself.
pub fn rename(title: &str, folders: &[PathBuf], name: &str, new_name: &str) -> Option<Result<String, String>> {
    let new_name = new_name.trim();
    if !plain_name(name) {
        return None;
    }
    let folder = folders.iter().find(|folder| {
        let shown = folder.file_name().map(|shown| shown.to_string_lossy().into_owned());
        shown.as_deref() == Some(title.trim()) && folder.join(name).exists()
    })?;
    if !plain_name(new_name) {
        return Some(Err("A file name can’t contain a slash or be empty.".into()));
    }
    if name == new_name {
        return Some(Ok(format!("“{name}” already has that name.")));
    }
    let target = folder.join(new_name);
    if target.exists() && !name.eq_ignore_ascii_case(new_name) {
        return Some(Err(format!("“{new_name}” already exists there, so I left both files as they are.")));
    }
    Some(
        std::fs::rename(folder.join(name), &target)
            .map(|()| format!("Renamed “{name}” to “{new_name}”."))
            .map_err(|error| format!("The file manager didn’t rename it: {error}.")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_on_the_shown_folder_is_renamed_and_nothing_is_overwritten() {
        let home = tempfile::tempdir().unwrap();
        let desktop = home.path().join("Desktop");
        std::fs::create_dir_all(&desktop).unwrap();
        std::fs::write(desktop.join("draft.txt"), "a").unwrap();
        std::fs::write(desktop.join("taken.txt"), "b").unwrap();
        let folders = known_folders(home.path());

        assert_eq!(
            rename("Desktop", &folders, "draft.txt", "notes.txt"),
            Some(Ok("Renamed “draft.txt” to “notes.txt”.".into()))
        );
        assert!(desktop.join("notes.txt").exists() && !desktop.join("draft.txt").exists());
        assert!(matches!(rename("Desktop", &folders, "notes.txt", "taken.txt"), Some(Err(_))));
        assert_eq!(std::fs::read_to_string(desktop.join("taken.txt")).unwrap(), "b");
        assert!(matches!(rename("Desktop", &folders, "notes.txt", "../escape.txt"), Some(Err(_))));
        assert_eq!(rename("Downloads", &folders, "notes.txt", "x.txt"), None);
        assert_eq!(rename("Desktop", &folders, "missing.txt", "x.txt"), None);
    }

    #[test]
    fn only_file_managers_take_the_rename() {
        assert!(is_file_manager("explorer.exe") && is_file_manager("Explorer.EXE"));
        assert!(is_file_manager("org.gnome.Nautilus.desktop") && is_file_manager("org.kde.dolphin"));
        assert!(!is_file_manager("notepad.exe") && !is_file_manager("org.gnome.TextEditor"));
    }
}
