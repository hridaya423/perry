use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use perry_brain::cancel::CancelToken;
use perry_brain::error::BrainError;
use perry_drivers::models::screen::resolved_path;
use perry_drivers::verify::{self, ANTHROPIC_WINDOWS_SIGNER};
use perry_platform::code_identity::{CodeIdentity, ExpectedIdentity, Identity};
use perry_platform::service::{ServiceError, ServiceResult};
use perry_platform::testing::code_identity::FixedCodeIdentity;
use perry_runtimes::codex_runtime::CodexRuntime;
use perry_runtimes::runtime_status::{RuntimeInstallationSource, RuntimeInstallationStatus};

async fn pre_cancelled<F: std::future::Future>(future: F) -> F::Output {
    let token = CancelToken::new();
    token.cancel();
    token.scope(future).await
}

fn reason(status: &RuntimeInstallationStatus) -> &str {
    match status {
        RuntimeInstallationStatus::Unverified { reason } => reason,
        other => panic!("expected the executable to fail verification, got {other:?}"),
    }
}

/// A folder holding the fake runtime binary, which answers `--version` with its `version` file.
struct Runtime {
    directory: tempfile::TempDir,
}

impl Runtime {
    fn new(version: &str) -> Self {
        let directory = tempfile::Builder::new().prefix("perry-runtime-verifier-").tempdir().unwrap();
        let name = if cfg!(windows) { "runtime.exe" } else { "runtime" };
        std::fs::copy(env!("CARGO_BIN_EXE_perry-cua-fake"), directory.path().join(name)).unwrap();
        std::fs::write(directory.path().join("version"), version).unwrap();
        Self { directory }
    }

    fn executable(&self) -> PathBuf {
        self.directory.path().join(if cfg!(windows) { "runtime.exe" } else { "runtime" })
    }

    async fn sha256(&self) -> String {
        verify::sha256(&self.executable()).await.unwrap().unwrap()
    }

    async fn signed_by(&self, signer: &str) -> FixedCodeIdentity {
        let identity = Identity { signer: Some(signer.into()), sha256: self.sha256().await };
        FixedCodeIdentity { identities: BTreeMap::from([(resolved_path(&self.executable()), identity)]) }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_canceled_identity_checks_do_not_become_installation_failures() {
    let executable = Path::new("/must-not-probe/runtime");
    let identity = FixedCodeIdentity::default();
    assert!(matches!(pre_cancelled(verify::codex(executable, Some("0"))).await, Err(BrainError::Cancelled)));
    assert!(matches!(pre_cancelled(verify::claude(executable, Some(&identity))).await, Err(BrainError::Cancelled)));
    assert!(matches!(pre_cancelled(verify::sha256(executable)).await, Err(BrainError::Cancelled)));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_hash_matches_known_sha256_vector_and_unreadable_input_fails_closed() {
    let directory = tempfile::Builder::new().prefix("perry-hash-vector-").tempdir().unwrap();
    let file = directory.path().join("vector");
    std::fs::write(&file, "abc").unwrap();

    let digest = verify::sha256(&file).await.unwrap();
    let unreadable = verify::sha256(directory.path()).await.unwrap();

    assert_eq!(digest.as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    assert_eq!(unreadable, None);
}

/// Needs a Perry resources folder holding the bundled Codex (`PERRY_CODEX_RESOURCES`) and the
/// SHA-256 pinned for this system (`PERRY_CODEX_SHA256`, from
/// `perry_engine::brain::runtimes::codex_binary_sha256`, a crate perry-drivers cannot depend on).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the bundled Codex: PERRY_CODEX_RESOURCES and PERRY_CODEX_SHA256"]
async fn test_bundled_codex_matches_pinned_version_and_checksum() {
    let resources = std::env::var_os("PERRY_CODEX_RESOURCES").expect("PERRY_CODEX_RESOURCES names the resources folder");
    let pin = std::env::var("PERRY_CODEX_SHA256").expect("PERRY_CODEX_SHA256 holds this system's Codex pin");
    let executable = CodexRuntime::bundled_locator(Path::new(&resources)).unwrap();
    let status = verify::codex(&executable, Some(&pin)).await.unwrap();

    let RuntimeInstallationStatus::Verified(identity) = status else {
        panic!("expected bundled Codex identity to verify, got {status:?}");
    };
    assert_eq!(identity.source, RuntimeInstallationSource::Bundled);
    assert_eq!(identity.version.as_deref(), Some(CodexRuntime::PINNED_VERSION));
    assert_eq!(identity.artifact_sha256.as_deref(), Some(pin.as_str()));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_changed_codex_artifact_fails_closed() {
    let directory = tempfile::Builder::new().prefix("perry-runtime-verifier-").tempdir().unwrap();
    let executable = directory.path().join("codex");
    std::fs::write(&executable, "not codex").unwrap();

    let status = verify::codex(&executable, Some(CodexRuntime::PINNED_BINARY_SHA256)).await.unwrap();

    assert!(reason(&status).contains("checksum"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_non_anthropic_executable_cannot_register_as_claude() {
    let runtime = Runtime::new("2.1.322 (Claude Code)");
    let identity = runtime.signed_by("Someone Else, Inc.").await;

    let status = verify::claude(&runtime.executable(), Some(&identity)).await.unwrap();

    let expected = if cfg!(target_os = "linux") { "Anthropic published" } else { "signed by Anthropic" };
    assert!(reason(&status).contains(expected));
}

/// Checks Authenticode with PowerShell's `Get-AuthenticodeSignature`, standing in for the
/// `CodeIdentity` perry-platform will provide.
struct Authenticode;

impl CodeIdentity for Authenticode {
    fn identity(&self, path: &Path) -> ServiceResult<Identity> {
        let script = format!(
            "$s = Get-AuthenticodeSignature -LiteralPath '{}'; if ($s.Status -eq 'Valid') {{ $s.SignerCertificate.GetNameInfo('SimpleName', $false) }}",
            path.display().to_string().replace('\'', "''")
        );
        let arguments = ["-NoProfile".to_owned(), "-NonInteractive".to_owned(), "-Command".to_owned(), script];
        let (output, sha256) = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                let output = perry_runtimes::cli_runtime::run_process(
                    Path::new("powershell.exe"),
                    &arguments,
                    30.0,
                    None,
                    &perry_runtimes::cli_runtime::ProcessProfile::Standard,
                    1_048_576,
                    &tokio_util::sync::CancellationToken::new(),
                )
                .await;
                (output, verify::sha256(path).await)
            })
        });
        let output = output.map_err(|error| ServiceError::Failed(error.to_string()))?;
        let sha256 = sha256.ok().flatten().ok_or_else(|| ServiceError::Failed("unreadable".into()))?;
        let signer = Some(output.stdout.trim().to_owned()).filter(|signer| !signer.is_empty());
        Ok(Identity { signer, sha256 })
    }

    fn verify(&self, path: &Path, expected: &ExpectedIdentity) -> ServiceResult<()> {
        let identity = self.identity(path)?;
        let signer_matches = expected.signer.is_none() || expected.signer == identity.signer;
        let digest_matches = expected.sha256.as_ref().is_none_or(|digest| *digest == identity.sha256);
        if signer_matches && digest_matches { Ok(()) } else { Err(ServiceError::Denied(format!("{identity:?}"))) }
    }
}

/// Needs Claude Code installed for this account by Anthropic's installer. On Windows its
/// Authenticode signer must be Anthropic; on Linux it must match the SHA-256 Anthropic publishes
/// for its version, which needs the network or a cached manifest.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Claude Code installed for this account"]
async fn test_installed_claude_has_official_identity_and_version() {
    let executable = perry_runtimes::cli_runtime::standard_locator().expect("Claude Code is installed");

    let status = verify::claude(&executable, Some(&Authenticode)).await.unwrap();

    let RuntimeInstallationStatus::Verified(identity) = status else {
        panic!("expected installed Claude Code identity to verify, got {status:?}");
    };
    assert_eq!(identity.source, RuntimeInstallationSource::OfficialCli);
    assert!(!identity.version.unwrap_or_default().is_empty());
    assert!(!identity.artifact_sha256.unwrap_or_default().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_codex_with_the_pinned_checksum_and_version_verifies() {
    let runtime = Runtime::new(&format!("codex-cli {}", CodexRuntime::PINNED_VERSION));
    let pin = runtime.sha256().await;

    let status = verify::codex(&runtime.executable(), Some(&pin)).await.unwrap();

    let RuntimeInstallationStatus::Verified(identity) = status else { panic!("{status:?}") };
    assert_eq!(identity.source, RuntimeInstallationSource::Bundled);
    assert_eq!(identity.version.as_deref(), Some(CodexRuntime::PINNED_VERSION));
    assert_eq!(identity.artifact_sha256, Some(pin));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_codex_never_verifies_where_no_build_is_pinned() {
    let runtime = Runtime::new(&format!("codex-cli {}", CodexRuntime::PINNED_VERSION));
    let status = verify::codex(&runtime.executable(), None).await.unwrap();
    assert!(reason(&status).contains("checksum"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_codex_reporting_another_version_fails_closed() {
    let runtime = Runtime::new("codex-cli 0.1.0");
    let pin = runtime.sha256().await;
    let status = verify::codex(&runtime.executable(), Some(&pin)).await.unwrap();
    assert!(reason(&status).contains("did not report version"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_claude_signed_by_anthropic_verifies_only_on_windows() {
    let runtime = Runtime::new("2.1.322 (Claude Code)");
    let identity = runtime.signed_by(ANTHROPIC_WINDOWS_SIGNER).await;

    let status = verify::claude(&runtime.executable(), Some(&identity)).await.unwrap();

    if !cfg!(windows) {
        let expected = if cfg!(target_os = "linux") { "Anthropic published" } else { "signed by Anthropic" };
        assert!(reason(&status).contains(expected));
        return;
    }
    let RuntimeInstallationStatus::Verified(identity) = status else { panic!("{status:?}") };
    assert_eq!(identity.source, RuntimeInstallationSource::OfficialCli);
    assert_eq!(identity.version.as_deref(), Some("2.1.322 (Claude Code)"));
    assert_eq!(identity.artifact_sha256, Some(runtime.sha256().await));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_claude_answering_slowly_on_its_first_windows_run_still_verifies() {
    if !cfg!(windows) {
        return;
    }
    let runtime = Runtime::new("2.1.325 (Claude Code)");
    std::fs::write(runtime.directory.path().join("version-delay-ms"), "5000").unwrap();
    let identity = runtime.signed_by(ANTHROPIC_WINDOWS_SIGNER).await;

    let status = verify::claude(&runtime.executable(), Some(&identity)).await.unwrap();

    assert!(matches!(status, RuntimeInstallationStatus::Verified(_)), "{status:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_claude_without_a_code_identity_or_a_version_fails_closed() {
    let runtime = Runtime::new("2.1.322 (Claude Code)");
    let refused = if cfg!(target_os = "linux") { "Anthropic published" } else { "signed by Anthropic" };
    assert!(reason(&verify::claude(&runtime.executable(), None).await.unwrap()).contains(refused));

    let silent = Runtime::new("");
    let identity = silent.signed_by(ANTHROPIC_WINDOWS_SIGNER).await;
    let status = verify::claude(&silent.executable(), Some(&identity)).await.unwrap();
    let expected = if cfg!(windows) { "verifiable version" } else { refused };
    assert!(reason(&status).contains(expected), "{status:?}");
}
