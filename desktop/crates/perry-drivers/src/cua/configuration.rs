//! Where the bundled `cua-driver` lives and whether Perry may run it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_platform::child_process::is_executable_file;
use perry_platform::code_identity::CodeIdentity;
use perry_platform::workspace::Workspace;

use crate::cua::manifest::{self, CapabilityApp};
use crate::models::screen::{DriverPin, ScreenCodeIdentity, resolved_path};

/// Maps a process ID to its app identifier: a macOS bundle ID, a Windows executable name or
/// AppUserModelID, or a Linux desktop file ID.
pub type BundleIdentifier = Arc<dyn Fn(i32) -> Option<String> + Send + Sync>;

/// The workspace's id for the app running as `pid`.
pub fn running_app_identifier(workspace: Arc<dyn Workspace>) -> BundleIdentifier {
    Arc::new(move |pid| {
        let pid = u32::try_from(pid).ok()?;
        workspace.running_apps().into_iter().find(|app| app.process_id == pid).map(|app| app.id)
    })
}

pub const EXECUTABLE_NAME: &str = if cfg!(windows) { "cua-driver.exe" } else { "cua-driver" };

/// The signer of cua-driver's Windows builds: the Authenticode subject's common name, under
/// Microsoft's ID Verified code signing chain.
pub const WINDOWS_SIGNER: &str = "Cua AI, Inc.";

/// cua-driver-rs 0.82.1. Archive digests equal GitHub's asset digests; binary digests come from
/// the extracted archives, whose layout is `<asset>/cua-driver[.exe]` plus the Windows UIA helper.
pub const CUA_DRIVER_PINS: [DriverPin; 4] = [
    DriverPin {
        os: "windows",
        arch: "x86_64",
        version: "0.82.1",
        asset: "cua-driver-rs-0.82.1-windows-x86_64.zip",
        url: "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.82.1/cua-driver-rs-0.82.1-windows-x86_64.zip",
        archive_sha256: "3c5741ef99ad6c07d98cb4771babe77e0eff175fd32af9660fe980117937d202",
        signer: Some(WINDOWS_SIGNER),
        binary: (
            "cua-driver-rs-0.82.1-windows-x86_64/cua-driver.exe",
            "ce5be93497ad92237f498353d86e055f5b4ffe8e19e0f61d85c25346d644b743",
        ),
        helper: Some((
            "cua-driver-rs-0.82.1-windows-x86_64/cua-driver-uia.exe",
            "11c777d557762c85c91c1f5f4e701e9d491e0571dfd2ccfd1e2194e43c4b8aa3",
        )),
    },
    DriverPin {
        os: "windows",
        arch: "aarch64",
        version: "0.82.1",
        asset: "cua-driver-rs-0.82.1-windows-arm64.zip",
        url: "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.82.1/cua-driver-rs-0.82.1-windows-arm64.zip",
        archive_sha256: "90e7f79b701175c82a1cd3ed054bec62296683a3ed37b0d50d0950b494db8893",
        signer: Some(WINDOWS_SIGNER),
        binary: (
            "cua-driver-rs-0.82.1-windows-arm64/cua-driver.exe",
            "cbb7144ed23c4bf2cb8a643a5fe4ee88828a334ccbfc123d5a0e4709dcd66af9",
        ),
        helper: Some((
            "cua-driver-rs-0.82.1-windows-arm64/cua-driver-uia.exe",
            "9615c634df2a097889400310e7eb1af3e820573e25bd1abb7051ee87a8854e6c",
        )),
    },
    DriverPin {
        os: "linux",
        arch: "x86_64",
        version: "0.82.1",
        asset: "cua-driver-rs-0.82.1-linux-x86_64.tar.gz",
        url: "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.82.1/cua-driver-rs-0.82.1-linux-x86_64.tar.gz",
        archive_sha256: "f1910b916961ae1838e0ad68b04476cc0e011d64d874dd52a9084f201a13ecac",
        signer: None,
        binary: (
            "cua-driver-rs-0.82.1-linux-x86_64/cua-driver",
            "31707c7036073d50bb5dd31d3b3a3f2067aabf6847d0befe695f6f7dc7faac9f",
        ),
        helper: None,
    },
    DriverPin {
        os: "linux",
        arch: "aarch64",
        version: "0.82.1",
        asset: "cua-driver-rs-0.82.1-linux-arm64.tar.gz",
        url: "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.82.1/cua-driver-rs-0.82.1-linux-arm64.tar.gz",
        archive_sha256: "04b1c976fd0dd3f5a0e2369454b147ab055f397de372780506438bd7e7c7adf9",
        signer: None,
        binary: (
            "cua-driver-rs-0.82.1-linux-arm64/cua-driver",
            "d2cc9bc7638f9c3048d3967f40af9cb678a4679eebf9f3b28aa05f379c897966",
        ),
        helper: None,
    },
];

/// `CuaDriverConfiguration`.
#[derive(Clone)]
pub struct CuaDriverConfiguration {
    pub executable: PathBuf,
    pub capability_manifest: PathBuf,
    pub host_bundle_id: String,
    /// The app of a window whose `list_windows` entry names none.
    pub bundle_identifier: Option<BundleIdentifier>,
}

impl std::fmt::Debug for CuaDriverConfiguration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CuaDriverConfiguration")
            .field("executable", &self.executable)
            .field("capability_manifest", &self.capability_manifest)
            .field("host_bundle_id", &self.host_bundle_id)
            .finish()
    }
}

impl CuaDriverConfiguration {
    pub fn new(
        executable: impl Into<PathBuf>,
        capability_manifest: impl Into<PathBuf>,
        host_bundle_id: impl Into<String>,
    ) -> Self {
        Self {
            executable: executable.into(),
            capability_manifest: capability_manifest.into(),
            host_bundle_id: host_bundle_id.into(),
            bundle_identifier: None,
        }
    }

    /// `discoverWithInstalledApps`: the bundled driver, with a manifest listing the installed and
    /// running apps written to `<support>/CuaDriver` when there is any to list.
    pub fn with_installed_apps(mut self, support_directory: &Path, running: &[CapabilityApp]) -> Self {
        if let Some(generated) = manifest::materialize(
            &support_directory.join("CuaDriver"),
            &self.host_bundle_id,
            &perry_core::trust_guard::TrustGuard::default().blocked_bundle_ids.into_iter().collect::<Vec<_>>(),
            &manifest::application_directories(),
            running,
        ) {
            self.capability_manifest = generated;
        }
        self
    }

    /// `discover`: the driver at `<resources>/CuaDriver/bin/cua-driver[.exe]` with the manifest at
    /// `<resources>/CuaDriver/capabilities.yaml`, both inside the host install folder, and the
    /// driver either the pinned upstream build or signed like the host.
    pub fn discover(
        host_directory: &Path,
        resources_directory: &Path,
        host_bundle_id: Option<&str>,
        identity_verifier: &dyn Fn(&Path) -> bool,
        code_identity_reader: &dyn Fn(&Path) -> Option<ScreenCodeIdentity>,
    ) -> Option<Self> {
        let folder = resources_directory.join("CuaDriver");
        let manifest = folder.join("capabilities.yaml");
        std::fs::symlink_metadata(&manifest).ok()?;
        let host = resolved_path(host_directory);
        let capability_manifest = resolved_path(&manifest);
        if !ScreenCodeIdentity::is_bundled(&capability_manifest, &host) || std::fs::File::open(&capability_manifest).is_err()
        {
            return None;
        }
        let bundled = folder.join("bin").join(EXECUTABLE_NAME);
        std::fs::symlink_metadata(&bundled).ok()?;
        let executable = resolved_path(&bundled);
        if !is_executable_file(&executable) || !ScreenCodeIdentity::is_bundled(&executable, &host) {
            return None;
        }
        let upstream_identity_verified = identity_verifier(&executable);
        let host_identity = if upstream_identity_verified { None } else { code_identity_reader(&host) };
        let driver_identity = if upstream_identity_verified { None } else { code_identity_reader(&executable) };
        if !Self::bundled_driver_is_allowed(
            &executable,
            &host,
            upstream_identity_verified,
            host_identity.as_ref(),
            driver_identity.as_ref(),
        ) {
            return None;
        }
        if !upstream_identity_verified && !Self::helper_signed_like_host(&executable, host_identity.as_ref(), code_identity_reader) {
            return None;
        }
        Some(Self::new(executable, capability_manifest, host_bundle_id.unwrap_or("dev.perry.Perry")))
    }

    /// `verifyIdentity`: the pinned upstream build for this system, with its pinned helper. Where
    /// no build is pinned, nothing is upstream.
    pub fn verify_identity(executable: &Path, code_identity: &dyn CodeIdentity) -> bool {
        DriverPin::for_this_system(&CUA_DRIVER_PINS).is_some_and(|pin| pin.verify(executable, code_identity))
    }

    fn helper_signed_like_host(
        executable: &Path,
        host_identity: Option<&ScreenCodeIdentity>,
        code_identity_reader: &dyn Fn(&Path) -> Option<ScreenCodeIdentity>,
    ) -> bool {
        let Some(name) = DriverPin::for_this_system(&CUA_DRIVER_PINS).and_then(DriverPin::helper_name) else {
            return true;
        };
        let helper = resolved_path(&executable.with_file_name(name));
        match (host_identity, code_identity_reader(&helper)) {
            (
                Some(ScreenCodeIdentity::Signed { team_identifier: host_team, .. }),
                Some(ScreenCodeIdentity::Signed { identifier, team_identifier }),
            ) => Some(identifier.as_str()) == name.strip_suffix(".exe") && team_identifier == *host_team,
            _ => false,
        }
    }

    pub fn bundled_driver_is_allowed(
        driver: &Path,
        host: &Path,
        upstream_identity_verified: bool,
        host_identity: Option<&ScreenCodeIdentity>,
        driver_identity: Option<&ScreenCodeIdentity>,
    ) -> bool {
        if !ScreenCodeIdentity::is_bundled(driver, host) {
            return false;
        }
        if upstream_identity_verified {
            return true;
        }
        match (host_identity, driver_identity) {
            (
                Some(ScreenCodeIdentity::Signed { team_identifier: host_team, .. }),
                Some(ScreenCodeIdentity::Signed { identifier, team_identifier: driver_team }),
            ) => !host_team.is_empty() && identifier == "cua-driver" && !driver_team.is_empty() && driver_team == host_team,
            _ => false,
        }
    }
}
