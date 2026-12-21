use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use sha2::{Digest, Sha256};
use url::Url;

use super::acp_agent::AcpAgent;
use crate::error::BrainError;
use crate::http::{HttpDataLoading, HttpRequest, ReqwestLineStreaming};
use crate::json_value::{JsonLookup, JsonValue};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Distribution {
    Package {
        launcher: String,
        package: String,
        arguments: Vec<String>,
        environment: BTreeMap<String, String>,
    },
    Binary {
        archive: Url,
        sha256: Option<String>,
        command: String,
        arguments: Vec<String>,
        environment: BTreeMap<String, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Ready(AcpAgent),
    Download {
        archive: Url,
        sha256: String,
        command: String,
        arguments: Vec<String>,
        environment: BTreeMap<String, String>,
    },
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpRegistryEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub distributions: Vec<Distribution>,
}

impl AcpRegistryEntry {
    pub fn new(id: &str, name: &str, version: &str, summary: &str, distributions: Vec<Distribution>) -> Self {
        Self { id: id.into(), name: name.into(), version: version.into(), summary: summary.into(), distributions }
    }

    pub fn availability(&self, launcher: impl Fn(&str) -> Option<PathBuf>) -> Availability {
        let mut reasons = Vec::new();
        for distribution in &self.distributions {
            match distribution {
                Distribution::Package { launcher: tool, package, arguments, environment } => {
                    let Some(executable) = launcher(tool) else {
                        reasons.push(if tool == "npx" { "Needs Node.js (npx)." } else { "Needs uv (uvx)." });
                        continue;
                    };
                    let mut all =
                        if tool == "npx" { vec!["-y".to_owned(), package.clone()] } else { vec![package.clone()] };
                    all.extend(arguments.iter().cloned());
                    return Availability::Ready(
                        AcpAgent::new(&self.name, executable.to_string_lossy(), all)
                            .id(format!("registry.{}", self.id))
                            .environment(environment.clone()),
                    );
                }
                Distribution::Binary { archive, sha256, command, arguments, environment } => {
                    let Some(sha256) = sha256.as_ref().filter(|sum| !sum.is_empty()) else {
                        reasons.push("The registry gives no checksum, so Perry won’t download it.");
                        continue;
                    };
                    return Availability::Download {
                        archive: archive.clone(),
                        sha256: sha256.clone(),
                        command: command.clone(),
                        arguments: arguments.clone(),
                        environment: environment.clone(),
                    };
                }
            }
        }
        Availability::Unavailable(
            reasons
                .first()
                .map(|reason| (*reason).to_owned())
                .unwrap_or_else(|| format!("No build for this {}.", perry_core::machine::COMPUTER)),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpInstallError {
    ChecksumMismatch,
    UnpackFailed,
    MissingCommand,
    UnsafeName,
}

impl std::fmt::Display for AcpInstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ChecksumMismatch => "The download didn’t match the registry’s checksum, so Perry deleted it.",
            Self::UnpackFailed => "Perry couldn’t unpack the agent.",
            Self::MissingCommand => "The agent’s program wasn’t where the registry said.",
            Self::UnsafeName => "The registry entry has a name Perry can’t use as a folder.",
        })
    }
}

pub const REGISTRY_URL: &str = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// The registry's key for the machine this build runs on, as `darwin-aarch64`.
pub fn current_platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = std::env::consts::ARCH;
    format!("{os}-{arch}")
}

fn strings(value: Option<&JsonValue>) -> Vec<String> {
    value
        .arr()
        .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn environment(value: Option<&JsonValue>) -> BTreeMap<String, String> {
    value
        .obj()
        .map(|map| {
            map.iter().filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_owned()))).collect()
        })
        .unwrap_or_default()
}

/// `AcpRegistry`: the Agent Client Protocol registry of installable agents.
pub struct AcpRegistry;

impl AcpRegistry {
    pub async fn fetch(session: &dyn HttpDataLoading) -> Result<Vec<AcpRegistryEntry>, BrainError> {
        let mut request = HttpRequest::new(Url::parse(REGISTRY_URL).expect("valid registry URL"));
        request.timeout = Duration::from_secs(15);
        let (response, data) = session.data(request).await?;
        if !response.is_success() {
            return Err(BrainError::other("The operation couldn’t be completed. (NSURLErrorDomain error -1011.)"));
        }
        Ok(Self::parse_for(&data, &current_platform()))
    }

    /// The Mac's own view: binaries built for `darwin-aarch64`.
    pub fn parse(data: &[u8]) -> Vec<AcpRegistryEntry> {
        Self::parse_for(data, "darwin-aarch64")
    }

    pub fn parse_for(data: &[u8], platform: &str) -> Vec<AcpRegistryEntry> {
        let Ok(payload) = JsonValue::parse(data) else { return Vec::new() };
        let Some(agents) = payload.at("agents").arr() else { return Vec::new() };
        agents
            .iter()
            .filter_map(|agent| {
                let id = agent.at("id").str()?;
                let name = agent.at("name").str()?;
                let distribution = agent.get("distribution")?;
                let mut distributions = Vec::new();
                for tool in ["npx", "uvx"] {
                    let Some(entry) = distribution.get(tool) else { continue };
                    let Some(package) = entry.at("package").str() else { continue };
                    distributions.push(Distribution::Package {
                        launcher: tool.into(),
                        package: package.into(),
                        arguments: strings(entry.get("args")),
                        environment: environment(entry.get("env")),
                    });
                }
                let binary = distribution.get("binary").at(platform);
                if let Some(archive) = binary.at("archive").str().and_then(|raw| Url::parse(raw).ok())
                    && archive.scheme() == "https"
                    && let Some(command) = binary.at("cmd").str()
                {
                    distributions.push(Distribution::Binary {
                        archive,
                        sha256: binary.at("sha256").str().map(str::to_owned),
                        command: command.into(),
                        arguments: strings(binary.at("args")),
                        environment: environment(binary.at("env")),
                    });
                }
                if distributions.is_empty() {
                    return None;
                }
                Some(AcpRegistryEntry {
                    id: id.into(),
                    name: name.into(),
                    version: agent.at("version").str().unwrap_or("").into(),
                    summary: agent.at("description").str().unwrap_or("").into(),
                    distributions,
                })
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn install(
        entry: &AcpRegistryEntry,
        archive: &Url,
        sha256: &str,
        command: &str,
        arguments: Vec<String>,
        environment: BTreeMap<String, String>,
        root: &Path,
        session: &dyn HttpDataLoading,
    ) -> Result<AcpAgent, BrainError> {
        let version = if entry.version.is_empty() { "current" } else { entry.version.as_str() };
        if !Self::is_safe_component(&entry.id) || !Self::is_safe_component(version) {
            return Err(AcpInstallError::UnsafeName.into());
        }
        let mut request = HttpRequest::new(archive.clone());
        request.timeout = Duration::from_secs(120);
        let (response, bytes) = session.data(request).await?;
        if !response.is_success() {
            return Err(BrainError::other("The operation couldn’t be completed. (NSURLErrorDomain error -1011.)"));
        }
        let digest: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
        if digest != sha256.to_lowercase() {
            return Err(AcpInstallError::ChecksumMismatch.into());
        }

        let directory = root.join(&entry.id).join(version);
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory)?;
        let downloaded = tempfile_path("perry-acp-download");
        std::fs::write(&downloaded, &bytes)?;
        let status =
            tokio::process::Command::new("tar").arg("-xf").arg(&downloaded).arg("-C").arg(&directory).status().await;
        let _ = std::fs::remove_file(&downloaded);
        if !matches!(status, Ok(status) if status.success()) {
            return Err(AcpInstallError::UnpackFailed.into());
        }

        let resolved_directory = std::fs::canonicalize(&directory)?;
        let executable = std::fs::canonicalize(directory.join(command)).map_err(|_| AcpInstallError::MissingCommand)?;
        if !executable.starts_with(&resolved_directory)
            || executable == resolved_directory
            || !is_executable(&executable)
        {
            return Err(AcpInstallError::MissingCommand.into());
        }
        Ok(AcpAgent::new(&entry.name, display_path(&executable), arguments)
            .id(format!("registry.{}", entry.id))
            .environment(environment))
    }

    pub fn is_safe_component(value: &str) -> bool {
        static SAFE: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new("^[A-Za-z0-9._+-]+$").expect("valid pattern"));
        value != "." && value != ".." && !value.is_empty() && SAFE.is_match(value)
    }

    pub fn default_session() -> ReqwestLineStreaming {
        ReqwestLineStreaming::shared()
    }
}

fn tempfile_path(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{prefix}-{}", perry_core::uuid_string(uuid::Uuid::new_v4())))
}

/// A canonical path as the user would type it: no `\\?\` prefix on Windows.
pub(crate) fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    text.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(text)
}

/// `FileManager.isExecutableFile(atPath:)`; on Windows, any regular file.
pub fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else { return false };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
