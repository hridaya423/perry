#![cfg(unix)]

use std::path::{Path, PathBuf};

use perry_platform::claude_release::{
    ClaudeReleases, Published, classify, is_published, parse_manifest, platforms, version_from_path,
};
use perry_platform::code_identity::sha256_file;
use perry_platform::service::ServiceError;

const UNREACHABLE: &str = "https://127.0.0.1:9";
const VERSION: &str = "2.1.325";

struct Install {
    root: tempfile::TempDir,
}

impl Install {
    fn new(bytes: &[u8]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("share/claude/versions");
        std::fs::create_dir_all(&versions).unwrap();
        std::fs::write(versions.join(VERSION), bytes).unwrap();
        std::fs::create_dir_all(root.path().join("bin")).unwrap();
        std::os::unix::fs::symlink(versions.join(VERSION), root.path().join("bin/claude")).unwrap();
        Self { root }
    }

    fn binary(&self) -> PathBuf {
        self.root.path().join("share/claude/versions").join(VERSION)
    }

    fn launcher(&self) -> PathBuf {
        self.root.path().join("bin/claude")
    }

    fn cache(&self) -> PathBuf {
        self.root.path().join("cache")
    }

    fn publish(&self, bytes: &[u8]) -> ClaudeReleases {
        let path = self.root.path().join("published");
        std::fs::write(&path, bytes).unwrap();
        let listed = vec![Published { size: bytes.len() as u64, sha256: sha256_file(&path).unwrap() }];
        std::fs::create_dir_all(self.cache()).unwrap();
        std::fs::write(self.cache().join(format!("{VERSION}.json")), serde_json::to_vec(&listed).unwrap()).unwrap();
        ClaudeReleases::new(UNREACHABLE, Some(self.cache()))
    }
}

fn manifest(version: &str, platform: &str, sha256: &str, size: u64) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "version": version,
        "commit": "a360e7297ecfcddeae9ec99fb3c93153ed86aca4",
        "platforms": {
            "darwin-arm64": { "binary": "claude", "checksum": "0".repeat(64), "size": 1, "bundle": { "checksum": "1".repeat(64) } },
            platform: { "binary": "claude", "checksum": sha256, "size": size },
        },
    }))
    .unwrap()
}

#[tokio::test]
async fn test_a_published_binary_is_trusted_through_its_launcher_link() {
    let install = Install::new(b"anthropic build");
    let releases = install.publish(b"anthropic build");

    assert_eq!(releases.verify(&install.launcher()).await.unwrap(), VERSION);
    assert_eq!(releases.verify_cached(&install.launcher()).unwrap(), VERSION);
}

#[tokio::test]
async fn test_one_changed_byte_is_refused() {
    let install = Install::new(b"anthropic buile");
    let releases = install.publish(b"anthropic build");

    assert!(matches!(releases.verify(&install.launcher()).await, Err(ServiceError::Denied(_))));
    assert!(releases.verify_cached(&install.launcher()).is_err());
}

#[tokio::test]
async fn test_a_file_changed_after_it_was_trusted_is_checked_again() {
    let install = Install::new(b"anthropic build");
    let releases = install.publish(b"anthropic build");
    assert!(releases.verify(&install.binary()).await.is_ok());

    std::fs::write(install.binary(), b"anthropic buile").unwrap();

    assert!(releases.verify(&install.binary()).await.is_err());
}

#[tokio::test]
async fn test_with_no_network_and_nothing_cached_it_is_refused() {
    let install = Install::new(b"anthropic build");
    let releases = ClaudeReleases::new(UNREACHABLE, Some(install.cache()));

    assert!(releases.verify(&install.launcher()).await.is_err());
    assert!(releases.verify_cached(&install.launcher()).is_err());
    assert!(!install.cache().join(format!("{VERSION}.json")).exists());
}

#[tokio::test]
async fn test_plain_http_is_never_fetched() {
    let install = Install::new(b"anthropic build");
    let releases = ClaudeReleases::new("http://downloads.claude.ai/claude-code-releases", Some(install.cache()));

    assert!(releases.verify(&install.launcher()).await.is_err());
}

#[test]
fn test_an_unlisted_version_or_platform_is_refused() {
    assert!(matches!(classify(404, Some("downloads.claude.ai")), Err(ServiceError::NotAvailable(_))));
    assert!(matches!(classify(403, Some("downloads.claude.ai")), Err(ServiceError::NotAvailable(_))));
    let other_platform = manifest(VERSION, "win32-x64", &"a".repeat(64), 3);
    assert!(matches!(parse_manifest(&other_platform, VERSION), Err(ServiceError::NotAvailable(_))));
    let other_version = manifest("2.1.324", platforms()[0], &"a".repeat(64), 3);
    assert!(matches!(parse_manifest(&other_version, VERSION), Err(ServiceError::Denied(_))));
}

#[test]
fn test_redirects_and_other_hosts_are_refused() {
    for status in [301, 302, 307, 308] {
        assert!(matches!(classify(status, Some("downloads.claude.ai")), Err(ServiceError::Denied(_))));
    }
    assert!(matches!(classify(200, Some("downloads.claude.ai.example.com")), Err(ServiceError::Denied(_))));
    assert!(matches!(classify(200, None), Err(ServiceError::Denied(_))));
    assert!(classify(200, Some("downloads.claude.ai")).is_ok());
    assert!(matches!(classify(500, Some("downloads.claude.ai")), Err(ServiceError::Failed(_))));
}

#[test]
fn test_the_manifest_gives_this_machines_checksum_and_size() {
    let sha256 = "0dc4f4a9a165fc60746d7ae8489712e5fc352f1e7ad4eb22e7141bd0812eb0cf";
    let listed = parse_manifest(&manifest(VERSION, platforms()[0], sha256, 365_842_960), VERSION).unwrap();
    assert_eq!(listed, vec![Published { size: 365_842_960, sha256: sha256.into() }]);

    let uppercase = manifest(VERSION, platforms()[0], &sha256.to_uppercase(), 365_842_960);
    assert!(parse_manifest(&uppercase, VERSION).is_err());
    let short = manifest(VERSION, platforms()[0], "abc", 365_842_960);
    assert!(parse_manifest(&short, VERSION).is_err());
    assert!(parse_manifest(b"<html>error</html>", VERSION).is_err());
}

#[test]
fn test_only_the_installers_versions_folder_names_a_version() {
    assert_eq!(version_from_path(Path::new("/home/a/.local/share/claude/versions/2.1.325")).as_deref(), Some(VERSION));
    assert_eq!(version_from_path(Path::new("/usr/local/bin/claude")), None);
    assert_eq!(version_from_path(Path::new("/tmp/versions/2.1.325-evil")), None);
    assert_eq!(version_from_path(Path::new("/tmp/versions/..")), None);
    assert_eq!(version_from_path(Path::new("/tmp/elsewhere/2.1.325")), None);
}

#[tokio::test]
async fn test_a_binary_outside_the_installers_layout_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let binary = root.path().join("claude");
    std::fs::write(&binary, b"anthropic build").unwrap();
    let releases = ClaudeReleases::new(UNREACHABLE, None);

    assert!(matches!(releases.verify(&binary).await, Err(ServiceError::Denied(_))));
}

#[test]
fn test_an_unreadable_or_missing_file_is_not_published() {
    let listed = [Published { size: 1, sha256: "a".repeat(64) }];
    assert!(!is_published(Path::new("/nonexistent/versions/2.1.325"), &listed));
    let root = tempfile::tempdir().unwrap();
    assert!(!is_published(root.path(), &listed));
}

#[tokio::test]
#[ignore = "needs the network: reads Anthropic's release host"]
async fn test_live_release_host_lists_a_published_version_and_not_an_unpublished_one() {
    let cache = tempfile::tempdir().unwrap();
    let releases = ClaudeReleases::new(perry_platform::claude_release::RELEASES, Some(cache.path().to_path_buf()));

    let listed = releases.published(VERSION).await.unwrap();
    assert!(listed.iter().all(|entry| entry.sha256.len() == 64 && entry.size > 0));
    assert!(cache.path().join(format!("{VERSION}.json")).exists());
    assert!(matches!(releases.published("0.0.1").await, Err(ServiceError::NotAvailable(_))));
}
