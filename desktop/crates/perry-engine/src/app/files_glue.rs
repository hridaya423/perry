use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use perry_contract::event::ShellEvent;
use perry_contract::state::home::{FileItem, FilePile, Selection};

use super::Engine;

const WORK_FOLDER_LABEL: &str = "Made by Perry";

fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(path),
    }
}

fn files_in(root: &Path) -> Vec<FileItem> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut files: Vec<FileItem> = entries
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            if metadata.is_dir() || is_hidden(&metadata) {
                return None;
            }
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(f64::MIN, |age| age.as_secs_f64());
            Some(FileItem {
                name: entry.file_name().to_string_lossy().into_owned(),
                path: entry.path().to_string_lossy().into_owned(),
                modified,
            })
        })
        .collect();
    files.sort_by(|a, b| b.modified.total_cmp(&a.modified));
    files
}

#[cfg(windows)]
fn is_hidden(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x2 != 0
}

#[cfg(not(windows))]
fn is_hidden(_: &std::fs::Metadata) -> bool {
    false
}

impl Engine {
    fn file_roots(&self) -> Vec<(String, PathBuf)> {
        let home = &self.inner.config.home_directory;
        let work = self
            .inner
            .config
            .support_directory
            .iter()
            .map(|support| (WORK_FOLDER_LABEL.to_owned(), support.join("workspace")));
        let helpers: Vec<(String, PathBuf)> = self
            .inner
            .home
            .model()
            .state()
            .perrys
            .iter()
            .filter_map(|perry| perry.folder_path.as_deref().map(|path| (perry.name.clone(), expand_tilde(path, home))))
            .collect();
        let mut seen = HashSet::new();
        work.chain(helpers)
            .filter(|(_, root)| seen.insert(std::path::absolute(root).unwrap_or_else(|_| root.clone())))
            .collect()
    }

    pub(super) fn list_files(&self) {
        let piles: Vec<FilePile> = self
            .file_roots()
            .into_iter()
            .map(|(label, root)| FilePile { label, files: files_in(&root), root: root.to_string_lossy().into_owned() })
            .collect();
        self.inner.home.model().update(|state| state.file_piles = piles);
    }

    fn listed_file(&self, path: &str) -> Option<PathBuf> {
        let model = self.inner.home.model();
        let listed = model
            .state()
            .file_piles
            .iter()
            .flat_map(|pile| &pile.files)
            .any(|file| Path::new(&file.path) == Path::new(path));
        listed.then(|| PathBuf::from(path))
    }

    pub(super) fn route_files(&self, event: &ShellEvent) -> bool {
        match event {
            ShellEvent::Select { selection: Some(Selection::Files) } => {
                self.list_files();
                return false;
            }
            ShellEvent::ListFiles => self.list_files(),
            ShellEvent::OpenFile { path } => {
                if let Some(path) = self.listed_file(path) {
                    self.inner.shell.open_path(&path);
                }
            }
            ShellEvent::RevealFile { path } => {
                if let Some(path) = self.listed_file(path) {
                    self.inner.shell.reveal_path(&path);
                }
            }
            ShellEvent::OpenFilesFolder => {
                if let Some((_, root)) = self.file_roots().into_iter().next() {
                    if let Err(error) = std::fs::create_dir_all(&root) {
                        self.set_status(&format!("I couldn’t create {}. {error}", root.display()));
                        return true;
                    }
                    self.inner.shell.open_path(&root);
                }
            }
            _ => return false,
        }
        true
    }
}
