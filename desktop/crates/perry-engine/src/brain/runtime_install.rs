//! `RuntimeInstaller`: fetches a pinned runtime build into Perry's data folder the first time the
//! person sets up the brain that needs it: `llama-server` for the on-device brain, Codex for
//! ChatGPT. The Mac bundles both instead.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use perry_platform::child_process::is_executable_file;
use sha2::{Digest, Sha256};

use super::local::downloader::{DownloadError, ModelDownloader};
use super::local::engine::{self, LLAMA_SERVER_PINS, LLAMA_SERVER_VERSION};
use super::runtimes::{CODEX_RUNTIME_PINS, CODEX_RUNTIME_VERSION, RuntimePin};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    Download(DownloadError),
    /// An archive entry or link that would land outside the runtime's folder.
    UnsafeArchive(String),
    Unpack(String),
    NoServer,
    /// The unpacked program is not the pinned build.
    ProgramMismatch,
}

impl InstallError {
    /// What went wrong, naming the download, such as "engine" or "ChatGPT connection".
    pub fn message(&self, download: &str) -> String {
        match self {
            Self::Download(DownloadError::ChecksumMismatch(_)) | Self::ProgramMismatch => {
                format!("The {download} download didn’t match the build Perry expects, so I deleted it.")
            }
            Self::Download(_) => format!("The {download} download stopped."),
            Self::UnsafeArchive(_) | Self::Unpack(_) | Self::NoServer => {
                format!("I couldn’t unpack the {download} download.")
            }
        }
    }
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message("runtime"))
    }
}

impl std::error::Error for InstallError {}

impl From<std::io::Error> for InstallError {
    fn from(error: std::io::Error) -> Self {
        Self::Unpack(error.to_string())
    }
}

/// One pinned build: where to fetch it, the archive's SHA-256, and the program inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedArchive {
    pub version: String,
    pub asset: String,
    pub url: String,
    pub sha256: String,
    /// The program's file name inside the archive.
    pub entry: String,
    /// The program's SHA-256, when the pin records one.
    pub entry_sha256: Option<String>,
}

impl PinnedArchive {
    fn from_pin(version: &str, pin: &RuntimePin, entry: &str) -> Self {
        Self {
            version: version.into(),
            asset: pin.asset.into(),
            url: pin.url.into(),
            sha256: pin.archive_sha256.into(),
            entry: pin.binary.map_or(entry, |(name, _)| name).into(),
            entry_sha256: pin.binary.map(|(_, sha256)| sha256.into()),
        }
    }

    /// The Vulkan `llama-server` build pinned for this system. It loads the Vulkan backend only
    /// when a loader is present and otherwise runs on the CPU backends it carries.
    pub fn engine() -> Option<Self> {
        RuntimePin::for_this_system(LLAMA_SERVER_PINS)
            .map(|pin| Self::from_pin(LLAMA_SERVER_VERSION, pin, engine::binary_name()))
    }

    /// The Codex build pinned for this system.
    pub fn codex() -> Option<Self> {
        RuntimePin::for_this_system(CODEX_RUNTIME_PINS)
            .map(|pin| Self::from_pin(CODEX_RUNTIME_VERSION, pin, codex_program_name()))
    }
}

/// `codex`, or `codex.exe` on Windows: the name the installed Codex program gets.
pub fn codex_program_name() -> &'static str {
    if cfg!(windows) { "codex.exe" } else { "codex" }
}

fn codex_root(data: &Path) -> PathBuf {
    data.join("Codex")
}

/// Where the pinned Codex lands in `data`: `<data>/Codex/<version>/codex`.
pub fn codex_program(data: &Path) -> PathBuf {
    codex_root(data).join(CODEX_RUNTIME_VERSION).join(codex_program_name())
}

/// One install per runtime folder at a time.
fn turn(root: &Path) -> Arc<tokio::sync::Mutex<()>> {
    static TURNS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Mutex::default);
    TURNS.lock().unwrap_or_else(PoisonError::into_inner).entry(root.to_path_buf()).or_default().clone()
}

#[derive(Clone)]
pub struct RuntimeInstaller {
    pub archive: PinnedArchive,
    /// The build unpacks into `<root>/<version>`.
    pub root: PathBuf,
    /// The program's name once installed.
    pub program: String,
    pub downloader: ModelDownloader,
}

impl RuntimeInstaller {
    /// `llama-server` into `<data>/Engine/<version>`.
    pub fn engine(data: &Path, downloader: ModelDownloader) -> Option<Self> {
        PinnedArchive::engine().map(|archive| Self {
            archive,
            root: data.join("Engine"),
            program: engine::binary_name().into(),
            downloader,
        })
    }

    /// Codex into `<data>/Codex/<version>`, apart from `<data>/CodexRuntime`, Codex's own home.
    pub fn codex(data: &Path, downloader: ModelDownloader) -> Option<Self> {
        PinnedArchive::codex().map(|archive| Self {
            archive,
            root: codex_root(data),
            program: codex_program_name().into(),
            downloader,
        })
    }

    pub fn folder(&self) -> PathBuf {
        self.root.join(&self.archive.version)
    }

    /// The installed program, when a whole build is in place.
    pub fn installed(&self) -> Option<PathBuf> {
        let program = self.folder().join(&self.program);
        is_executable_file(&program).then_some(program)
    }

    /// Downloads, verifies and unpacks the build unless it is already installed. The archive is
    /// unpacked beside the final folder and moved into place in one rename, so an interrupted
    /// attempt never looks installed and the next attempt starts clean. `progress` gets the bytes
    /// received and the total; it reports the whole archive once more just before unpacking.
    /// A dropped install cannot stop an unpack that already started, so the next one waits for it.
    pub async fn install(&self, progress: impl Fn(i64, i64)) -> Result<PathBuf, InstallError> {
        let turn = turn(&self.root).lock_owned().await;
        if let Some(program) = self.installed() {
            return Ok(program);
        }
        std::fs::create_dir_all(&self.root)?;
        let archive = self.root.join(&self.archive.asset);
        if archive.exists() && sha256_file(&archive)? != self.archive.sha256.to_lowercase() {
            std::fs::remove_file(&archive)?;
        }
        if !archive.exists() {
            let part = self.root.join(format!("{}.part", self.archive.asset));
            self.downloader
                .fetch_url(&self.archive.url, None, &self.archive.sha256, &part, &archive, &progress)
                .await
                .map_err(InstallError::Download)?;
        }
        let size = std::fs::metadata(&archive)?.len() as i64;
        progress(size, size);
        let staging = self.root.join(format!("{}.unpacking", self.archive.version));
        let (unpacked, _turn) = {
            let (archive, staging, entry) = (archive.clone(), staging.clone(), self.archive.entry.clone());
            tokio::task::spawn_blocking(move || (unpack(&archive, &staging, &entry), turn))
                .await
                .map_err(|error| InstallError::Unpack(error.to_string()))?
        };
        let result = unpacked.and_then(|folder| {
            let program = folder.join(&self.program);
            if self.archive.entry != self.program {
                std::fs::rename(folder.join(&self.archive.entry), &program)?;
            }
            if let Some(expected) = &self.archive.entry_sha256
                && sha256_file(&program)? != expected.to_lowercase()
            {
                return Err(InstallError::ProgramMismatch);
            }
            let target = self.folder();
            if target.exists() {
                std::fs::remove_dir_all(&target)?;
            }
            std::fs::rename(&folder, &target)?;
            self.installed().ok_or(InstallError::NoServer)
        });
        let _ = std::fs::remove_dir_all(&staging);
        if result.is_ok() {
            let _ = std::fs::remove_file(&archive);
        }
        result
    }
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn tar() -> std::process::Command {
    #[cfg(windows)]
    {
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        std::process::Command::new(system.join("System32").join("tar.exe"))
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("tar")
    }
}

/// Unpacks `archive` into a fresh `staging` folder and returns the folder that holds `entry`:
/// `staging` itself or one folder directly inside it.
pub fn unpack(archive: &Path, staging: &Path, entry: &str) -> Result<PathBuf, InstallError> {
    let listing = tar().arg("-tf").arg(archive).output()?;
    if !listing.status.success() {
        return Err(InstallError::Unpack(String::from_utf8_lossy(&listing.stderr).into_owned()));
    }
    let entries = String::from_utf8_lossy(&listing.stdout).into_owned();
    if let Some(name) = entries.lines().find(|name| !stays_inside(name)) {
        return Err(InstallError::UnsafeArchive(name.to_owned()));
    }
    if staging.exists() {
        std::fs::remove_dir_all(staging)?;
    }
    std::fs::create_dir_all(staging)?;
    let extracted = tar().arg("-xf").arg(archive).arg("-C").arg(staging).output()?;
    if !extracted.status.success() {
        return Err(InstallError::Unpack(String::from_utf8_lossy(&extracted.stderr).into_owned()));
    }
    check_links(staging, 0)?;
    let mut folders = vec![staging.to_path_buf()];
    for item in std::fs::read_dir(staging)? {
        let item = item?;
        if item.file_type()?.is_dir() {
            folders.push(item.path());
        }
    }
    folders.into_iter().find(|folder| is_executable_file(&folder.join(entry))).ok_or(InstallError::NoServer)
}

/// Whether an archive entry name stays inside the folder it unpacks into.
pub fn stays_inside(entry: &str) -> bool {
    !entry.starts_with(['/', '\\'])
        && !entry.contains(':')
        && entry.split(['/', '\\']).all(|component| component != "..")
}

fn check_links(folder: &Path, depth: usize) -> Result<(), InstallError> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            let target = std::fs::read_link(&path)?;
            if !link_stays_inside(&target, depth) {
                return Err(InstallError::UnsafeArchive(format!("{} -> {}", path.display(), target.display())));
            }
        } else if metadata.is_dir() {
            check_links(&path, depth + 1)?;
        } else if hard_linked(&metadata) {
            return Err(InstallError::UnsafeArchive(path.display().to_string()));
        }
    }
    Ok(())
}

fn link_stays_inside(target: &Path, depth: usize) -> bool {
    let mut level = depth as isize;
    for component in target.components() {
        match component {
            Component::Normal(_) => level += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                level -= 1;
                if level < 0 {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

#[cfg(unix)]
fn hard_linked(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.nlink() > 1
}

#[cfg(not(unix))]
fn hard_linked(_: &std::fs::Metadata) -> bool {
    false
}
