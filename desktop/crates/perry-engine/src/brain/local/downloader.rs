//! `ModelDownloader`: fetches model files from Hugging Face, resumes partial files and checks
//! each file's SHA-256 against the repository's LFS record.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFile {
    pub repo: String,
    pub path: String,
    pub revision: String,
    pub size: i64,
    pub sha256: String,
}

impl ModelFile {
    pub fn url(&self) -> String {
        self.url_on(HUGGING_FACE)
    }

    fn url_on(&self, host: &str) -> String {
        format!("{host}/{}/resolve/{}/{}", self.repo, self.revision, self.path)
    }

    fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    NotEnoughSpace {
        needed: i64,
        available: i64,
    },
    NotInRepository(String),
    ChecksumMismatch(String),
    Http(i64),
    /// A transport or file failure, with its description.
    Failed(String),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(message) => f.write_str(message),
            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<std::io::Error> for DownloadError {
    fn from(error: std::io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<reqwest::Error> for DownloadError {
    fn from(error: reqwest::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

pub type FreeSpace = Arc<dyn Fn(&Path) -> Option<i64> + Send + Sync>;
pub type Progress = Arc<dyn Fn(i64, i64) + Send + Sync>;

pub const HUGGING_FACE: &str = "https://huggingface.co";

#[derive(Clone)]
pub struct ModelDownloader {
    pub client: reqwest::Client,
    /// `https://huggingface.co`; tests point it at a loopback server.
    pub host: String,
    /// Free bytes on the volume that holds a folder, `None` when unknown (no check is made).
    pub free_space: FreeSpace,
}

impl Default for ModelDownloader {
    fn default() -> Self {
        Self { client: reqwest::Client::new(), host: HUGGING_FACE.into(), free_space: Arc::new(available_capacity) }
    }
}

/// `ModelDownloader.availableCapacity`: bytes free to this user on the volume holding `path`.
#[cfg(any(windows, target_os = "linux"))]
pub fn available_capacity(path: &Path) -> Option<i64> {
    perry_platform::machine_probe::free_space(path).ok().and_then(|bytes| i64::try_from(bytes).ok())
}

/// `ModelDownloader.availableCapacity`: unknown off Windows and Linux.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn available_capacity(_: &Path) -> Option<i64> {
    None
}

impl ModelDownloader {
    pub const HEADROOM: i64 = 2 << 30;

    pub fn tree_url(&self, repo: &str, revision: &str) -> String {
        format!("{}/api/models/{repo}/tree/{revision}?recursive=true", self.host)
    }

    pub async fn files(&self, repo: &str, revision: &str, paths: &[String]) -> Result<Vec<ModelFile>, DownloadError> {
        let response = self.client.get(self.tree_url(repo, revision)).send().await?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(DownloadError::Http(status.into()));
        }
        let data = response.bytes().await?;
        let entries: Vec<serde_json::Value> =
            serde_json::from_slice(&data).map_err(|error| DownloadError::Failed(error.to_string()))?;
        paths
            .iter()
            .map(|path| {
                let lfs = entries
                    .iter()
                    .find(|entry| entry.get("path").and_then(|value| value.as_str()) == Some(path))
                    .and_then(|entry| entry.get("lfs"))
                    .filter(|lfs| !lfs.is_null())
                    .ok_or_else(|| DownloadError::NotInRepository(path.clone()))?;
                let oid = lfs.get("oid").and_then(|value| value.as_str());
                let size = lfs.get("size").and_then(|value| value.as_i64());
                let (Some(oid), Some(size)) = (oid, size) else {
                    return Err(DownloadError::Failed("The data couldn’t be read because it is missing.".into()));
                };
                Ok(ModelFile {
                    repo: repo.into(),
                    path: path.clone(),
                    revision: revision.into(),
                    size,
                    sha256: oid.into(),
                })
            })
            .collect()
    }

    pub async fn download(
        &self,
        files: &[ModelFile],
        directory: &Path,
        progress: Progress,
    ) -> Result<Vec<PathBuf>, DownloadError> {
        std::fs::create_dir_all(directory)?;
        let pending: Vec<&ModelFile> = files.iter().filter(|file| !is_complete(file, directory)).collect();
        let needed: i64 = pending.iter().map(|file| file.size - part_size(file, directory)).sum();
        if needed > 0
            && let Some(available) = (self.free_space)(directory)
            && available < needed + Self::HEADROOM
        {
            return Err(DownloadError::NotEnoughSpace { needed: needed + Self::HEADROOM, available });
        }
        let total: i64 = files.iter().map(|file| file.size).sum();
        let mut finished: i64 = files.iter().filter(|file| is_complete(file, directory)).map(|file| file.size).sum();
        progress(finished, total);
        for file in pending {
            let base = finished;
            let progress = progress.clone();
            self.fetch(file, directory, move |received| progress(base + received, total)).await?;
            finished += file.size;
        }
        Ok(files.iter().map(|file| destination(file, directory)).collect())
    }

    async fn fetch(&self, file: &ModelFile, directory: &Path, progress: impl Fn(i64)) -> Result<(), DownloadError> {
        let url = file.url_on(&self.host);
        let fetched = self
            .fetch_url(
                &url,
                Some(file.size),
                &file.sha256,
                &part_path(file, directory),
                &destination(file, directory),
                |received, _| progress(received),
            )
            .await;
        match fetched {
            Err(DownloadError::ChecksumMismatch(_)) => Err(DownloadError::ChecksumMismatch(file.path.clone())),
            other => other,
        }
    }

    /// Fetches `url` into `part`, resuming what an earlier attempt left there, checks the whole
    /// file's SHA-256, and only then renames it to `destination`. A mismatch deletes the part.
    /// `size` skips the request when the part is already that long; without it the response's
    /// length is the total. `progress` gets the bytes held so far and the total, 0 when unknown.
    pub async fn fetch_url(
        &self,
        url: &str,
        size: Option<i64>,
        sha256: &str,
        part: &Path,
        destination: &Path,
        progress: impl Fn(i64, i64),
    ) -> Result<(), DownloadError> {
        let mut handle = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(part)?;
        let mut hasher = Sha256::new();
        let mut offset: i64 = 0;
        let mut chunk = vec![0u8; 8 << 20];
        loop {
            let count = handle.read(&mut chunk)?;
            if count == 0 {
                break;
            }
            hasher.update(&chunk[..count]);
            offset += count as i64;
        }
        if size.is_none_or(|size| offset < size) {
            let mut request = self.client.get(url);
            if offset > 0 {
                request = request.header("Range", format!("bytes={offset}-"));
            }
            let response = request.send().await?;
            let mut received = offset;
            let length = response.content_length().map(|length| length as i64);
            let status = response.status().as_u16();
            match status {
                206 => {}
                200 => {
                    handle.set_len(0)?;
                    handle.seek(SeekFrom::Start(0))?;
                    hasher = Sha256::new();
                    received = 0;
                }
                416 if offset > 0 => {}
                status => return Err(DownloadError::Http(status.into())),
            }
            let total = match status {
                416 => offset,
                _ => size.or(length.map(|length| received + length)).unwrap_or(0),
            };
            progress(received, total);
            if status != 416 {
                let mut body = response.bytes_stream();
                while let Some(data) = body.next().await {
                    let data = data?;
                    handle.write_all(&data)?;
                    hasher.update(&data);
                    received += data.len() as i64;
                    progress(received, total);
                }
            }
        }
        drop(handle);
        let digest: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if digest != sha256.to_lowercase() {
            let _ = std::fs::remove_file(part);
            return Err(DownloadError::ChecksumMismatch(url.to_owned()));
        }
        std::fs::rename(part, destination)?;
        Ok(())
    }
}

fn destination(file: &ModelFile, directory: &Path) -> PathBuf {
    directory.join(file.file_name())
}

fn part_path(file: &ModelFile, directory: &Path) -> PathBuf {
    directory.join(format!("{}.part", file.file_name()))
}

fn size(path: &Path) -> i64 {
    std::fs::metadata(path).map(|metadata| metadata.len() as i64).unwrap_or(0)
}

fn is_complete(file: &ModelFile, directory: &Path) -> bool {
    size(&destination(file, directory)) == file.size
}

fn part_size(file: &ModelFile, directory: &Path) -> i64 {
    size(&part_path(file, directory))
}
