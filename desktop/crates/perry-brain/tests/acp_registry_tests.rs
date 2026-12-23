use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpDataLoading, HttpRequest, HttpResponse};
use perry_brain::providers::acp_registry::{
    AcpInstallError, AcpRegistry, AcpRegistryEntry, Availability, is_executable,
};
use sha2::{Digest, Sha256};
use url::Url;

const REGISTRY: &str = r#"
{"agents":[
  {"id":"pkg","name":"Pkg","version":"1.0","description":"d","distribution":{"npx":{"package":"pkg@1.0","args":["--acp"],"env":{"A":"1"}}}},
  {"id":"bin","name":"Bin","version":"2.0","distribution":{"binary":{"darwin-aarch64":{"archive":"https://example.invalid/bin.tar.gz","cmd":"./bin","args":["acp"],"sha256":"abc"}}}},
  {"id":"nosum","name":"NoSum","version":"1","distribution":{"binary":{"darwin-aarch64":{"archive":"https://example.invalid/x.tar.gz","cmd":"./x"}}}},
  {"id":"linux","name":"Linux","version":"1","distribution":{"binary":{"linux-x86_64":{"archive":"https://example.invalid/l.tar.gz","cmd":"./l"}}}},
  {"id":"plain","name":"Plain","version":"1","distribution":{"binary":{"darwin-aarch64":{"archive":"http://example.invalid/p.tar.gz","cmd":"./p","sha256":"abc"}}}}
]}"#;

#[test]
fn test_parses_only_agents_this_mac_can_run_over_https() {
    assert_eq!(
        AcpRegistry::parse(REGISTRY.as_bytes()).iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(),
        ["pkg", "bin", "nosum"]
    );
}

#[test]
fn test_package_agents_need_their_launcher_and_binaries_need_a_checksum() {
    let entries = AcpRegistry::parse(REGISTRY.as_bytes());
    let npx = PathBuf::from("/opt/homebrew/bin/npx");
    let Availability::Ready(agent) = entries[0].availability(|name| (name == "npx").then(|| npx.clone())) else {
        panic!("expected a runnable agent")
    };
    assert_eq!(agent.command, npx.to_string_lossy());
    assert_eq!(agent.arguments, ["-y", "pkg@1.0", "--acp"]);
    assert_eq!(agent.environment, BTreeMap::from([("A".to_owned(), "1".to_owned())]));
    assert_eq!(entries[0].availability(|_| None), Availability::Unavailable("Needs Node.js (npx).".into()));
    let Availability::Download { sha256, command, arguments, .. } = entries[1].availability(|_| None) else {
        panic!("expected a verified download")
    };
    assert_eq!((sha256.as_str(), command.as_str(), arguments), ("abc", "./bin", vec!["acp".to_owned()]));
    assert_eq!(
        entries[2].availability(|_| None),
        Availability::Unavailable("The registry gives no checksum, so Perry won’t download it.".into())
    );
}

struct StubArchive(Vec<u8>);

#[async_trait]
impl HttpDataLoading for StubArchive {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        Ok((HttpResponse::new(request.url, 200, Vec::new()), self.0.clone()))
    }
}

fn tar_gz(name: &str, contents: &[u8], mode: u32) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_size(contents.len() as u64);
    header.set_mode(mode);
    header.set_cksum();
    builder.append_data(&mut header, name, contents).unwrap();
    let mut encoder = builder.into_inner().unwrap();
    encoder.flush().unwrap();
    encoder.finish().unwrap()
}

async fn install(
    entry: &AcpRegistryEntry,
    sha256: &str,
    command: &str,
    arguments: Vec<String>,
    root: &Path,
    session: &StubArchive,
) -> Result<perry_brain::providers::acp_agent::AcpAgent, BrainError> {
    let remote = Url::parse("https://example.invalid/agent.tar.gz").unwrap();
    AcpRegistry::install(entry, &remote, sha256, command, arguments, BTreeMap::new(), root, session).await
}

#[tokio::test]
async fn test_install_verifies_the_checksum_and_keeps_the_command_inside_its_folder() {
    let work = tempfile::tempdir().unwrap();
    let bytes = tar_gz("agent", b"#!/bin/sh\n", 0o755);
    let sum: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    let session = StubArchive(bytes);
    let entry = AcpRegistryEntry::new("stub", "Stub", "1", "", Vec::new());
    let root = work.path().join("agents");

    let agent = install(&entry, &sum, "./agent", vec!["acp".into()], &root, &session).await.unwrap();
    assert!(is_executable(Path::new(&agent.command)));
    assert_eq!(agent.arguments, ["acp"]);

    match install(&entry, &"0".repeat(64), "./agent", Vec::new(), &root, &session).await {
        Err(BrainError::AcpInstall(error)) => assert_eq!(error, AcpInstallError::ChecksumMismatch),
        other => panic!("expected a checksum failure, got {other:?}"),
    }
    match install(&entry, &sum, "../../escape", Vec::new(), &root, &session).await {
        Err(BrainError::AcpInstall(error)) => assert_eq!(error, AcpInstallError::MissingCommand),
        other => panic!("expected the command to stay inside its folder, got {other:?}"),
    }
    for unsafe_name in ["../victim", "..", "a/b", ""] {
        let bad = AcpRegistryEntry::new(unsafe_name, "Bad", "1", "", Vec::new());
        match install(&bad, &sum, "./agent", Vec::new(), &root, &session).await {
            Err(BrainError::AcpInstall(error)) => assert_eq!(error, AcpInstallError::UnsafeName),
            other => panic!("expected {unsafe_name} to be refused, got {other:?}"),
        }
    }
}
