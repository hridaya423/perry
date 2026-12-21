//! Whether a Linux `claude` binary is one Anthropic published. Linux binaries carry no signature,
//! so Perry checks the file it will run against the per-version manifest on Anthropic's release
//! host, the same SHA-256 Claude Code's own installer checks (`https://claude.ai/install.sh`).
//! Anything that cannot be checked is refused.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::code_identity::sha256_file;
use crate::service::{ServiceError, ServiceResult};

pub const RELEASES: &str = "https://downloads.claude.ai/claude-code-releases";
const RELEASE_HOST: &str = "downloads.claude.ai";
const MAXIMUM_MANIFEST_BYTES: usize = 1_048_576;

/// One platform's entry in a release manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    pub size: u64,
    pub sha256: String,
}

/// The manifest platforms this machine's binary can be: glibc and musl builds of its architecture.
pub fn platforms() -> &'static [&'static str] {
    if cfg!(target_arch = "aarch64") { &["linux-arm64", "linux-arm64-musl"] } else { &["linux-x64", "linux-x64-musl"] }
}

/// The version the native installer names an installed binary after:
/// `~/.local/share/claude/versions/<version>`. Nothing else names a version Perry can check.
pub fn version_from_path(resolved: &Path) -> Option<String> {
    let name = resolved.file_name()?.to_str()?;
    let parent = resolved.parent()?.file_name()?.to_str()?;
    (parent == "versions" && is_version(name)).then(|| name.to_owned())
}

fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// This machine's entries in `version`'s manifest. A manifest for another version, or one that
/// lists none of this machine's platforms, gives nothing to trust.
pub fn parse_manifest(body: &[u8], version: &str) -> ServiceResult<Vec<Published>> {
    let manifest: Value =
        serde_json::from_slice(body).map_err(|error| ServiceError::Failed(format!("release manifest: {error}")))?;
    if manifest.get("version").and_then(Value::as_str) != Some(version) {
        return Err(ServiceError::Denied(format!("the release manifest is not for Claude Code {version}")));
    }
    let listed: Vec<Published> = platforms()
        .iter()
        .filter_map(|platform| manifest.get("platforms")?.get(*platform))
        .filter_map(|entry| {
            let sha256 = entry.get("checksum")?.as_str()?;
            let size = entry.get("size")?.as_u64()?;
            let valid = sha256.len() == 64 && sha256.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
            valid.then(|| Published { size, sha256: sha256.to_owned() })
        })
        .collect();
    if listed.is_empty() {
        return Err(ServiceError::NotAvailable(format!("Claude Code {version} lists no build for this machine")));
    }
    Ok(listed)
}

/// Whether the file at `resolved` is byte for byte one of `published`: its size first, then its
/// SHA-256. An unreadable file is not. A digest is reused only while the file's device, inode,
/// size, modification and change times all stay the same, so any write is hashed again.
pub fn is_published(resolved: &Path, published: &[Published]) -> bool {
    let Ok(metadata) = std::fs::metadata(resolved) else { return false };
    if !metadata.is_file() || !published.iter().any(|entry| entry.size == metadata.len()) {
        return false;
    }
    digest(resolved, &metadata)
        .is_some_and(|digest| published.iter().any(|entry| entry.size == metadata.len() && entry.sha256 == digest))
}

type Stamp = (PathBuf, u64, Option<std::time::SystemTime>, [i64; 4]);

static DIGESTS: Mutex<Vec<(Stamp, String)>> = Mutex::new(Vec::new());

#[cfg(unix)]
fn change_marker(metadata: &std::fs::Metadata) -> [i64; 4] {
    use std::os::unix::fs::MetadataExt;
    [metadata.dev() as i64, metadata.ino() as i64, metadata.ctime(), metadata.ctime_nsec()]
}

#[cfg(not(unix))]
fn change_marker(_: &std::fs::Metadata) -> [i64; 4] {
    [0; 4]
}

fn digest(resolved: &Path, metadata: &std::fs::Metadata) -> Option<String> {
    let stamp: Stamp = (resolved.to_path_buf(), metadata.len(), metadata.modified().ok(), change_marker(metadata));
    let remembered = DIGESTS
        .lock()
        .ok()
        .and_then(|digests| digests.iter().find(|(seen, _)| *seen == stamp).map(|(_, digest)| digest.clone()));
    if remembered.is_some() {
        return remembered;
    }
    let digest = sha256_file(resolved).ok()?;
    let after = std::fs::metadata(resolved).ok()?;
    let unchanged = after.len() == stamp.1 && after.modified().ok() == stamp.2 && change_marker(&after) == stamp.3;
    if unchanged && let Ok(mut digests) = DIGESTS.lock() {
        digests.retain(|(seen, _)| seen.0 != stamp.0);
        digests.truncate(15);
        digests.push((stamp, digest.clone()));
    }
    Some(digest)
}

/// How a manifest response is read: only a 200 from Anthropic's release host counts. A redirect is
/// refused, wherever it points; a 404 or 403 means the version is not listed.
pub fn classify(status: u16, host: Option<&str>) -> ServiceResult<()> {
    if host != Some(RELEASE_HOST) {
        return Err(ServiceError::Denied("the release manifest did not come from Anthropic's release host".into()));
    }
    match status {
        200 => Ok(()),
        300..=399 => Err(ServiceError::Denied("the release manifest redirected".into())),
        403 | 404 => Err(ServiceError::NotAvailable("this Claude Code version is not listed".into())),
        other => Err(ServiceError::Failed(format!("the release host answered {other}"))),
    }
}

/// The manifests, fetched over HTTPS and kept per version. A published checksum never changes,
/// so the manifest is cached; the verdict for a file is never cached, so a changed file is
/// hashed again.
#[derive(Debug, Clone)]
pub struct ClaudeReleases {
    base: String,
    cache: Option<PathBuf>,
}

impl ClaudeReleases {
    pub fn new(base: impl Into<String>, cache: Option<PathBuf>) -> Self {
        Self { base: base.into(), cache }
    }

    /// Anthropic's release host, cached under `$XDG_CACHE_HOME/perry/claude-releases`.
    pub fn system() -> Self {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .map(|root| root.join("perry").join("claude-releases"));
        Self::new(RELEASES, cache)
    }

    fn cache_file(&self, version: &str) -> Option<PathBuf> {
        Some(self.cache.as_ref()?.join(format!("{version}.json")))
    }

    pub fn cached(&self, version: &str) -> Option<Vec<Published>> {
        let text = std::fs::read(self.cache_file(version)?).ok()?;
        serde_json::from_slice(&text).ok().filter(|listed: &Vec<Published>| !listed.is_empty())
    }

    fn store(&self, version: &str, listed: &[Published]) {
        let Some(file) = self.cache_file(version) else { return };
        let Ok(text) = serde_json::to_vec(listed) else { return };
        if file.parent().is_some_and(|parent| std::fs::create_dir_all(parent).is_ok()) {
            let partial = file.with_extension("json.partial");
            if std::fs::write(&partial, text).is_ok() {
                let _ = std::fs::rename(partial, file);
            }
        }
    }

    /// This machine's entries for `version`: from the cache, else from the release host.
    pub async fn published(&self, version: &str) -> ServiceResult<Vec<Published>> {
        if let Some(listed) = self.cached(version) {
            return Ok(listed);
        }
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        let url = format!("{}/{version}/manifest.json", self.base);
        let response = client.get(&url).send().await.map_err(|error| ServiceError::Failed(error.to_string()))?;
        classify(response.status().as_u16(), response.url().host_str())?;
        let body = response.bytes().await.map_err(|error| ServiceError::Failed(error.to_string()))?;
        if body.len() > MAXIMUM_MANIFEST_BYTES {
            return Err(ServiceError::Failed("the release manifest is too large".into()));
        }
        let listed = parse_manifest(&body, version)?;
        self.store(version, &listed);
        Ok(listed)
    }

    /// The version of the Anthropic build at `executable`, after resolving links; refused when the
    /// file is not one Anthropic published for that version or the manifest cannot be had.
    pub async fn verify(&self, executable: &Path) -> ServiceResult<String> {
        let (resolved, version) = installed(executable)?;
        let published = self.published(&version).await?;
        let checked = resolved.clone();
        let matched = tokio::task::spawn_blocking(move || is_published(&checked, &published)).await.unwrap_or(false);
        if matched { Ok(version) } else { Err(mismatch(&resolved)) }
    }

    /// `verify` from the cached manifest alone, for callers that cannot wait on the network.
    pub fn verify_cached(&self, executable: &Path) -> ServiceResult<String> {
        let (resolved, version) = installed(executable)?;
        let published = self
            .cached(&version)
            .ok_or_else(|| ServiceError::NotAvailable(format!("no checksum fetched yet for Claude Code {version}")))?;
        if is_published(&resolved, &published) { Ok(version) } else { Err(mismatch(&resolved)) }
    }
}

fn installed(executable: &Path) -> ServiceResult<(PathBuf, String)> {
    let resolved = std::fs::canonicalize(executable)
        .map_err(|error| ServiceError::Failed(format!("{}: {error}", executable.display())))?;
    let version = version_from_path(&resolved).ok_or_else(|| {
        ServiceError::Denied(format!("{} is not where Claude Code's installer puts a release", resolved.display()))
    })?;
    Ok((resolved, version))
}

fn mismatch(resolved: &Path) -> ServiceError {
    ServiceError::Denied(format!("{} does not match Anthropic's published checksum", resolved.display()))
}
