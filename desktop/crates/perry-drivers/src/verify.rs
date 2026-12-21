//! `RuntimeExecutableVerifier`: whether a Codex or Claude Code binary is the one Perry may run.
//!
//! Codex must hash to the pinned build of this system and report the pinned version. Claude Code
//! must be Anthropic's: on Windows the Authenticode signer, checked by perry-platform's
//! `CodeIdentity` (signature and chain); on Linux, which has no signatures, the SHA-256 Anthropic
//! publishes for that version (`perry_platform::claude_release`), and the binary must then report
//! that version.

use std::io::Read;
use std::path::Path;

use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_platform::claude_release::ClaudeReleases;
use perry_platform::code_identity::{CodeIdentity, ExpectedIdentity};
use perry_runtimes::cli_runtime::{ProcessProfile, run_process};
use perry_runtimes::codex_runtime::CodexRuntime;
use perry_runtimes::runtime_status::{RuntimeInstallationIdentity, RuntimeInstallationSource, RuntimeInstallationStatus};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::models::screen::resolved_path;

/// The Authenticode signer of Anthropic's Windows builds of Claude Code (checked on a signed
/// `claude.exe` 2.1.322: `build/evidence/e2/pins.txt`).
pub const ANTHROPIC_WINDOWS_SIGNER: &str = "Anthropic, PBC";

/// Seconds `--version` may take. Windows Defender scans an executable on its first run after it is
/// written, so a freshly installed or updated `claude.exe` 2.1.325 took 26.6 s to answer once.
const PROBE_TIMEOUT: f64 = if cfg!(windows) { 60.0 } else { 3.0 };
const MAXIMUM_OUTPUT_BYTES: usize = 16 * 1_024 * 1_024;

/// `codex(at:)`. `pinned_sha256` is the Codex build pinned for this system
/// (`perry_engine::brain::runtimes::codex_binary_sha256`); with none, nothing verifies.
pub async fn codex(executable: &Path, pinned_sha256: Option<&str>) -> Result<RuntimeInstallationStatus, BrainError> {
    cancel::check()?;
    let digest = sha256(executable).await?;
    let Some(digest) = digest.filter(|digest| pinned_sha256 == Some(digest.as_str())) else {
        return Ok(unverified("bundled Codex checksum does not match the pinned artifact"));
    };
    let version = CodexRuntime::PINNED_VERSION;
    match probe_version(executable).await {
        Ok(output) => {
            cancel::check()?;
            if output.exit_code != 0 || !output.stdout.contains(version) {
                return Ok(unverified(&format!("bundled Codex did not report version {version}")));
            }
            Ok(RuntimeInstallationStatus::Verified(RuntimeInstallationIdentity {
                source: RuntimeInstallationSource::Bundled,
                version: Some(version.into()),
                executable_path: Some(resolved_path(executable).to_string_lossy().into_owned()),
                artifact_sha256: Some(digest),
            }))
        }
        Err(BrainError::Cancelled) => Err(BrainError::Cancelled),
        Err(_) => Ok(unverified("bundled Codex identity probe failed")),
    }
}

/// `claude(at:)`.
pub async fn claude(
    executable: &Path,
    code_identity: Option<&dyn CodeIdentity>,
) -> Result<RuntimeInstallationStatus, BrainError> {
    cancel::check()?;
    let resolved = resolved_path(executable);
    let published = if cfg!(target_os = "linux") {
        match ClaudeReleases::system().verify(&resolved).await {
            Ok(version) => Some(version),
            Err(_) => {
                cancel::check()?;
                return Ok(unverified("Claude Code does not match a build Anthropic published"));
            }
        }
    } else {
        None
    };
    let identity_verified = published.is_some() || is_signed_by_anthropic(&resolved, code_identity);
    cancel::check()?;
    if !identity_verified {
        return Ok(unverified("Claude Code is not signed by Anthropic"));
    }
    let output = match probe_version(&resolved).await {
        Ok(output) => output,
        Err(BrainError::Cancelled) => return Err(BrainError::Cancelled),
        Err(_) => return Ok(unverified("Claude Code identity probe failed")),
    };
    cancel::check()?;
    let version = output.stdout.trim();
    if output.exit_code != 0 || version.is_empty() {
        return Ok(unverified("Claude Code did not provide a verifiable version"));
    }
    if published.as_deref().is_some_and(|published| version.split_whitespace().next() != Some(published)) {
        return Ok(unverified("Claude Code reported a version other than the one Anthropic published"));
    }
    let Some(digest) = sha256(&resolved).await? else {
        return Ok(unverified("Claude Code did not provide a verifiable version"));
    };
    Ok(RuntimeInstallationStatus::Verified(RuntimeInstallationIdentity {
        source: RuntimeInstallationSource::OfficialCli,
        version: Some(version.into()),
        executable_path: Some(resolved.to_string_lossy().into_owned()),
        artifact_sha256: Some(digest),
    }))
}

/// `isSignedByAnthropic`: on Windows, a valid Authenticode signature by Anthropic; never
/// elsewhere.
pub fn is_signed_by_anthropic(executable: &Path, code_identity: Option<&dyn CodeIdentity>) -> bool {
    let Some(code_identity) = code_identity else { return false };
    cfg!(windows)
        && code_identity
            .verify(
                &resolved_path(executable),
                &ExpectedIdentity { signer: Some(ANTHROPIC_WINDOWS_SIGNER.into()), sha256: None },
            )
            .is_ok()
}

/// `sha256(at:)`: the lowercase hex digest, or `None` when the file cannot be read. Cancelling the
/// caller stops the read.
pub async fn sha256(path: &Path) -> Result<Option<String>, BrainError> {
    cancel::check()?;
    let token = cancel::current();
    let path = path.to_path_buf();
    let read = tokio::task::spawn_blocking(move || {
        let cancelled = || token.as_ref().is_some_and(|token| token.is_cancelled());
        let mut file = std::fs::File::open(&path).ok()?;
        let mut hash = Sha256::new();
        let mut chunk = vec![0u8; 1_048_576];
        loop {
            if cancelled() {
                return None;
            }
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => hash.update(&chunk[..count]),
                Err(_) => return None,
            }
        }
        Some(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>())
    });
    let digest = read.await.ok().flatten();
    cancel::check()?;
    Ok(digest)
}

async fn probe_version(executable: &Path) -> Result<perry_runtimes::cli_runtime::ProcessOutput, BrainError> {
    let token = CancellationToken::new();
    let caller = cancel::current();
    let arguments = ["--version".to_owned()];
    let run = run_process(
        executable,
        &arguments,
        PROBE_TIMEOUT,
        None,
        &ProcessProfile::Standard,
        MAXIMUM_OUTPUT_BYTES,
        &token,
    );
    let mut run = std::pin::pin!(run);
    let caller_cancelled = async {
        match &caller {
            Some(caller) => caller.cancelled().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        output = &mut run => output.map_err(|error| BrainError::other(error.to_string())),
        _ = caller_cancelled => {
            token.cancel();
            let _ = run.await;
            Err(BrainError::Cancelled)
        }
    }
}

fn unverified(reason: &str) -> RuntimeInstallationStatus {
    RuntimeInstallationStatus::Unverified { reason: reason.into() }
}
