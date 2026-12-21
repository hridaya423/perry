//! `WorkspaceFileRuntime` executes approved file transforms inside one bound workspace, and
//! `WorkspaceFileVerifier` reads the results back independently.
//!
//! Every write walks from the file-system root through directory handles that refuse links,
//! and checks the workspace's identity before touching it, so neither a replaced ancestor nor a
//! link planted inside the workspace can redirect a write.

use std::io::{self, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_core::Date;
use perry_core::action_policy::ActionId;
use perry_platform::FileSystem;
use perry_platform::StdFileSystem;
use perry_platform::identity::{
    AnchoredFileSystem, CreatedFile, Directory, FileIdentity, FileKind, SystemAnchoredFileSystem,
};
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::BoxFuture;
use crate::agent_runtime::{ActionExecutionEvidence, ActionExecutionResult, ExecutableActionExecutor};
use crate::errors::{ExecutablePlanError, ExecutionApprovalError, ExecutionError, RuntimeError};
use crate::execution_approval_grant::ApprovedExecutableAction;
use crate::execution_approval_registry::ExecutionApprovalRegistry;
use crate::execution_plan::{
    ExecutableAction, ExecutionPlan, FileTransform, Operation, Postcondition, is_safe_trash_entry_name,
};
use crate::file_url::FileUrl;
use crate::runtime_types::{ScreenContext, TypedActionVerifier, VerificationStatus};
use crate::strict_json::{DecodeResult, Fields, FromJson, enum_payload, serde_value};
use crate::swift_text::same_text;
use crate::workspace_path::{PathStyle, contained_join, is_safe_entry_name, relative_components, same_native_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceFileExecutionEffect {
    CreatedFile { path: String, byte_count: i64 },
    CreatedDirectory { path: String },
    Renamed { source: String, destination: String, device: u64, inode: u64 },
    Trashed { source: String, entry_name: String, device: u64, inode: u64 },
    Restored { source: String, entry_name: String, device: u64, inode: u64 },
    Legacy { path: String, byte_count: i64 },
}

impl WorkspaceFileExecutionEffect {
    fn validate(&self) -> Result<(), ExecutablePlanError> {
        let (valid, message) = match self {
            Self::CreatedFile { path, byte_count } | Self::Legacy { path, byte_count } => {
                (!path.is_empty() && *byte_count >= 0, "workspace receipt file effect is invalid")
            }
            Self::CreatedDirectory { path } => (!path.is_empty(), "workspace receipt directory effect is invalid"),
            Self::Renamed { source, destination, device, inode } => (
                !source.is_empty()
                    && !destination.is_empty()
                    && !same_text(source, destination)
                    && *device > 0
                    && *inode > 0,
                "workspace receipt rename effect is invalid",
            ),
            Self::Trashed { source, entry_name, device, inode } => (
                !source.is_empty() && !entry_name.is_empty() && *device > 0 && *inode > 0,
                "workspace receipt trash effect is invalid",
            ),
            Self::Restored { source, entry_name, device, inode } => (
                !source.is_empty() && !entry_name.is_empty() && *device > 0 && *inode > 0,
                "workspace receipt restore effect is invalid",
            ),
        };
        if valid { Ok(()) } else { Err(ExecutablePlanError::invalid(message)) }
    }

    pub fn to_json(&self) -> Result<Value, ExecutablePlanError> {
        self.validate()?;
        Ok(match self {
            Self::CreatedFile { path, byte_count } => json!({"createdFile": {"path": path, "byteCount": byte_count}}),
            Self::CreatedDirectory { path } => json!({"createdDirectory": {"path": path}}),
            Self::Renamed { source, destination, device, inode } => json!({"renamed": {
                "source": source, "destination": destination, "device": device, "inode": inode,
            }}),
            Self::Trashed { source, entry_name, device, inode } => json!({"trashed": {
                "source": source, "entryName": entry_name, "device": device, "inode": inode,
            }}),
            Self::Restored { source, entry_name, device, inode } => json!({"restored": {
                "source": source, "entryName": entry_name, "device": device, "inode": inode,
            }}),
            Self::Legacy { .. } => {
                return Err(ExecutablePlanError::invalid(
                    "legacy workspace receipt effects use the legacy receipt wire format",
                ));
            }
        })
    }
}

impl FromJson for WorkspaceFileExecutionEffect {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        let moved: &[&str] = &["source", "destination", "device", "inode"];
        let trashed: &[&str] = &["source", "entryName", "device", "inode"];
        let (name, fields) = enum_payload(
            value,
            &[
                ("createdFile", &["path", "byteCount"]),
                ("createdDirectory", &["path"]),
                ("renamed", moved),
                ("trashed", trashed),
                ("restored", trashed),
            ],
        )?;
        let effect = match name {
            "createdFile" => {
                Self::CreatedFile { path: fields.decode("path")?, byte_count: fields.decode("byteCount")? }
            }
            "createdDirectory" => Self::CreatedDirectory { path: fields.decode("path")? },
            "renamed" => Self::Renamed {
                source: fields.decode("source")?,
                destination: fields.decode("destination")?,
                device: fields.decode("device")?,
                inode: fields.decode("inode")?,
            },
            "trashed" => Self::Trashed {
                source: fields.decode("source")?,
                entry_name: fields.decode("entryName")?,
                device: fields.decode("device")?,
                inode: fields.decode("inode")?,
            },
            _ => Self::Restored {
                source: fields.decode("source")?,
                entry_name: fields.decode("entryName")?,
                device: fields.decode("device")?,
                inode: fields.decode("inode")?,
            },
        };
        effect.validate()?;
        Ok(effect)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileExecutionReceipt {
    pub plan_id: Uuid,
    pub action_id: ActionId,
    pub plan_digest: String,
    pub effect: WorkspaceFileExecutionEffect,
}

impl WorkspaceFileExecutionReceipt {
    pub fn new(plan_id: Uuid, action_id: ActionId, plan_digest: String, effect: WorkspaceFileExecutionEffect) -> Self {
        Self { plan_id, action_id, plan_digest, effect }
    }

    pub fn path(&self) -> &str {
        match &self.effect {
            WorkspaceFileExecutionEffect::CreatedFile { path, .. }
            | WorkspaceFileExecutionEffect::CreatedDirectory { path }
            | WorkspaceFileExecutionEffect::Legacy { path, .. } => path,
            WorkspaceFileExecutionEffect::Renamed { destination, .. } => destination,
            WorkspaceFileExecutionEffect::Trashed { source, .. }
            | WorkspaceFileExecutionEffect::Restored { source, .. } => source,
        }
    }

    pub fn byte_count(&self) -> i64 {
        match &self.effect {
            WorkspaceFileExecutionEffect::CreatedFile { byte_count, .. }
            | WorkspaceFileExecutionEffect::Legacy { byte_count, .. } => *byte_count,
            _ => 0,
        }
    }

    pub fn to_json(&self) -> Result<Value, ExecutablePlanError> {
        let mut fields = Map::new();
        fields.insert("planID".into(), perry_core::uuid_string(self.plan_id).into());
        fields.insert("actionID".into(), self.action_id.raw_value().into());
        fields.insert("planDigest".into(), self.plan_digest.as_str().into());
        match &self.effect {
            WorkspaceFileExecutionEffect::Legacy { path, byte_count } => {
                fields.insert("path".into(), path.as_str().into());
                fields.insert("byteCount".into(), (*byte_count).into());
            }
            effect => {
                fields.insert("effect".into(), effect.to_json()?);
            }
        }
        Ok(Value::Object(fields))
    }

    /// The bytes `JSONEncoder()` writes, keys in declaration order.
    pub fn encode(&self) -> Result<Vec<u8>, ExecutablePlanError> {
        Ok(perry_core::json::encode_value(&self.to_json()?, perry_core::json::Format::COMPACT))
    }

    pub fn decode(data: &[u8]) -> DecodeResult<Self> {
        Self::from_json(&crate::strict_json::parse(data)?)
    }
}

impl FromJson for WorkspaceFileExecutionReceipt {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        let fields = Fields::new(value, &["planID", "actionID", "planDigest", "effect", "path", "byteCount"])?;
        let effect = fields.optional::<WorkspaceFileExecutionEffect>("effect")?;
        let legacy_path = fields.optional::<String>("path")?;
        let legacy_byte_count = fields.optional::<i64>("byteCount")?;
        let effect = match (effect, legacy_path, legacy_byte_count) {
            (Some(effect), None, None) => effect,
            (Some(_), _, _) => {
                return Err(ExecutablePlanError::invalid("workspace receipt mixes effect representations").into());
            }
            (None, Some(path), Some(byte_count)) => WorkspaceFileExecutionEffect::Legacy { path, byte_count },
            (None, _, _) => return Err(ExecutablePlanError::invalid("workspace receipt is missing its effect").into()),
        };
        effect.validate()?;
        Ok(Self {
            plan_id: fields.decode("planID")?,
            action_id: serde_value(fields.value("actionID")?)?,
            plan_digest: fields.decode("planDigest")?,
            effect,
        })
    }
}

fn execution(message: &str) -> RuntimeError {
    RuntimeError::Execution(ExecutionError::new(message))
}

fn check(cancel: &CancellationToken) -> Result<(), RuntimeError> {
    if cancel.is_cancelled() { Err(RuntimeError::Cancelled) } else { Ok(()) }
}

#[derive(Debug, Clone)]
struct Binding {
    path: PathBuf,
    identity: FileIdentity,
}

fn bind_directory(file_system: &dyn AnchoredFileSystem, path: &Path) -> Option<Binding> {
    let resolved = file_system.resolve(path);
    let identity = file_system.identity(&resolved).ok()?;
    (identity.kind == FileKind::Directory).then_some(Binding { path: resolved, identity })
}

/// Executes typed file transforms inside one workspace, after their approval is checked again.
pub struct WorkspaceFileRuntime {
    file_system: Arc<dyn AnchoredFileSystem>,
    style: PathStyle,
    base_path: Option<PathBuf>,
    typed_root: Option<Binding>,
    trash_path: Option<PathBuf>,
}

impl WorkspaceFileRuntime {
    pub const MAXIMUM_FILE_CREATION_BYTES: usize = 8 * 1_024 * 1_024;
    pub const ID: &'static str = "local.workspace-files";

    /// A runtime whose Trash is the workspace's `.trash` directory.
    pub fn new(base_url: &FileUrl) -> Self {
        Self::with_trash(base_url, &base_url.appending(".trash", true))
    }

    pub fn with_trash(base_url: &FileUrl, trash_url: &FileUrl) -> Self {
        Self::with_file_system(base_url, trash_url, Arc::new(SystemAnchoredFileSystem), PathStyle::NATIVE)
    }

    pub fn with_file_system(
        base_url: &FileUrl,
        trash_url: &FileUrl,
        file_system: Arc<dyn AnchoredFileSystem>,
        style: PathStyle,
    ) -> Self {
        let base = base_url.to_native(style);
        Self {
            base_path: base.as_ref().map(|path| file_system.resolve(path)),
            typed_root: base.as_ref().and_then(|path| bind_directory(file_system.as_ref(), path)),
            trash_path: trash_url.to_native(style).map(|path| file_system.resolve(&path)),
            file_system,
            style,
        }
    }

    pub async fn execute_approved(
        &self,
        approved_action: &ApprovedExecutableAction,
        cancel: &CancellationToken,
    ) -> Result<ActionExecutionResult, RuntimeError> {
        check(cancel)?;
        let action = approved_action.validated_action()?;
        let effect = self.execute_typed_action(&action, cancel)?;
        check(cancel)?;
        let receipt = WorkspaceFileExecutionReceipt::new(
            approved_action.plan_id,
            action.id.clone(),
            approved_action.plan_digest.clone(),
            effect,
        );
        Ok(ActionExecutionResult::with_evidence(&action, Some(ActionExecutionEvidence::WorkspaceFile(receipt)), false))
    }

    /// An action without a grant never runs.
    pub async fn execute_unapproved(&self, _action: &ExecutableAction) -> Result<ActionExecutionResult, RuntimeError> {
        Err(ExecutionApprovalError::GrantRequired.into())
    }

    pub async fn execute_with_registry(
        &self,
        plan: &ExecutionPlan,
        action_id: &ActionId,
        grant_id: Uuid,
        registry: &ExecutionApprovalRegistry,
        cancel: &CancellationToken,
    ) -> Result<WorkspaceFileExecutionReceipt, RuntimeError> {
        check(cancel)?;
        let action = registry.authorize(grant_id, plan, action_id)?;
        check(cancel)?;
        let plan_digest = plan.approval_digest();
        check(cancel)?;
        let effect = self.execute_typed_action(&action, cancel)?;
        check(cancel)?;
        Ok(WorkspaceFileExecutionReceipt::new(plan.plan_id(), action.id, plan_digest, effect))
    }

    fn execute_typed_action(
        &self,
        action: &ExecutableAction,
        cancel: &CancellationToken,
    ) -> Result<WorkspaceFileExecutionEffect, RuntimeError> {
        let Operation::Transform { workspace, command } = &action.operation else {
            return Err(execution("workspace file runtime only executes typed file transforms"));
        };
        let workspace_path = workspace.to_native(self.style);
        if workspace_path.is_none() || workspace_path != self.base_path {
            return Err(execution("typed workspace does not match runtime binding"));
        }
        Ok(match command {
            FileTransform::CreateUtf8File { path, contents } => {
                if contents.len() > Self::MAXIMUM_FILE_CREATION_BYTES {
                    return Err(execution("typed file creation supports at most 8 MiB of UTF-8 contents"));
                }
                self.create_typed_file(path, contents.as_bytes(), cancel)?;
                WorkspaceFileExecutionEffect::CreatedFile { path: path.clone(), byte_count: contents.len() as i64 }
            }
            FileTransform::CreateDirectory { path } => {
                self.create_typed_directory(path, cancel)?;
                WorkspaceFileExecutionEffect::CreatedDirectory { path: path.clone() }
            }
            FileTransform::Rename { path, destination } => {
                let Postcondition::RenamedItem { device, inode } = action.postcondition else {
                    return Err(execution("typed rename requires source identity"));
                };
                self.rename_typed_item(path, destination, device, inode, cancel)?;
                WorkspaceFileExecutionEffect::Renamed {
                    source: path.clone(),
                    destination: destination.clone(),
                    device,
                    inode,
                }
            }
            FileTransform::MoveToTrash { path } => {
                let Postcondition::TrashedItem { device, inode } = action.postcondition else {
                    return Err(execution("typed trash requires source identity"));
                };
                let entry_name = self.move_typed_item_to_trash(path, device, inode, cancel)?;
                WorkspaceFileExecutionEffect::Trashed { source: path.clone(), entry_name, device, inode }
            }
            FileTransform::RestoreFromTrash { entry_name, destination } => {
                let Postcondition::RenamedItem { device, inode } = action.postcondition else {
                    return Err(execution("typed restore requires entry identity"));
                };
                self.restore_typed_item_from_trash(entry_name, destination, device, inode, cancel)?;
                WorkspaceFileExecutionEffect::Restored {
                    source: destination.clone(),
                    entry_name: entry_name.clone(),
                    device,
                    inode,
                }
            }
        })
    }

    fn create_typed_file(&self, path: &str, bytes: &[u8], cancel: &CancellationToken) -> Result<(), RuntimeError> {
        let (parent, name) = self.open_parent(path, cancel)?;
        let mut file = parent.create_file(&name).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                execution("typed workspace file already exists")
            } else {
                execution("could not create typed workspace file")
            }
        })?;
        require_regular_file(file.as_ref(), None)?;
        write_all(file.as_mut(), bytes, cancel)?;
        file.sync().map_err(|_| execution("could not flush typed workspace file"))?;
        require_regular_file(file.as_ref(), Some(bytes.len()))?;
        file.seek(SeekFrom::Start(0)).map_err(|_| execution("could not read back typed workspace file"))?;
        let read_back = read_exactly(file.as_mut(), bytes.len(), cancel)?;
        require_regular_file(file.as_ref(), Some(bytes.len()))?;
        if read_back != bytes {
            return Err(execution("typed workspace file read-back did not match requested bytes"));
        }
        let created = file.identity();
        let current = parent.identity_at(&name);
        match (created, current) {
            (Ok(created), Ok(current)) if created.same_file(&current) && current.kind == FileKind::File => {}
            _ => return Err(execution("typed workspace file changed identity during verification")),
        }
        parent.sync().map_err(|_| execution("could not flush typed workspace directory"))
    }

    fn create_typed_directory(&self, path: &str, cancel: &CancellationToken) -> Result<(), RuntimeError> {
        let (parent, name) = self.open_parent(path, cancel)?;
        parent.create_directory(&name).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                execution("typed workspace directory already exists")
            } else {
                execution("could not create typed workspace directory")
            }
        })?;
        let directory = open_directory(parent.as_ref(), &name)?;
        match (directory.identity(), parent.identity_at(&name)) {
            (Ok(opened), Ok(current)) if opened.same_file(&current) && current.kind == FileKind::Directory => {}
            _ => return Err(execution("typed workspace directory changed identity during verification")),
        }
        if directory.sync().is_err() || parent.sync().is_err() {
            return Err(execution("could not flush typed workspace directory"));
        }
        Ok(())
    }

    fn rename_typed_item(
        &self,
        source: &str,
        destination: &str,
        expected_device: u64,
        expected_inode: u64,
        cancel: &CancellationToken,
    ) -> Result<(), RuntimeError> {
        let (source_parent, source_name) = self.open_parent(source, cancel)?;
        let (destination_parent, destination_name) = self.open_parent(destination, cancel)?;
        let original = approved_identity(source_parent.as_ref(), &source_name, expected_device, expected_inode)
            .ok_or_else(|| execution("typed rename source identity does not match approval"))?;
        source_parent.rename_exclusive(&source_name, destination_parent.as_ref(), &destination_name).map_err(
            |error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    execution("typed rename destination already exists")
                } else {
                    execution("could not rename typed workspace item")
                }
            },
        )?;
        if !moved_exactly(
            &original,
            destination_parent.as_ref(),
            &destination_name,
            source_parent.as_ref(),
            &source_name,
        ) {
            return Err(execution("typed rename result did not match approved source"));
        }
        if destination_parent.sync().is_err() || source_parent.sync().is_err() {
            return Err(execution("could not flush typed rename directories"));
        }
        Ok(())
    }

    fn open_trash_directory(&self, cancel: &CancellationToken) -> Result<(Box<dyn Directory>, u64), RuntimeError> {
        let unavailable = || execution("Trash directory binding is unavailable");
        let trash_path = self.trash_path.as_ref().ok_or_else(unavailable)?;
        let _ = self.file_system.create_dir_all(trash_path);
        let binding = bind_directory(self.file_system.as_ref(), trash_path).ok_or_else(unavailable)?;
        let device = binding.identity.device;
        Ok((self.open_bound_directory(&binding, cancel)?, device))
    }

    fn move_typed_item_to_trash(
        &self,
        path: &str,
        expected_device: u64,
        expected_inode: u64,
        cancel: &CancellationToken,
    ) -> Result<String, RuntimeError> {
        let (trash, trash_device) = self.open_trash_directory(cancel)?;
        let (source_parent, source_name) = self.open_parent(path, cancel)?;
        let original = approved_identity(source_parent.as_ref(), &source_name, expected_device, expected_inode)
            .ok_or_else(|| execution("typed trash source identity does not match approval"))?;
        if original.device != trash_device {
            return Err(execution("typed trash cannot move an item across filesystems"));
        }
        let stamp = (Date::now().unix() * 1000.0) as i64;
        let mut destination_name = format!("{stamp}-{source_name}");
        let mut counter = 0;
        loop {
            match source_parent.rename_exclusive(&source_name, trash.as_ref(), &destination_name) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && counter < 100 => {
                    counter += 1;
                    destination_name = format!("{stamp}-{counter}-{source_name}");
                }
                Err(_) => return Err(execution("could not move typed workspace item to Trash")),
            }
        }
        if !moved_exactly(&original, trash.as_ref(), &destination_name, source_parent.as_ref(), &source_name) {
            return Err(execution("typed trash result did not match approved source"));
        }
        if trash.sync().is_err() || source_parent.sync().is_err() {
            return Err(execution("could not flush typed trash directories"));
        }
        Ok(destination_name)
    }

    fn restore_typed_item_from_trash(
        &self,
        entry_name: &str,
        destination: &str,
        expected_device: u64,
        expected_inode: u64,
        cancel: &CancellationToken,
    ) -> Result<(), RuntimeError> {
        if !is_safe_trash_entry_name(entry_name) || !is_safe_entry_name(entry_name, self.style) {
            return Err(execution("typed restore entry name is unsafe"));
        }
        let (trash, trash_device) = self.open_trash_directory(cancel)?;
        let (destination_parent, destination_name) = self.open_parent(destination, cancel)?;
        if destination_parent.identity().map(|identity| identity.device).ok() != Some(trash_device) {
            return Err(execution("typed restore cannot move an item across filesystems"));
        }
        let original = approved_identity(trash.as_ref(), entry_name, expected_device, expected_inode)
            .ok_or_else(|| execution("typed restore entry identity does not match approval"))?;
        trash.rename_exclusive(entry_name, destination_parent.as_ref(), &destination_name).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                execution("typed restore destination already exists")
            } else {
                execution("could not restore typed workspace item")
            }
        })?;
        if !moved_exactly(&original, destination_parent.as_ref(), &destination_name, trash.as_ref(), entry_name) {
            return Err(execution("typed restore result did not match approved entry"));
        }
        if destination_parent.sync().is_err() || trash.sync().is_err() {
            return Err(execution("could not flush typed restore directories"));
        }
        Ok(())
    }

    fn open_parent(
        &self,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<(Box<dyn Directory>, String), RuntimeError> {
        let mut components = relative_components(path, self.style)
            .ok_or_else(|| execution("typed workspace file path must be relative without traversal"))?;
        let name = components.pop().unwrap_or_default();
        let root = self.typed_root.as_ref().ok_or_else(|| execution("workspace runtime binding is unavailable"))?;
        let mut parent = self.open_bound_directory(root, cancel)?;
        for component in components {
            parent = open_directory(parent.as_ref(), &component)?;
        }
        Ok((parent, name))
    }

    fn open_bound_directory(
        &self,
        root: &Binding,
        cancel: &CancellationToken,
    ) -> Result<Box<dyn Directory>, RuntimeError> {
        let (mut directory, names) = self
            .file_system
            .open_root(&root.path)
            .map_err(|_| execution("workspace runtime binding is unavailable"))?;
        for name in names {
            check(cancel)?;
            directory = open_directory(directory.as_ref(), &name)?;
        }
        match directory.identity() {
            Ok(identity) if identity.same_file(&root.identity) => Ok(directory),
            _ => Err(execution("workspace runtime binding changed identity")),
        }
    }
}

impl ExecutableActionExecutor for WorkspaceFileRuntime {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        Box::pin(async move { self.execute_approved(approved_action, &cancel).await })
    }
}

fn open_directory(parent: &dyn Directory, name: &str) -> Result<Box<dyn Directory>, RuntimeError> {
    parent.open_directory(name).map_err(|_| execution("typed workspace path contains an unavailable directory"))
}

fn approved_identity(parent: &dyn Directory, name: &str, device: u64, inode: u64) -> Option<FileIdentity> {
    parent
        .identity_at(name)
        .ok()
        .filter(|identity| identity.kind != FileKind::Link && identity.device == device && identity.inode == inode)
}

fn moved_exactly(
    original: &FileIdentity,
    destination: &dyn Directory,
    destination_name: &str,
    source: &dyn Directory,
    source_name: &str,
) -> bool {
    let moved = destination.identity_at(destination_name);
    let stale = source.identity_at(source_name);
    matches!(moved, Ok(moved) if moved.same_file(original))
        && matches!(stale, Err(error) if error.kind() == io::ErrorKind::NotFound)
}

fn require_regular_file(file: &dyn CreatedFile, expected_byte_count: Option<usize>) -> Result<(), RuntimeError> {
    match file.identity() {
        Ok(identity) if identity.kind == FileKind::File => {}
        _ => return Err(execution("typed workspace file is not the requested regular file")),
    }
    if let Some(expected) = expected_byte_count
        && file.len().ok() != Some(expected as u64)
    {
        return Err(execution("typed workspace file size does not match requested bytes"));
    }
    Ok(())
}

fn write_all(file: &mut dyn CreatedFile, bytes: &[u8], cancel: &CancellationToken) -> Result<(), RuntimeError> {
    let mut offset = 0;
    while offset < bytes.len() {
        check(cancel)?;
        let end = (offset + 65_536).min(bytes.len());
        match file.write(&bytes[offset..end]) {
            Ok(count) if count > 0 => offset += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            _ => return Err(execution("could not write typed workspace file")),
        }
    }
    Ok(())
}

fn read_exactly(
    file: &mut dyn CreatedFile,
    byte_count: usize,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, RuntimeError> {
    let mut data = Vec::with_capacity(byte_count);
    let mut buffer = vec![0u8; byte_count.clamp(1, 65_536)];
    while data.len() < byte_count {
        check(cancel)?;
        let requested = buffer.len().min(byte_count - data.len());
        match file.read(&mut buffer[..requested]) {
            Ok(0) => return Err(execution("typed workspace file read-back ended early")),
            Ok(count) => data.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(execution("could not read back typed workspace file")),
        }
    }
    let mut extra = [0u8; 1];
    loop {
        check(cancel)?;
        match file.read(&mut extra) {
            Ok(0) => break,
            Ok(_) => return Err(execution("typed workspace file contains unexpected bytes")),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(execution("could not finish typed workspace file read-back")),
        }
    }
    Ok(data)
}

/// Reads a workspace action's result back from the file system, independently of the runtime.
pub struct WorkspaceFileVerifier {
    file_system: Arc<dyn AnchoredFileSystem>,
    files: Arc<dyn FileSystem>,
    style: PathStyle,
    base_path: Option<PathBuf>,
    trash_path: Option<PathBuf>,
}

impl WorkspaceFileVerifier {
    pub fn new(base_url: &FileUrl, trash_url: Option<&FileUrl>) -> Self {
        Self::with_file_systems(
            base_url,
            trash_url,
            Arc::new(SystemAnchoredFileSystem),
            Arc::new(StdFileSystem),
            PathStyle::NATIVE,
        )
    }

    pub fn with_file_systems(
        base_url: &FileUrl,
        trash_url: Option<&FileUrl>,
        file_system: Arc<dyn AnchoredFileSystem>,
        files: Arc<dyn FileSystem>,
        style: PathStyle,
    ) -> Self {
        let base_path = base_url.to_native(style).map(|path| file_system.resolve(&path));
        let trash_path = match trash_url {
            Some(trash) => trash.to_native(style).map(|path| file_system.resolve(&path)),
            None => base_path.as_ref().map(|base| file_system.resolve(&base.join(".trash"))),
        };
        Self { file_system, files, style, base_path, trash_path }
    }

    fn safe_path(&self, path: &str) -> Option<PathBuf> {
        let candidate = contained_join(self.base_path.as_ref()?, path, self.style)?;
        same_native_path(&self.file_system.resolve(&candidate), &candidate, self.style).then_some(candidate)
    }

    fn safe_trash_path(&self, entry_name: &str) -> Option<PathBuf> {
        if !is_safe_trash_entry_name(entry_name) || !is_safe_entry_name(entry_name, self.style) {
            return None;
        }
        let candidate = self.trash_path.as_ref()?.join(entry_name);
        same_native_path(&self.file_system.resolve(&candidate), &candidate, self.style).then_some(candidate)
    }

    fn identity_matches(&self, path: &Path, device: u64, inode: u64) -> bool {
        self.file_system.identity(path).is_ok_and(|identity| identity.device == device && identity.inode == inode)
    }

    pub fn verify_result(
        &self,
        approved_action: &ApprovedExecutableAction,
        result: &ActionExecutionResult,
    ) -> VerificationStatus {
        let action = &approved_action.action;
        if !same_text(result.action_id.raw_value(), action.id.raw_value()) || result.operation != action.operation {
            return VerificationStatus::unverified("the typed executor returned a mismatched action");
        }
        let another =
            || VerificationStatus::unverified("the typed executor returned a receipt for another approved action");
        let Some(ActionExecutionEvidence::WorkspaceFile(receipt)) = &result.evidence else { return another() };
        if !same_text(receipt.action_id.raw_value(), action.id.raw_value()) || !receipt_matches(&receipt.effect, action)
        {
            return another();
        }
        if !result.journaled
            && (receipt.plan_id != approved_action.plan_id
                || receipt.plan_digest != approved_action.plan_digest
                || receipt.plan_digest != approved_action.grant.plan_digest)
        {
            return another();
        }
        let Operation::Transform { workspace, command } = &action.operation else {
            return VerificationStatus::unverified("the typed action is not bound to the verified workspace");
        };
        let bound = workspace.to_native(self.style).map(|path| self.file_system.resolve(&path));
        if bound.is_none() || bound != self.base_path {
            return VerificationStatus::unverified("the typed action is not bound to the verified workspace");
        }
        match command {
            FileTransform::CreateUtf8File { path, .. } => {
                let (Postcondition::FileContents(expected), Some(file)) = (&action.postcondition, self.safe_path(path))
                else {
                    return VerificationStatus::unverified("the typed file action has no matching file postcondition");
                };
                let Ok(identity) = self.file_system.identity(&file) else {
                    return VerificationStatus::unverified("the created file could not be read back");
                };
                match self.files.read(&file) {
                    Ok(data) if identity.kind == FileKind::File && data == expected.as_bytes() => {
                        VerificationStatus::verified("the created file was read back with the requested contents")
                    }
                    Ok(_) => VerificationStatus::unverified("the created file does not contain the requested contents"),
                    Err(_) if identity.kind != FileKind::File => {
                        VerificationStatus::unverified("the created file does not contain the requested contents")
                    }
                    Err(_) => VerificationStatus::unverified("the created file could not be read back"),
                }
            }
            FileTransform::CreateDirectory { path } => {
                let Some(directory) =
                    self.safe_path(path).filter(|_| action.postcondition == Postcondition::DirectoryExists)
                else {
                    return VerificationStatus::unverified("the typed directory action has no matching postcondition");
                };
                let resolved = self.file_system.resolve(&directory);
                if !self.file_system.identity(&resolved).is_ok_and(|identity| identity.kind == FileKind::Directory) {
                    return VerificationStatus::unverified("the created path is not a directory");
                }
                VerificationStatus::verified("the created directory was read back")
            }
            FileTransform::Rename { path, destination } => {
                let (Postcondition::RenamedItem { device, inode }, Some(source), Some(destination)) =
                    (&action.postcondition, self.safe_path(path), self.safe_path(destination))
                else {
                    return VerificationStatus::unverified("the rename postcondition was not satisfied");
                };
                if self.files.exists(&source) {
                    return VerificationStatus::unverified("the rename postcondition was not satisfied");
                }
                if !self.identity_matches(&destination, *device, *inode) {
                    return VerificationStatus::unverified("the renamed path does not match the approved source");
                }
                VerificationStatus::verified("the renamed path was read back with its approved identity")
            }
            FileTransform::MoveToTrash { path } => {
                let mismatch =
                    || VerificationStatus::unverified("the typed Trash receipt does not match the approved item");
                let Postcondition::TrashedItem { device: expected_device, inode: expected_inode } =
                    action.postcondition
                else {
                    return mismatch();
                };
                let Some(source) = self.safe_path(path) else { return mismatch() };
                let WorkspaceFileExecutionEffect::Trashed { source: trashed, entry_name, device, inode } =
                    &receipt.effect
                else {
                    return mismatch();
                };
                if !same_text(trashed, path) || *device != expected_device || *inode != expected_inode {
                    return mismatch();
                }
                let Some(trash_item) = self.safe_trash_path(entry_name) else { return mismatch() };
                if self.files.exists(&source) {
                    return mismatch();
                }
                if !self.identity_matches(&trash_item, expected_device, expected_inode) {
                    return VerificationStatus::unverified("the Trash destination does not match the approved item");
                }
                VerificationStatus::verified("the trashed item was read back with its approved identity")
            }
            FileTransform::RestoreFromTrash { entry_name, destination } => {
                let mismatch =
                    || VerificationStatus::unverified("the typed restore receipt does not match the approved entry");
                let Postcondition::RenamedItem { device: expected_device, inode: expected_inode } =
                    action.postcondition
                else {
                    return mismatch();
                };
                let Some(restored) = self.safe_path(destination) else { return mismatch() };
                let WorkspaceFileExecutionEffect::Restored { source, entry_name: receipt_entry, device, inode } =
                    &receipt.effect
                else {
                    return mismatch();
                };
                if !same_text(source, destination)
                    || !same_text(receipt_entry, entry_name)
                    || *device != expected_device
                    || *inode != expected_inode
                {
                    return mismatch();
                }
                if !self.identity_matches(&restored, expected_device, expected_inode) {
                    return VerificationStatus::unverified("the restored path does not match the approved entry");
                }
                if self.safe_trash_path(entry_name).is_some_and(|trash_item| self.files.exists(&trash_item)) {
                    return VerificationStatus::unverified("the Trash entry was not consumed by the restore");
                }
                VerificationStatus::verified("the restored item was read back with its approved identity")
            }
        }
    }
}

impl TypedActionVerifier for WorkspaceFileVerifier {
    fn verify<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        result: &'a ActionExecutionResult,
        _context: &'a ScreenContext,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, VerificationStatus> {
        Box::pin(async move { self.verify_result(approved_action, result) })
    }
}

fn receipt_matches(effect: &WorkspaceFileExecutionEffect, action: &ExecutableAction) -> bool {
    let Operation::Transform { command, .. } = &action.operation else { return false };
    match (command, &action.postcondition, effect) {
        (
            FileTransform::CreateUtf8File { path, contents },
            Postcondition::FileContents(_),
            WorkspaceFileExecutionEffect::CreatedFile { path: receipt_path, byte_count },
        ) => same_text(path, receipt_path) && contents.len() as i64 == *byte_count,
        (
            FileTransform::CreateDirectory { path },
            Postcondition::DirectoryExists,
            WorkspaceFileExecutionEffect::CreatedDirectory { path: receipt_path },
        ) => same_text(path, receipt_path),
        (
            FileTransform::Rename { path, destination },
            Postcondition::RenamedItem { device, inode },
            WorkspaceFileExecutionEffect::Renamed {
                source: receipt_source,
                destination: receipt_destination,
                device: receipt_device,
                inode: receipt_inode,
            },
        ) => {
            same_text(path, receipt_source)
                && same_text(destination, receipt_destination)
                && device == receipt_device
                && inode == receipt_inode
        }
        (
            FileTransform::MoveToTrash { path },
            Postcondition::TrashedItem { device, inode },
            WorkspaceFileExecutionEffect::Trashed { source, entry_name, device: receipt_device, inode: receipt_inode },
        ) => {
            same_text(path, source)
                && device == receipt_device
                && inode == receipt_inode
                && is_safe_trash_entry_name(entry_name)
        }
        (
            FileTransform::RestoreFromTrash { entry_name, destination },
            Postcondition::RenamedItem { device, inode },
            WorkspaceFileExecutionEffect::Restored {
                source,
                entry_name: receipt_entry,
                device: receipt_device,
                inode: receipt_inode,
            },
        ) => {
            same_text(destination, source)
                && same_text(entry_name, receipt_entry)
                && device == receipt_device
                && inode == receipt_inode
        }
        _ => false,
    }
}
