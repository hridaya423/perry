//! App updates, in place of Sparkle.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use sha2::{Digest, Sha256};
use velopack::bundle::{Manifest, load_bundle_from_file};
use velopack::locator::{LocationContext, VelopackLocator, VelopackLocatorConfig, auto_locate_app_manifest};
use velopack::sources::{HttpSource, UpdateSource};
use velopack::{HttpOptions, UpdateCheck, UpdateInfo, UpdateManager, UpdateOptions, VelopackAsset, VelopackAssetFeed};

use crate::service::{Events, ServiceError, ServiceResult};
use crate::session_monitor::Subscribers;

/// The longest one request, a feed or a whole package, may take, so a stalled host cannot hang a check.
const HTTP_TIMEOUT_MS: u64 = 10 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Checking,
    UpToDate,
    Available(AvailableUpdate),
    Downloading { received: u64, total: u64 },
    ReadyToApply(AvailableUpdate),
    Failed(String),
}

pub trait Updater: Send + Sync {
    fn check(&self) -> BoxFuture<'_, ServiceResult<Option<AvailableUpdate>>>;
    fn download(&self) -> BoxFuture<'_, ServiceResult<()>>;
    fn apply_on_restart(&self) -> ServiceResult<()>;
    fn status(&self) -> Events<UpdateStatus>;
}

/// Where updates come from and the key that signs them, as `PerryUpdaterConfiguration` checks
/// `SUFeedURL` and `SUPublicEDKey`: an `https` URL with a host and no user name or password, and
/// a 32-byte Ed25519 public key, here as 64 hex digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateFeed {
    pub url: String,
    pub public_key: [u8; 32],
}

impl UpdateFeed {
    pub fn new(url: &str, public_key_hex: &str) -> Option<Self> {
        let parsed = url::Url::parse(url).ok()?;
        let authority = url.get(8..).filter(|_| url.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://")))?;
        let valid = !authority.starts_with('/')
            && parsed.host_str().is_some_and(|host| !host.is_empty())
            && parsed.username().is_empty()
            && parsed.password().is_none();
        if !valid || public_key_hex.len() != 64 {
            return None;
        }
        let mut public_key = [0u8; 32];
        for (index, byte) in public_key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(public_key_hex.get(index * 2..index * 2 + 2)?, 16).ok()?;
        }
        Some(Self { url: url.to_owned(), public_key })
    }
}

/// Velopack's startup hook, with the automatic apply of an already downloaded package turned
/// off: a package is applied only through `apply_on_restart`, after its signature is checked.
/// Call it first thing in `main`.
/// On Windows the install hook also removes an earlier NSIS install of Perry, keeping its data.
pub fn run_startup_hooks() {
    let app = velopack::VelopackApp::build().set_auto_apply_on_startup(false);
    #[cfg(windows)]
    let app = app.on_after_install_fast_callback(|_| {
        let data = std::env::var_os("PERRY_DATA_DIRECTORY")
            .filter(|value| !value.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|base| std::path::PathBuf::from(base).join("Perry")));
        if let (Some(data), Ok(executable)) = (data, std::env::current_exe())
            && let Err(error) = crate::legacy_install::remove_nsis_install(&data, &executable)
        {
            eprintln!("perry: the earlier install was not removed: {error}");
        }
    });
    #[cfg(windows)]
    let app = app.on_before_uninstall_fast_callback(|_| {
        if let Ok(executable) = std::env::current_exe() {
            crate::legacy_install::forget_registrations(&executable);
        }
    });
    let mut app = app;
    app.run();
}

/// A feed file name that cannot point elsewhere: no folder, no `..`, no scheme, no drive.
pub fn plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// True when `signature` is the Ed25519 signature, by `public_key`, of `digest` (the SHA-256 of a
/// package).
pub fn signature_valid(public_key: &[u8; 32], digest: &[u8], signature: &[u8]) -> bool {
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public_key).verify(digest, signature).is_ok()
}

fn file_digest(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher.finalize().to_vec())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Verified {
    file_name: String,
    digest: Vec<u8>,
}

/// Whether a signed package may replace the running app, judged by the
/// package's own manifest, which the signature covers, never by the feed:
/// the same app ID, the channel being followed, the same system, the version
/// the feed named, and newer than the running one.
pub fn package_acceptable(running: &Manifest, channel: &str, package: &Manifest, feed_version: &str) -> Result<(), String> {
    if !package.id.eq_ignore_ascii_case(&running.id) {
        return Err(format!("the package is for {}, not {}", package.id, running.id));
    }
    if !package.channel.eq_ignore_ascii_case(channel) {
        return Err(format!("the package is for the {} channel, not {channel}", package.channel));
    }
    if !package.os.eq_ignore_ascii_case(&running.os) {
        return Err(format!("the package is for {}, not {}", package.os, running.os));
    }
    if package.version.to_string() != feed_version.trim() {
        return Err(format!("the package is version {}, but the feed said {feed_version}", package.version));
    }
    if package.version <= running.version {
        return Err(format!("the package version {} is not newer than {}", package.version, running.version));
    }
    Ok(())
}

struct SignedSource {
    inner: Box<dyn UpdateSource>,
    public_key: [u8; 32],
    verified: Arc<Mutex<Option<Verified>>>,
    following: Mutex<Option<(String, Manifest)>>,
}

impl SignedSource {
    fn check_package(&self, asset: &VelopackAsset, local_file: &Path) -> Result<(), velopack::Error> {
        let (channel, running) = self
            .following
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
            .ok_or_else(|| other("no release feed was read before the download"))?;
        let package = load_bundle_from_file(local_file)?.read_manifest()?;
        package_acceptable(&running, &channel, &package, &asset.Version).map_err(other)
    }
}

fn other(message: impl Into<String>) -> velopack::Error {
    velopack::Error::Other(message.into())
}

impl UpdateSource for SignedSource {
    fn get_release_feed(&self, channel: &str, app: &Manifest, staged_user_id: &str) -> Result<VelopackAssetFeed, velopack::Error> {
        *self.following.lock().unwrap_or_else(|poison| poison.into_inner()) = Some((channel.to_owned(), app.clone()));
        let mut feed = self.inner.get_release_feed(channel, app, staged_user_id)?;
        feed.Assets.retain(|asset| asset.Type.eq_ignore_ascii_case("Full") && plain_file_name(&asset.FileName));
        Ok(feed)
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress_sender: Option<std::sync::mpsc::Sender<i16>>,
    ) -> Result<(), velopack::Error> {
        if !plain_file_name(&asset.FileName) {
            return Err(other(format!("refusing the package name {:?}", asset.FileName)));
        }
        self.inner.download_release_entry(asset, local_file, progress_sender)?;
        let signature_file = local_file.with_extension("signature");
        let signature_asset = VelopackAsset { FileName: format!("{}.sig", asset.FileName), ..Default::default() };
        let signature = self
            .inner
            .download_release_entry(&signature_asset, &signature_file, None)
            .and_then(|()| Ok(std::fs::read(&signature_file)?));
        let _ = std::fs::remove_file(&signature_file);
        let checked = signature.and_then(|signature| {
            let digest = file_digest(local_file)?;
            if !signature_valid(&self.public_key, &digest, &signature) {
                return Err(other(format!("the signature of {} does not verify", asset.FileName)));
            }
            self.check_package(asset, local_file)?;
            Ok(Verified { file_name: asset.FileName.clone(), digest })
        });
        match checked {
            Ok(verified) => {
                *self.verified.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(verified);
                Ok(())
            }
            Err(error) => {
                let _ = std::fs::remove_file(local_file);
                Err(error)
            }
        }
    }
}

/// Velopack updates (Windows per-user installs, Linux AppImages; a deb or rpm install has no
/// Velopack manifest and reads as not available). Velopack checks a download's size and SHA-256
/// against the feed; Perry adds what Sparkle's EdDSA check gives on the Mac: every package must
/// come with `<package>.sig`, the Ed25519 signature of its SHA-256 by the feed's key, checked
/// when it is downloaded, and just before it is applied the file must still be the one whose
/// signature was checked. Delta packages are ignored, so the
/// file applied is the file whose signature was checked, and a feed entry whose name is not a
/// plain file name is dropped. After the signature, the package's own manifest must name this app,
/// the channel followed, this system and the feed's version, and be newer than the running app
/// ([`package_acceptable`]): the feed is unsigned, so its versions alone could roll Perry back to an
/// older signed package, as Sparkle's own version check on the extracted bundle prevents on the Mac.
pub struct VelopackUpdater {
    manager: UpdateManager,
    packages: PathBuf,
    verified: Arc<Mutex<Option<Verified>>>,
    pending: Mutex<Option<UpdateInfo>>,
    subscribers: Arc<Subscribers<UpdateStatus>>,
}

fn not_available(error: velopack::Error) -> ServiceError {
    match error {
        velopack::Error::NotInstalled(message) => ServiceError::NotAvailable(message),
        other => ServiceError::Failed(other.to_string()),
    }
}

fn available_update(info: &UpdateInfo) -> AvailableUpdate {
    let release = &info.TargetFullRelease;
    AvailableUpdate {
        version: release.Version.clone(),
        notes: Some(release.NotesMarkdown.clone()).filter(|notes| !notes.trim().is_empty()),
    }
}

impl VelopackUpdater {
    pub fn new(feed: &UpdateFeed) -> ServiceResult<Self> {
        let options = HttpOptions { Headers: Vec::new(), TimeoutMilliseconds: HTTP_TIMEOUT_MS };
        Self::with_source(Box::new(HttpSource::new_with_options(&feed.url, options)), feed.public_key, None, None)
    }

    /// Updates from any Velopack source, for an app found through `locator`, or the running
    /// install when `None`.
    pub fn with_source(
        source: Box<dyn UpdateSource>,
        public_key: [u8; 32],
        locator: Option<VelopackLocatorConfig>,
        channel: Option<String>,
    ) -> ServiceResult<Self> {
        let located = match &locator {
            Some(config) => VelopackLocator::new(config),
            None => auto_locate_app_manifest(LocationContext::FromCurrentExe),
        }
        .map_err(not_available)?;
        let verified = Arc::new(Mutex::new(None));
        let signed = SignedSource { inner: source, public_key, verified: verified.clone(), following: Mutex::new(None) };
        let options = UpdateOptions {
            AllowVersionDowngrade: false,
            ExplicitChannel: channel,
            MaximumDeltasBeforeFallback: -1,
        };
        let manager = UpdateManager::new(signed, Some(options), locator).map_err(not_available)?;
        Ok(Self {
            manager,
            packages: located.get_packages_dir(),
            verified,
            pending: Mutex::new(None),
            subscribers: Arc::new(Subscribers::default()),
        })
    }

    fn fail<T>(&self, error: ServiceError) -> ServiceResult<T> {
        self.subscribers.send(UpdateStatus::Failed(error.to_string()));
        Err(error)
    }

    fn pending(&self) -> Option<UpdateInfo> {
        self.pending.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
    }

    fn verified(&self) -> Option<Verified> {
        self.verified.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
    }

    fn verify_downloaded(&self, info: &UpdateInfo) -> ServiceResult<()> {
        let name = &info.TargetFullRelease.FileName;
        let verified = self
            .verified()
            .filter(|verified| verified.file_name == *name)
            .ok_or_else(|| ServiceError::Denied(format!("{name} was not downloaded with a verified signature")))?;
        let digest = file_digest(&self.packages.join(name))
            .map_err(|error| ServiceError::Denied(format!("{name} cannot be checked: {error}")))?;
        if digest != verified.digest {
            return Err(ServiceError::Denied(format!("{name} changed after its signature was checked")));
        }
        Ok(())
    }
}

impl Updater for VelopackUpdater {
    fn check(&self) -> BoxFuture<'_, ServiceResult<Option<AvailableUpdate>>> {
        Box::pin(async move {
            self.subscribers.send(UpdateStatus::Checking);
            let manager = self.manager.clone();
            let checked = tokio::task::spawn_blocking(move || manager.check_for_updates())
                .await
                .map_err(|error| ServiceError::Failed(error.to_string()))
                .and_then(|result| result.map_err(not_available));
            let update = match checked {
                Ok(UpdateCheck::UpdateAvailable(info)) => Some(*info),
                Ok(_) => None,
                Err(error) => return self.fail(error),
            };
            let available = update.as_ref().map(available_update);
            *self.pending.lock().unwrap_or_else(|poison| poison.into_inner()) = update;
            self.subscribers.send(available.clone().map_or(UpdateStatus::UpToDate, UpdateStatus::Available));
            Ok(available)
        })
    }

    fn download(&self) -> BoxFuture<'_, ServiceResult<()>> {
        Box::pin(async move {
            let Some(info) = self.pending() else {
                return self.fail(ServiceError::Failed("no update to download".into()));
            };
            *self.verified.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
            let final_file = self.packages.join(&info.TargetFullRelease.FileName);
            if final_file.exists() && std::fs::remove_file(&final_file).is_err() {
                return self.fail(ServiceError::Failed(format!("{} cannot be replaced", final_file.display())));
            }
            let total = info.TargetFullRelease.Size;
            let (progress, percents) = std::sync::mpsc::channel::<i16>();
            let subscribers = self.subscribers.clone();
            let reporter = std::thread::spawn(move || {
                for percent in percents {
                    let received = total * u64::from(percent.clamp(0, 100) as u16) / 100;
                    subscribers.send(UpdateStatus::Downloading { received, total });
                }
            });
            let manager = self.manager.clone();
            let target = info.clone();
            let downloaded = tokio::task::spawn_blocking(move || manager.download_updates(&target, Some(progress)))
                .await
                .map_err(|error| ServiceError::Failed(error.to_string()))
                .and_then(|result| result.map_err(not_available));
            let _ = reporter.join();
            if let Err(error) = downloaded {
                return self.fail(error);
            }
            if let Err(error) = self.verify_downloaded(&info) {
                let _ = std::fs::remove_file(&final_file);
                return self.fail(error);
            }
            self.subscribers.send(UpdateStatus::ReadyToApply(available_update(&info)));
            Ok(())
        })
    }

    fn apply_on_restart(&self) -> ServiceResult<()> {
        let info = self.pending().ok_or_else(|| ServiceError::Failed("nothing downloaded".into()))?;
        self.verify_downloaded(&info)?;
        self.manager
            .wait_exit_then_apply_updates(&info.TargetFullRelease, true, true, Vec::<String>::new())
            .map_err(|error| ServiceError::Failed(error.to_string()))
    }

    fn status(&self) -> Events<UpdateStatus> {
        self.subscribers.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_feed_must_be_https_with_a_host_and_no_credentials_and_a_32_byte_key() {
        let key = "ab".repeat(32);
        let feed = UpdateFeed::new("https://updates.perry.dev/windows", &key).unwrap();
        assert_eq!(feed.public_key, [0xab; 32]);
        for url in ["http://updates.perry.dev/", "https://user:pass@updates.perry.dev/", "https://user@updates.perry.dev/", "file:///C:/feed", "https:///feed", "not a url"] {
            assert_eq!(UpdateFeed::new(url, &key), None, "{url}");
        }
        assert_eq!(UpdateFeed::new("https://updates.perry.dev/", &"ab".repeat(31)), None);
        assert_eq!(UpdateFeed::new("https://updates.perry.dev/", &"zz".repeat(32)), None);
    }

    #[test]
    fn the_signed_source_offers_only_full_packages_with_plain_names() {
        let feed = tempfile::tempdir().unwrap();
        let asset = |kind: &str, name: &str| {
            format!(r#"{{"PackageId":"P","Version":"2.0.0","Type":"{kind}","FileName":"{name}","SHA1":"","SHA256":"","Size":1}}"#)
        };
        let assets = [
            asset("Full", "P-2.0.0-full.nupkg"),
            asset("Delta", "P-2.0.0-delta.nupkg"),
            asset("Full", "../P-2.0.0-full.nupkg"),
            asset("Full", "https://evil.example/P.nupkg"),
        ];
        std::fs::write(feed.path().join("releases.stable.json"), format!(r#"{{"Assets":[{}]}}"#, assets.join(","))).unwrap();
        let source = SignedSource {
            inner: Box::new(velopack::sources::FileSource::new(feed.path())),
            public_key: [0; 32],
            verified: Arc::default(),
            following: Mutex::new(None),
        };
        let offered = source.get_release_feed("stable", &Manifest::default(), "").unwrap();
        let names: Vec<&str> = offered.Assets.iter().map(|asset| asset.FileName.as_str()).collect();
        assert_eq!(names, ["P-2.0.0-full.nupkg"]);
        let hostile = VelopackAsset { FileName: "../outside.nupkg".into(), ..Default::default() };
        assert!(source.download_release_entry(&hostile, &feed.path().join("x.partial"), None).is_err());
    }

    fn manifest(id: &str, version: &str, channel: &str, os: &str) -> Manifest {
        velopack::bundle::read_manifest_from_string(&format!(
            "<package><metadata><id>{id}</id><version>{version}</version><mainExe>perry</mainExe><channel>{channel}</channel><os>{os}</os></metadata></package>"
        ))
        .unwrap()
    }

    #[test]
    fn an_older_signed_package_under_a_newer_feed_version_is_refused() {
        let running = manifest("Perry", "1.5.0", "stable", "win");
        let old = manifest("Perry", "1.0.0", "stable", "win");
        assert!(package_acceptable(&running, "stable", &old, "99.0.0").is_err());
        assert!(package_acceptable(&running, "stable", &old, "1.0.0").is_err());
        let newer = manifest("Perry", "1.6.0", "stable", "win");
        assert_eq!(package_acceptable(&running, "stable", &newer, "1.6.0"), Ok(()));
        assert!(package_acceptable(&running, "stable", &manifest("Perry", "1.6.0", "beta", "win"), "1.6.0").is_err());
        assert!(package_acceptable(&running, "stable", &manifest("Perry", "1.6.0", "stable", "linux"), "1.6.0").is_err());
        assert!(package_acceptable(&running, "stable", &manifest("Other", "1.6.0", "stable", "win"), "1.6.0").is_err());
    }

    #[test]
    fn feed_names_must_be_plain_file_names() {
        assert!(plain_file_name("Perry-1.2.0-full.nupkg"));
        assert!(plain_file_name("Perry-1.2.0+build.7-full.nupkg"));
        for name in ["", ".", "..", "../Perry.nupkg", "sub/Perry.nupkg", r"..\Perry.nupkg", "C:Perry.nupkg", "https://evil.example/x.nupkg", "%2e%2e"] {
            assert!(!plain_file_name(name), "{name}");
        }
    }
}
