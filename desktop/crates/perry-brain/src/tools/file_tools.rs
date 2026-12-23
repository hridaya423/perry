use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use perry_core::{Date, TrustTier};

use crate::error::BrainError;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ToolCall, ToolSpec};
use crate::talk::tool_surface::ToolSurface;
use crate::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};

#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceEntry {
    pub path: String,
    pub is_directory: bool,
    pub byte_count: i64,
    pub modified: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFileError {
    pub message: String,
}

impl WorkspaceFileError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl std::fmt::Display for WorkspaceFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn fail<T>(message: impl Into<String>) -> Result<T, BrainError> {
    Err(BrainError::Workspace(WorkspaceFileError::new(message)))
}

/// `URL.standardizedFileURL`: `.` and `..` removed lexically.
fn standardized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::RootDir | Component::Prefix(_)) | None) {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// `resolvingSymlinksInPath().standardizedFileURL`: the real path when it exists, else the lexical one.
fn resolved(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| standardized(path))
}

fn display(path: &Path) -> String {
    crate::providers::acp_registry::display_path(path)
}

/// `LocalWorkspaceFiles`: file access confined to one folder, symlinks included.
#[derive(Debug, Clone)]
pub struct LocalWorkspaceFiles {
    root: PathBuf,
}

impl LocalWorkspaceFiles {
    pub const MAXIMUM_WRITE_BYTES: usize = 8 * 1_024 * 1_024;
    pub const MAXIMUM_READ_BYTES: usize = 8 * 1_024 * 1_024;

    pub fn new(root: &Path) -> Result<Self, BrainError> {
        let resolved_root = resolved(root);
        if !resolved_root.is_dir() {
            return fail(format!("workspace root does not exist: {}", display(root)));
        }
        Ok(Self { root: resolved_root })
    }

    fn inside(&self, path: &Path) -> bool {
        path.starts_with(&self.root)
    }

    fn resolve(&self, relative: &str, create: bool) -> Result<PathBuf, BrainError> {
        let trimmed = relative.trim_matches(|c: char| {
            c == '\t'
                || (c.is_whitespace()
                    && !matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'))
        });
        if trimmed.is_empty() || trimmed == "/" {
            return Ok(self.root.clone());
        }
        if trimmed.starts_with('/')
            || trimmed.contains('\0')
            || Path::new(trimmed).has_root()
            || Path::new(trimmed).is_absolute()
        {
            return fail("path must be relative to the workspace");
        }
        let candidate = standardized(&self.root.join(trimmed));
        if !self.inside(&candidate) {
            return fail(format!("path escapes the workspace: {trimmed}"));
        }
        if create {
            let parent = candidate.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
            let real_parent = resolved(&parent);
            if !self.inside(&real_parent) {
                return fail(format!("path escapes the workspace: {trimmed}"));
            }
            if !real_parent.is_dir() {
                return fail(format!("parent directory does not exist: {}", display(&parent)));
            }
            let Some(name) = candidate.file_name() else { return Ok(real_parent) };
            return Ok(real_parent.join(name));
        }
        let real = resolved(&candidate);
        if !self.inside(&real) {
            return fail(format!("path escapes the workspace: {trimmed}"));
        }
        Ok(real)
    }

    fn relative_path(&self, path: &Path) -> String {
        let real = resolved(path);
        match real.strip_prefix(&self.root) {
            Ok(rest) if rest.as_os_str().is_empty() => {
                path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            }
            Ok(rest) => rest
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    pub fn list(&self, path: &str) -> Result<Vec<WorkspaceEntry>, BrainError> {
        let url = self.resolve(if path.is_empty() { "." } else { path }, false)?;
        if !url.is_dir() {
            return fail(format!("not a directory: {path}"));
        }
        let mut entries = Vec::new();
        for child in std::fs::read_dir(&url)? {
            let child = child?;
            if child.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let metadata = std::fs::metadata(child.path())?;
            entries.push(WorkspaceEntry {
                path: self.relative_path(&child.path()),
                is_directory: metadata.is_dir(),
                byte_count: if metadata.is_file() { metadata.len() as i64 } else { 0 },
                modified: metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|elapsed| Date::from_unix(elapsed.as_secs_f64())),
            });
        }
        entries.sort_by(|a, b| perry_core::text::localized_case_insensitive_compare(&a.path, &b.path));
        Ok(entries)
    }

    pub fn read(&self, path: &str, max_bytes: i64) -> Result<(String, i64, bool), BrainError> {
        let url = self.resolve(path, false)?;
        let cap = (max_bytes.max(1) as usize).min(Self::MAXIMUM_READ_BYTES);
        let metadata = std::fs::metadata(&url)?;
        if !metadata.is_file() {
            return fail(format!("not a regular file: {path}"));
        }
        let byte_count = metadata.len() as i64;
        let mut data = Vec::new();
        std::fs::File::open(&url)?.take(cap as u64 + 1).read_to_end(&mut data)?;
        let truncated = data.len() > cap;
        data.truncate(cap);
        let Ok(text) = String::from_utf8(data) else { return fail(format!("not UTF-8 text: {path}")) };
        Ok((text, byte_count, truncated))
    }

    pub fn write(&self, path: &str, contents: &str) -> Result<(), BrainError> {
        if contents.len() > Self::MAXIMUM_WRITE_BYTES {
            return fail(format!("contents exceed {} bytes", Self::MAXIMUM_WRITE_BYTES));
        }
        let url = self.resolve(path, true)?;
        if url.exists() {
            return fail(format!("already exists: {path} — use files.overwrite"));
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&url)?;
        file.write_all(contents.as_bytes())?;
        Ok(())
    }

    pub fn overwrite(&self, path: &str, contents: &str) -> Result<Option<String>, BrainError> {
        if contents.len() > Self::MAXIMUM_WRITE_BYTES {
            return fail(format!("contents exceed {} bytes", Self::MAXIMUM_WRITE_BYTES));
        }
        let url = self.resolve(path, true)?;
        let exists = url.exists();
        let previous = if exists {
            std::fs::read(&url)
                .ok()
                .filter(|data| data.len() <= Self::MAXIMUM_WRITE_BYTES)
                .and_then(|data| String::from_utf8(data).ok())
        } else {
            None
        };
        let name = url.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let temporary = url.parent().unwrap_or(&self.root).join(format!(".{name}.perry-tmp"));
        crate::fs_util::write_atomic(&temporary, contents.as_bytes())?;
        crate::fs_util::replace_item(&url, &temporary)?;
        Ok(previous)
    }

    pub fn make_directory(&self, path: &str) -> Result<(), BrainError> {
        let mut url = self.resolve(path, false)?;
        let mut pending = Vec::new();
        while !url.exists() {
            pending.push(url.clone());
            url = url.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
            let relative = if url == self.root { ".".to_owned() } else { self.relative_path(&url) };
            self.resolve(&relative, false)?;
        }
        if !url.is_dir() {
            return fail(format!("a file is in the way: {path}"));
        }
        for directory in pending.iter().rev() {
            std::fs::create_dir(directory)?;
        }
        Ok(())
    }

    pub fn move_item(&self, source: &str, destination: &str) -> Result<(), BrainError> {
        let source_url = self.resolve(source, false)?;
        if !source_url.exists() {
            return fail(format!("no such file: {source}"));
        }
        let destination_url = self.resolve(destination, true)?;
        if destination_url.exists() {
            return fail(format!("destination exists: {destination}"));
        }
        std::fs::rename(&source_url, &destination_url)?;
        Ok(())
    }

    pub fn trash(&self, path: &str) -> Result<String, BrainError> {
        let url = self.resolve(path, false)?;
        if !url.exists() {
            return fail(format!("no such file: {path}"));
        }
        let relative = self.relative_path(&url);
        if relative == ".trash" || relative.starts_with(".trash/") {
            return fail(format!("already in trash: {path}"));
        }
        let trash = self.root.join(".trash");
        std::fs::create_dir_all(&trash)?;
        let stamp = (Date::now().unix() * 1000.0) as i64;
        let name = url.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let mut candidate = trash.join(format!("{stamp}-{name}"));
        let mut counter = 1;
        while candidate.exists() {
            counter += 1;
            candidate = trash.join(format!("{stamp}-{counter}-{name}"));
        }
        std::fs::rename(&url, &candidate)?;
        Ok(self.relative_path(&candidate))
    }
}

fn object_schema(properties: &[&str], required: &[&str], integer: Option<&str>) -> JsonValue {
    let mut fields = std::collections::BTreeMap::new();
    fields.insert("type".to_owned(), JsonValue::string("object"));
    fields.insert(
        "properties".to_owned(),
        JsonValue::object(properties.iter().map(|name| {
            let kind = if Some(*name) == integer { "integer" } else { "string" };
            (*name, JsonValue::object([("type", JsonValue::string(kind))]))
        })),
    );
    if !required.is_empty() {
        fields.insert(
            "required".to_owned(),
            JsonValue::Array(required.iter().map(|name| JsonValue::string(*name)).collect()),
        );
    }
    JsonValue::Object(fields)
}

fn json(call: &ToolCall, object: Vec<(&str, JsonValue)>) -> ToolResult {
    ToolResult::text(call.id.clone(), JsonValue::object(object).to_json_string(), false)
}

fn required_path(call: &ToolCall, key: &str) -> Result<String, BrainError> {
    match call.arguments.at(key).str() {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => fail(format!("missing {key}")),
    }
}

fn contents(call: &ToolCall) -> Result<String, BrainError> {
    call.arguments.at("contents").str().map(str::to_owned).map_or_else(|| fail("missing contents"), Ok)
}

fn undo(tool: &str, arguments: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::object([("tool", JsonValue::string(tool)), ("arguments", JsonValue::object(arguments))])
}

#[derive(Clone, Copy)]
enum FileTool {
    List,
    Read,
    Write,
    Overwrite,
    Mkdir,
    Move,
    Trash,
}

struct FileToolExecutor {
    tool: FileTool,
    spec: ToolSpec,
    backend: Arc<LocalWorkspaceFiles>,
}

/// `FileToolExecutors.make`: the `files.*` tools.
pub fn file_tool_executors(backend: LocalWorkspaceFiles) -> Vec<Arc<dyn ToolExecutor>> {
    let backend = Arc::new(backend);
    let agent = [ToolSurface::Agent];
    let path_only = || object_schema(&["path"], &["path"], None);
    let path_contents = || object_schema(&["path", "contents"], &["path", "contents"], None);
    let specs = [
        (
            FileTool::List,
            ToolSpec::new(
                "files.list",
                "List files and folders inside the workspace.",
                object_schema(&["path"], &[], None),
            )
            .surfaces(&agent)
            .read_only(true),
        ),
        (
            FileTool::Read,
            ToolSpec::new(
                "files.read",
                "Read a UTF-8 text file from the workspace.",
                object_schema(&["path", "maxBytes"], &["path"], Some("maxBytes")),
            )
            .surfaces(&agent)
            .read_only(true),
        ),
        (
            FileTool::Write,
            ToolSpec::new(
                "files.write",
                "Create a new UTF-8 file in the workspace. Fails if it exists.",
                path_contents(),
            )
            .tier(TrustTier::Yellow)
            .surfaces(&agent),
        ),
        (
            FileTool::Overwrite,
            ToolSpec::new(
                "files.overwrite",
                "Replace the contents of a workspace file (or create it).",
                path_contents(),
            )
            .tier(TrustTier::Yellow)
            .surfaces(&agent),
        ),
        (
            FileTool::Mkdir,
            ToolSpec::new("files.mkdir", "Create a directory in the workspace, including intermediates.", path_only())
                .tier(TrustTier::Yellow)
                .surfaces(&agent),
        ),
        (
            FileTool::Move,
            ToolSpec::new(
                "files.move",
                "Move or rename a file inside the workspace.",
                object_schema(&["source", "destination"], &["source", "destination"], None),
            )
            .tier(TrustTier::Yellow)
            .surfaces(&agent),
        ),
        (
            FileTool::Trash,
            ToolSpec::new(
                "files.trash",
                "Move a workspace file or folder to the workspace .trash (restorable via files.move).",
                path_only(),
            )
            .tier(TrustTier::Yellow)
            .surfaces(&agent),
        ),
    ];
    specs
        .into_iter()
        .map(|(tool, spec)| {
            Arc::new(FileToolExecutor { tool, spec, backend: backend.clone() }) as Arc<dyn ToolExecutor>
        })
        .collect()
}

#[async_trait]
impl ToolExecutor for FileToolExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        let backend = &self.backend;
        match self.tool {
            FileTool::List => {
                let entries = backend.list(call.arguments.at("path").str().unwrap_or("."))?;
                Ok(json(
                    &call,
                    vec![(
                        "entries",
                        JsonValue::Array(
                            entries
                                .iter()
                                .map(|entry| {
                                    JsonValue::object([
                                        ("path", JsonValue::string(&entry.path)),
                                        ("isDirectory", JsonValue::Bool(entry.is_directory)),
                                        ("byteCount", JsonValue::Number(entry.byte_count as f64)),
                                    ])
                                })
                                .collect(),
                        ),
                    )],
                ))
            }
            FileTool::Read => {
                let max_bytes = call.arguments.at("maxBytes").num().unwrap_or(256.0 * 1_024.0) as i64;
                let path = required_path(&call, "path")?;
                let (text, byte_count, truncated) = backend.read(&path, max_bytes)?;
                Ok(json(
                    &call,
                    vec![
                        ("path", JsonValue::string(path)),
                        ("text", JsonValue::string(text)),
                        ("byteCount", JsonValue::Number(byte_count as f64)),
                        ("truncated", JsonValue::Bool(truncated)),
                    ],
                ))
            }
            FileTool::Write => {
                let path = required_path(&call, "path")?;
                let contents = contents(&call)?;
                backend.write(&path, &contents)?;
                Ok(json(
                    &call,
                    vec![
                        ("path", JsonValue::string(&path)),
                        ("created", JsonValue::Bool(true)),
                        ("undo", undo("files.trash", vec![("path", JsonValue::string(&path))])),
                    ],
                ))
            }
            FileTool::Overwrite => {
                let path = required_path(&call, "path")?;
                let contents = contents(&call)?;
                let previous = backend.overwrite(&path, &contents)?;
                let mut fields = vec![("path", JsonValue::string(&path)), ("overwritten", JsonValue::Bool(true))];
                if let Some(previous) = previous {
                    fields.push((
                        "undo",
                        undo(
                            "files.overwrite",
                            vec![("path", JsonValue::string(&path)), ("contents", JsonValue::string(previous))],
                        ),
                    ));
                }
                Ok(json(&call, fields))
            }
            FileTool::Mkdir => {
                let path = required_path(&call, "path")?;
                backend.make_directory(&path)?;
                Ok(json(
                    &call,
                    vec![
                        ("path", JsonValue::string(&path)),
                        ("created", JsonValue::Bool(true)),
                        ("undo", undo("files.trash", vec![("path", JsonValue::string(&path))])),
                    ],
                ))
            }
            FileTool::Move => {
                let source = required_path(&call, "source")?;
                let destination = required_path(&call, "destination")?;
                backend.move_item(&source, &destination)?;
                Ok(json(
                    &call,
                    vec![
                        ("source", JsonValue::string(&source)),
                        ("destination", JsonValue::string(&destination)),
                        (
                            "undo",
                            undo(
                                "files.move",
                                vec![
                                    ("source", JsonValue::string(&destination)),
                                    ("destination", JsonValue::string(&source)),
                                ],
                            ),
                        ),
                    ],
                ))
            }
            FileTool::Trash => {
                let path = required_path(&call, "path")?;
                let trashed_to = backend.trash(&path)?;
                Ok(json(
                    &call,
                    vec![
                        ("path", JsonValue::string(&path)),
                        ("trashedTo", JsonValue::string(&trashed_to)),
                        (
                            "undo",
                            undo(
                                "files.move",
                                vec![
                                    ("source", JsonValue::string(&trashed_to)),
                                    ("destination", JsonValue::string(&path)),
                                ],
                            ),
                        ),
                    ],
                ))
            }
        }
    }
}
