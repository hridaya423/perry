//! `WorkspaceUndo.swift`: plans the inverse of verified workspace file actions.
//!
//! Swift reads identities with `lstat`; this port reads them through perry-platform's
//! `AnchoredFileSystem`, which gives the same identity the workspace runtime recorded.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_platform::identity::{AnchoredFileSystem, FileIdentity, FileKind, SystemAnchoredFileSystem};
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionEffect, WorkspaceFileExecutionReceipt};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceUndoError {
    NotUndoable(String),
    Conflicted(String),
    Failed(String),
}

impl fmt::Display for WorkspaceUndoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotUndoable(reason) | Self::Conflicted(reason) | Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for WorkspaceUndoError {}

fn conflicted(reason: impl Into<String>) -> WorkspaceUndoError {
    WorkspaceUndoError::Conflicted(reason.into())
}

fn not_undoable(reason: &str) -> WorkspaceUndoError {
    WorkspaceUndoError::NotUndoable(reason.into())
}

/// `standardizedFileURL`: removes `.` and resolves `..` lexically.
fn standardized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct Stat {
    identity: FileIdentity,
    size: u64,
}

struct PlannedState<'a> {
    files: &'a dyn AnchoredFileSystem,
    vacated: BTreeSet<PathBuf>,
    moved: BTreeMap<PathBuf, PathBuf>,
}

impl PlannedState<'_> {
    fn stat(&self, path: &Path) -> Option<Stat> {
        let real = match self.moved.get(path) {
            Some(moved) => moved.clone(),
            None if self.vacated.contains(path) => return None,
            None => path.to_path_buf(),
        };
        let identity = self.files.identity(&real).ok()?;
        let size = std::fs::symlink_metadata(&real).map(|metadata| metadata.len()).unwrap_or(0);
        Some(Stat { identity, size })
    }

    fn children(&self, path: &Path) -> BTreeSet<PathBuf> {
        let real = self.moved.get(path).cloned().unwrap_or_else(|| path.to_path_buf());
        let mut children: BTreeSet<PathBuf> = std::fs::read_dir(&real)
            .map(|entries| entries.flatten().map(|entry| path.join(entry.file_name())).collect())
            .unwrap_or_default();
        children.retain(|child| !self.vacated.contains(child));
        children.extend(self.moved.keys().filter(|key| key.parent() == Some(path)).cloned());
        children
    }

    fn vacate(&mut self, path: &Path) {
        self.vacated.insert(path.to_path_buf());
        self.moved.remove(path);
    }

    fn move_item(&mut self, real: PathBuf, path: &Path) {
        self.vacated.remove(path);
        self.moved.insert(path.to_path_buf(), real);
    }
}

pub struct WorkspaceUndoEngine {
    workspace_path: PathBuf,
    trash_path: PathBuf,
    files: Arc<dyn AnchoredFileSystem>,
}

impl WorkspaceUndoEngine {
    /// An engine whose Trash defaults to the workspace's `.trash` directory.
    pub fn new(workspace: &Path, trash: Option<&Path>) -> Self {
        Self::with_file_system(workspace, trash, Arc::new(SystemAnchoredFileSystem))
    }

    pub fn with_file_system(workspace: &Path, trash: Option<&Path>, files: Arc<dyn AnchoredFileSystem>) -> Self {
        let workspace_path = standardized(&files.resolve(&standardized(workspace)));
        let trash = trash.map_or_else(|| workspace_path.join(".trash"), Path::to_path_buf);
        let trash_path = standardized(&files.resolve(&standardized(&trash)));
        Self { workspace_path, trash_path, files }
    }

    pub fn inverse_description(&self, receipt: &WorkspaceFileExecutionReceipt) -> Option<String> {
        Some(match &receipt.effect {
            WorkspaceFileExecutionEffect::CreatedFile { path, .. } => {
                format!("Move the created file “{path}” to the workspace trash")
            }
            WorkspaceFileExecutionEffect::CreatedDirectory { path } => {
                format!("Move the empty directory “{path}” to the workspace trash")
            }
            WorkspaceFileExecutionEffect::Renamed { source, destination, .. } => {
                format!("Rename “{destination}” back to “{source}”")
            }
            WorkspaceFileExecutionEffect::Trashed { source, .. } => {
                format!("Restore “{source}” from the workspace trash")
            }
            WorkspaceFileExecutionEffect::Restored { source, .. } => {
                format!("Move the restored item “{source}” back to the workspace trash")
            }
            WorkspaceFileExecutionEffect::Legacy { .. } => return None,
        })
    }

    pub fn inverse_plan(
        &self,
        receipts: &[WorkspaceFileExecutionReceipt],
        goal: &str,
        task_id: Option<TaskId>,
    ) -> Result<ExecutionPlan, WorkspaceUndoError> {
        let workspace = FileUrl::from_native(&self.workspace_path, true);
        let mut state = PlannedState { files: self.files.as_ref(), vacated: BTreeSet::new(), moved: BTreeMap::new() };
        let actions = receipts
            .iter()
            .rev()
            .map(|receipt| self.inverse_action(receipt, &workspace, &mut state))
            .collect::<Result<Vec<_>, _>>()?;
        let task_id = task_id.unwrap_or_else(TaskId::random);
        ExecutionPlan::new(task_id, goal, actions, [ExecutionScope::WorkspaceWrite])
            .map_err(|error| WorkspaceUndoError::Failed(error.message().to_owned()))
    }

    fn inverse_action(
        &self,
        receipt: &WorkspaceFileExecutionReceipt,
        workspace: &FileUrl,
        state: &mut PlannedState<'_>,
    ) -> Result<ExecutableAction, WorkspaceUndoError> {
        let Some(summary) = self.inverse_description(receipt) else {
            return Err(not_undoable("receipts without verified identity cannot be undone"));
        };
        let (command, postcondition) = match &receipt.effect {
            WorkspaceFileExecutionEffect::CreatedFile { path, byte_count } => {
                let url = self.resolve_workspace(path)?;
                let Some(info) = state.stat(&url) else {
                    return Err(conflicted("the created file is no longer there"));
                };
                if info.identity.kind != FileKind::File {
                    return Err(conflicted(format!("“{path}” is no longer a regular file")));
                }
                if i64::try_from(info.size).ok() != Some(*byte_count) {
                    return Err(conflicted(format!("“{path}” changed since Perry created it")));
                }
                state.vacate(&url);
                (
                    FileTransform::MoveToTrash { path: path.clone() },
                    Postcondition::TrashedItem { device: info.identity.device, inode: info.identity.inode },
                )
            }
            WorkspaceFileExecutionEffect::CreatedDirectory { path } => {
                let url = self.resolve_workspace(path)?;
                let info = state
                    .stat(&url)
                    .filter(|info| info.identity.kind == FileKind::Directory)
                    .ok_or_else(|| conflicted("the created directory is no longer there"))?;
                if !state.children(&url).is_empty() {
                    return Err(conflicted(format!("“{path}” is no longer empty")));
                }
                state.vacate(&url);
                (
                    FileTransform::MoveToTrash { path: path.clone() },
                    Postcondition::TrashedItem { device: info.identity.device, inode: info.identity.inode },
                )
            }
            WorkspaceFileExecutionEffect::Renamed { source, destination, device, inode } => {
                let destination_url = self.resolve_workspace(destination)?;
                let source_url = self.resolve_workspace(source)?;
                Self::require_identity(&destination_url, *device, *inode, "The renamed item", state)?;
                Self::require_absent(&source_url, "The original name", state)?;
                let real = state.moved.get(&destination_url).cloned().unwrap_or_else(|| destination_url.clone());
                state.vacate(&destination_url);
                state.move_item(real, &source_url);
                (
                    FileTransform::Rename { path: destination.clone(), destination: source.clone() },
                    Postcondition::RenamedItem { device: *device, inode: *inode },
                )
            }
            WorkspaceFileExecutionEffect::Trashed { source, entry_name, device, inode } => {
                let entry_url = self.resolve_trash_entry(entry_name)?;
                let source_url = self.resolve_workspace(source)?;
                Self::require_identity(&entry_url, *device, *inode, "The Trash entry", state)?;
                Self::require_absent(&source_url, "The restore location", state)?;
                state.vacate(&entry_url);
                state.move_item(entry_url, &source_url);
                (
                    FileTransform::RestoreFromTrash { entry_name: entry_name.clone(), destination: source.clone() },
                    Postcondition::RenamedItem { device: *device, inode: *inode },
                )
            }
            WorkspaceFileExecutionEffect::Restored { source, device, inode, .. } => {
                let source_url = self.resolve_workspace(source)?;
                Self::require_identity(&source_url, *device, *inode, "The restored item", state)?;
                state.vacate(&source_url);
                (
                    FileTransform::MoveToTrash { path: source.clone() },
                    Postcondition::TrashedItem { device: *device, inode: *inode },
                )
            }
            WorkspaceFileExecutionEffect::Legacy { .. } => {
                return Err(not_undoable("receipts without verified identity cannot be undone"));
            }
        };
        ExecutableAction::new(
            perry_core::uuid_string(Uuid::new_v4()),
            summary,
            ApprovalScope::Action,
            Operation::Transform { workspace: workspace.clone(), command },
            postcondition,
        )
        .map_err(|error| WorkspaceUndoError::Failed(error.message().to_owned()))
    }

    /// Windows also treats `\` and drive prefixes as path syntax, so those are refused there.
    fn unsafe_component(component: &str) -> bool {
        component.is_empty()
            || component == "."
            || component == ".."
            || component.contains('\0')
            || (cfg!(windows) && (component.contains('\\') || component.contains(':')))
    }

    fn inside(&self, candidate: &Path, root: &Path) -> bool {
        candidate.starts_with(root) && candidate != root
    }

    fn resolve_workspace(&self, relative: &str) -> Result<PathBuf, WorkspaceUndoError> {
        if relative.is_empty() || relative.starts_with('/') || relative.split('/').any(Self::unsafe_component) {
            return Err(not_undoable("the receipt path is not a safe workspace-relative path"));
        }
        let candidate = standardized(&self.workspace_path.join(relative));
        if !self.inside(&candidate, &self.workspace_path) || standardized(&self.files.resolve(&candidate)) != candidate
        {
            return Err(conflicted("the receipt path no longer resolves inside the task workspace"));
        }
        Ok(candidate)
    }

    fn resolve_trash_entry(&self, entry_name: &str) -> Result<PathBuf, WorkspaceUndoError> {
        if entry_name.is_empty()
            || entry_name == "."
            || entry_name == ".."
            || entry_name.starts_with('/')
            || entry_name.contains('/')
            || entry_name.contains('\\')
            || entry_name.contains('\0')
            || (cfg!(windows) && entry_name.contains(':'))
        {
            return Err(not_undoable("the receipt's Trash entry name is unsafe"));
        }
        let candidate = standardized(&self.trash_path.join(entry_name));
        if !self.inside(&candidate, &self.trash_path) || standardized(&self.files.resolve(&candidate)) != candidate {
            return Err(conflicted("the Trash entry no longer resolves inside the Trash"));
        }
        Ok(candidate)
    }

    fn require_identity(
        path: &Path,
        device: u64,
        inode: u64,
        what: &str,
        state: &PlannedState<'_>,
    ) -> Result<(), WorkspaceUndoError> {
        let Some(info) = state.stat(path) else {
            return Err(conflicted(format!("{} is no longer where Perry left it", what.to_lowercase())));
        };
        if info.identity.kind == FileKind::Link || info.identity.device != device || info.identity.inode != inode {
            return Err(conflicted(format!("{} changed identity since Perry acted", what.to_lowercase())));
        }
        Ok(())
    }

    fn require_absent(path: &Path, what: &str, state: &PlannedState<'_>) -> Result<(), WorkspaceUndoError> {
        if state.stat(path).is_some() {
            return Err(conflicted(format!("{} is now occupied by something else", what.to_lowercase())));
        }
        Ok(())
    }
}
