use std::path::Path;

use perry_brain::providers::acp_registry::{AcpRegistry, Availability, is_executable};

#[tokio::test]
#[ignore = "Set PERRY_LIVE_ACP_REGISTRY=1 to contact the ACP registry."]
async fn test_fetches_the_real_registry_and_installs_a_checksummed_agent() {
    assert_eq!(
        std::env::var("PERRY_LIVE_ACP_REGISTRY").as_deref(),
        Ok("1"),
        "Set PERRY_LIVE_ACP_REGISTRY=1 to contact the ACP registry."
    );
    let session = AcpRegistry::default_session();
    let entries = AcpRegistry::fetch(&session).await.unwrap();
    assert!(entries.len() > 30);
    let goose = entries.iter().find(|entry| entry.id == "goose").expect("goose is in the registry");
    let Availability::Download { archive, sha256, command, arguments, environment } = goose.availability(|_| None)
    else {
        panic!("expected a checksummed download")
    };
    let root = tempfile::tempdir().unwrap();
    let agent = AcpRegistry::install(goose, &archive, &sha256, &command, arguments, environment, root.path(), &session)
        .await
        .unwrap();
    assert!(is_executable(Path::new(&agent.command)));
    assert_eq!(agent.arguments, ["acp"]);
}
