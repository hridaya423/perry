use std::path::{Path, PathBuf};

use perry_platform::service::ServiceError;
use perry_platform::updater::{AvailableUpdate, UpdateStatus, Updater, VelopackUpdater};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};
use velopack::locator::VelopackLocatorConfig;
use velopack::sources::FileSource;

const PACKAGE: &str = "PerryTest-2.0.0-full.nupkg";

struct Fixture {
    _root: tempfile::TempDir,
    feed: PathBuf,
    app: PathBuf,
    key: Ed25519KeyPair,
}

fn key() -> Ed25519KeyPair {
    let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(document.as_ref()).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A Velopack package: a zip, stored without compression, holding only its `.nuspec` manifest.
fn package(version: &str) -> Vec<u8> {
    let name = b"PerryTest.nuspec";
    let data = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><package><metadata><id>PerryTest</id><version>{version}</version><title>Perry</title><authors>Perry</authors><mainExe>perry</mainExe><channel>stable</channel></metadata></package>"
    )
    .into_bytes();
    let (crc, size, name_length) = (crc32(&data), data.len() as u32, name.len() as u16);
    let mut zip = Vec::new();
    zip.extend(0x0403_4b50u32.to_le_bytes());
    zip.extend([20u16, 0, 0, 0, 0].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend([crc, size, size].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend([name_length, 0].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend(name);
    zip.extend(&data);
    let directory = zip.len() as u32;
    zip.extend(0x0201_4b50u32.to_le_bytes());
    zip.extend([20u16, 20, 0, 0, 0, 0].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend([crc, size, size].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend([name_length, 0, 0, 0, 0].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend([0u32, 0].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend(name);
    let directory_size = zip.len() as u32 - directory;
    zip.extend(0x0605_4b50u32.to_le_bytes());
    zip.extend([0u16, 0, 1, 1].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend([directory_size, directory].iter().flat_map(|field| field.to_le_bytes()));
    zip.extend(0u16.to_le_bytes());
    zip
}

impl Fixture {
    fn new(installed: &str, offered: &[(&str, &str, &str)]) -> Self {
        let offered: Vec<_> = offered.iter().map(|(version, kind, name)| (*version, *version, *kind, *name)).collect();
        Self::with_packages(installed, &offered)
    }

    /// Each entry is the feed's version, the version inside the package, its type and its file name.
    fn with_packages(installed: &str, offered: &[(&str, &str, &str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let feed = root.path().join("feed");
        let app = root.path().join("app");
        std::fs::create_dir_all(&feed).unwrap();
        std::fs::create_dir_all(app.join("current")).unwrap();
        std::fs::write(app.join("Update.exe"), b"").unwrap();
        std::fs::write(
            app.join("current/sq.version"),
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><package><metadata><id>PerryTest</id><version>{installed}</version><title>Perry</title><authors>Perry</authors><mainExe>perry</mainExe><channel>stable</channel></metadata></package>"
            ),
        )
        .unwrap();
        let key = key();
        let assets: Vec<String> = offered
            .iter()
            .map(|(version, inside, kind, name)| {
                let bytes = package(inside);
                std::fs::write(feed.join(name), &bytes).unwrap();
                let digest = Sha256::digest(&bytes);
                std::fs::write(feed.join(format!("{name}.sig")), key.sign(&digest).as_ref()).unwrap();
                format!(
                    r#"{{"PackageId":"PerryTest","Version":"{version}","Type":"{kind}","FileName":"{name}","SHA1":"","SHA256":"{}","Size":{},"NotesMarkdown":"Notes for {version}"}}"#,
                    hex(&digest),
                    bytes.len()
                )
            })
            .collect();
        std::fs::write(feed.join("releases.stable.json"), format!(r#"{{"Assets":[{}]}}"#, assets.join(","))).unwrap();
        Self { _root: root, feed, app, key }
    }

    fn locator(&self) -> VelopackLocatorConfig {
        VelopackLocatorConfig {
            RootAppDir: self.app.clone(),
            UpdateExePath: self.app.join("Update.exe"),
            PackagesDir: self.app.join("packages"),
            ManifestPath: self.app.join("current/sq.version"),
            CurrentBinaryDir: self.app.join("current"),
            IsPortable: false,
        }
    }

    fn public_key(&self) -> [u8; 32] {
        self.key.public_key().as_ref().try_into().unwrap()
    }

    fn updater_with_key(&self, public_key: [u8; 32]) -> VelopackUpdater {
        VelopackUpdater::with_source(Box::new(FileSource::new(&self.feed)), public_key, Some(self.locator()), Some("stable".into()))
            .unwrap()
    }

    fn updater(&self) -> VelopackUpdater {
        self.updater_with_key(self.public_key())
    }

    fn downloaded(&self) -> PathBuf {
        self.app.join("packages").join(PACKAGE)
    }
}

fn drain(events: &mut perry_platform::service::Events<UpdateStatus>) -> Vec<UpdateStatus> {
    let mut seen = Vec::new();
    while let Ok(status) = events.try_recv() {
        seen.push(status);
    }
    seen
}

#[tokio::test]
async fn a_signed_newer_release_is_offered_downloaded_and_verified() {
    let fixture = Fixture::new("1.5.0", &[("2.0.0", "Full", PACKAGE)]);
    let updater = fixture.updater();
    let mut status = updater.status();
    let offered = updater.check().await.unwrap();
    let update = AvailableUpdate { version: "2.0.0".into(), notes: Some("Notes for 2.0.0".into()) };
    assert_eq!(offered, Some(update.clone()));
    updater.download().await.unwrap();
    assert!(fixture.downloaded().is_file());
    let seen = drain(&mut status);
    assert_eq!(seen.first(), Some(&UpdateStatus::Checking));
    assert_eq!(seen.get(1), Some(&UpdateStatus::Available(update.clone())));
    assert_eq!(seen.last(), Some(&UpdateStatus::ReadyToApply(update)));
}

#[tokio::test]
async fn an_older_signed_package_listed_under_a_newer_feed_version_is_refused_before_apply() {
    let fixture = Fixture::with_packages("1.5.0", &[("99.0.0", "1.0.0", "Full", PACKAGE)]);
    let updater = fixture.updater();
    assert_eq!(updater.check().await.unwrap().map(|update| update.version), Some("99.0.0".into()));
    assert!(updater.download().await.is_err());
    assert!(!fixture.downloaded().exists());
    assert!(updater.apply_on_restart().is_err());
}

#[tokio::test]
async fn a_package_signed_by_another_key_is_deleted_and_never_ready() {
    let fixture = Fixture::new("1.5.0", &[("2.0.0", "Full", PACKAGE)]);
    let updater = fixture.updater_with_key(key().public_key().as_ref().try_into().unwrap());
    let mut status = updater.status();
    updater.check().await.unwrap().unwrap();
    assert!(updater.download().await.is_err());
    assert!(!fixture.downloaded().exists());
    assert!(matches!(drain(&mut status).last(), Some(UpdateStatus::Failed(_))));
    assert!(updater.apply_on_restart().is_err());
}

#[tokio::test]
async fn a_package_without_a_signature_is_refused() {
    let fixture = Fixture::new("1.5.0", &[("2.0.0", "Full", PACKAGE)]);
    std::fs::remove_file(fixture.feed.join(format!("{PACKAGE}.sig"))).unwrap();
    let updater = fixture.updater();
    updater.check().await.unwrap().unwrap();
    assert!(updater.download().await.is_err());
    assert!(!fixture.downloaded().exists());
}

#[tokio::test]
async fn a_package_changed_after_download_is_not_applied() {
    let fixture = Fixture::new("1.5.0", &[("2.0.0", "Full", PACKAGE)]);
    let updater = fixture.updater();
    updater.check().await.unwrap().unwrap();
    updater.download().await.unwrap();
    std::fs::write(fixture.downloaded(), b"package 2.0.0 Full, tampered").unwrap();
    assert!(matches!(updater.apply_on_restart(), Err(ServiceError::Denied(_))));
}

#[tokio::test]
async fn nothing_is_applied_before_a_verified_download() {
    let fixture = Fixture::new("1.5.0", &[("2.0.0", "Full", PACKAGE)]);
    let updater = fixture.updater();
    assert!(updater.apply_on_restart().is_err());
    updater.check().await.unwrap().unwrap();
    std::fs::create_dir_all(fixture.app.join("packages")).unwrap();
    std::fs::copy(fixture.feed.join(PACKAGE), fixture.downloaded()).unwrap();
    assert!(matches!(updater.apply_on_restart(), Err(ServiceError::Denied(_))));
}

#[tokio::test]
async fn older_releases_deltas_and_odd_names_are_never_offered() {
    let fixture = Fixture::new("1.5.0", &[("1.0.0", "Full", "PerryTest-1.0.0-full.nupkg")]);
    assert_eq!(fixture.updater().check().await.unwrap(), None);
    let fixture = Fixture::new("1.5.0", &[("2.0.0", "Delta", "PerryTest-2.0.0-delta.nupkg")]);
    assert_eq!(fixture.updater().check().await.unwrap(), None);
    let fixture = Fixture::new("1.5.0", &[("2.0.0", "Full", "PerryTest-2.0.0-full.nupkg.d")]);
    let json = std::fs::read_to_string(fixture.feed.join("releases.stable.json")).unwrap();
    std::fs::write(fixture.feed.join("releases.stable.json"), json.replace("PerryTest-2.0.0-full.nupkg.d", "../PerryTest-2.0.0-full.nupkg")).unwrap();
    assert_eq!(fixture.updater().check().await.unwrap(), None);
}

#[test]
fn an_app_velopack_did_not_install_has_no_updater() {
    let root = tempfile::tempdir().unwrap();
    let missing = |name: &str| root.path().join(name);
    let locator = VelopackLocatorConfig {
        RootAppDir: missing("app"),
        UpdateExePath: missing("app/Update.exe"),
        PackagesDir: missing("app/packages"),
        ManifestPath: missing("app/current/sq.version"),
        CurrentBinaryDir: missing("app/current"),
        IsPortable: false,
    };
    let result = VelopackUpdater::with_source(Box::new(FileSource::new(Path::new("feed"))), [0; 32], Some(locator), None);
    assert!(matches!(result, Err(ServiceError::NotAvailable(_))));
}
