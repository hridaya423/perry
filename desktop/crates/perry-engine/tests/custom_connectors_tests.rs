mod integrations_support;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use integrations_support::*;
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_core::TrustTier;
use perry_core::keychain_store::KeychainStore;
use perry_engine::integrations::custom_connectors::{
    CustomConnector, CustomConnectors, CustomConnectorsParts, CustomEndpoint, CustomSecret, KEYCHAIN_SERVICE, Status,
};
use perry_platform::StdFileSystem;
use perry_platform::testing::url_opener::RecordingUrlOpener;
use url::Url;

#[test]
#[ignore = "a fixture: the connector tests start it as an MCP server"]
fn fixture_mcp_server() {
    serve_fake_mcp();
}

#[test]
#[ignore = "a fixture: the connector tests start it as an MCP server"]
fn fixture_mcp_server_needing_a_six_letter_notes_key() {
    if std::env::var("NOTES_KEY").map(|key| key.chars().count()) != Ok(6) {
        std::process::exit(1);
    }
    serve_fake_mcp();
}

#[test]
#[ignore = "a fixture: the connector tests start it as an MCP server"]
fn fixture_mcp_server_that_stops_after_two_seconds() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(2));
        std::process::exit(0);
    });
    serve_fake_mcp();
}

#[test]
#[ignore = "a fixture: the connector tests start it as an MCP server"]
fn fixture_silent_server() {
    std::thread::sleep(Duration::from_secs(30));
}

struct World {
    directory: tempfile::TempDir,
    secrets: Arc<FlakySecretStore>,
}

impl World {
    fn new() -> Self {
        Self { directory: tempfile::tempdir().unwrap(), secrets: Arc::new(FlakySecretStore::default()) }
    }

    fn keychain(&self) -> KeychainStore {
        KeychainStore::new(KEYCHAIN_SERVICE, self.secrets.clone())
    }

    fn make_in(&self, directory: PathBuf, host: &Arc<PerryToolHost>, timeout: Duration) -> CustomConnectors {
        let opener = Arc::new(RecordingUrlOpener::default());
        CustomConnectors::new(CustomConnectorsParts {
            directory: Some(directory),
            files: Arc::new(StdFileSystem),
            host: host.clone(),
            timeout,
            keychain: self.keychain(),
            http: Arc::new(perry_brain::http::ReqwestLineStreaming::shared()),
            user_agent: perry_engine::integrations::oauth::browser_user_agent(opener),
        })
    }

    fn make(&self, host: &Arc<PerryToolHost>) -> CustomConnectors {
        self.make_in(self.directory.path().to_path_buf(), host, Duration::from_secs(20))
    }

    fn accounts(&self) -> Vec<String> {
        self.keychain().accounts().unwrap()
    }

    fn unwritable_directory(&self) -> PathBuf {
        let blocker = self.directory.path().join("blocker");
        std::fs::write(&blocker, b"").unwrap();
        blocker
    }

    fn block_directory(&self) {
        std::fs::remove_dir_all(self.directory.path()).unwrap();
        std::fs::write(self.directory.path(), b"").unwrap();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let path = self.directory.path();
        if path.is_file() {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::create_dir(path);
        }
    }
}

fn host() -> Arc<PerryToolHost> {
    Arc::new(PerryToolHost::new(Vec::new()))
}

fn fake_server() -> CustomEndpoint {
    CustomEndpoint::Command(fixture_command("fixture_mcp_server"))
}

fn agent_tools(host: &PerryToolHost) -> Vec<String> {
    host.specs(ToolSurface::Agent).into_iter().map(|spec| spec.name).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_command_key_reaches_the_server_only_through_its_variable_and_leaves_with_remove() {
    let world = World::new();
    let connectors = world.make(&host());
    let gated = CustomEndpoint::Command(fixture_command("fixture_mcp_server_needing_a_six_letter_notes_key"));

    let status = connectors
        .add(CustomConnector::new("Keyed", gated, Some(CustomSecret::Environment("NOTES_KEY".into()))), Some("s3cret"))
        .await;

    assert_eq!(status, Status::Ready { tool_count: 2 });
    let saved = std::fs::read_to_string(world.directory.path().join("connectors.json")).unwrap();
    assert!(!saved.contains("s3cret"));
    assert_eq!(world.accounts().len(), 1);

    connectors.remove(connectors.connectors()[0].id);
    assert_eq!(world.accounts(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_server_that_stops_drops_its_tools_and_can_reconnect() {
    let world = World::new();
    let host = host();
    let connectors = world.make(&host);
    let dying = CustomEndpoint::Command(fixture_command("fixture_mcp_server_that_stops_after_two_seconds"));

    let status = connectors.add(CustomConnector::new("Dying", dying, None), None).await;
    assert_eq!(status, Status::Ready { tool_count: 2 });
    let id = connectors.connectors()[0].id;

    for _ in 0..100 {
        if connectors.status().get(&id) != Some(&Status::Ready { tool_count: 2 }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(connectors.status().get(&id), Some(&Status::Failed("The server stopped.".into())));
    assert!(agent_tools(&host).is_empty());
    assert_eq!(connectors.connectors().iter().map(|connector| connector.name.clone()).collect::<Vec<_>>(), ["Dying"]);

    connectors.reconnect(id, true);
    for _ in 0..100 {
        if connectors.status().get(&id) == Some(&Status::Ready { tool_count: 2 }) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(connectors.status().get(&id), Some(&Status::Ready { tool_count: 2 }));
    connectors.forget_all();
}

#[tokio::test(flavor = "multi_thread")]
async fn test_command_key_without_a_variable_is_rejected_before_anything_is_stored() {
    let world = World::new();
    let connectors = world.make(&host());

    let status = connectors
        .add(
            CustomConnector::new("Keyed", fake_server(), Some(CustomSecret::Environment("not a name".into()))),
            Some("s3cret"),
        )
        .await;

    assert_eq!(status, Status::Failed("Name the variable the server reads its key from, like API_KEY.".into()));
    assert_eq!(world.accounts(), Vec::<String>::new());
    assert!(connectors.connectors().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_added_command_connector_exposes_approval_gated_tools_and_persists() {
    let world = World::new();
    let host = host();
    let connectors = world.make(&host);

    let status = connectors.add(CustomConnector::new("Fake Notes", fake_server(), None), None).await;

    assert_eq!(status, Status::Ready { tool_count: 2 });
    assert_eq!(agent_tools(&host), ["mcp.fake-notes.mutate", "mcp.fake-notes.search"]);
    assert_eq!(host.spec("mcp.fake-notes.mutate").map(|spec| spec.tier), Some(TrustTier::Orange));
    let reloaded: Vec<String> =
        world.make(&self::host()).connectors().into_iter().map(|connector| connector.name).collect();
    assert_eq!(reloaded, ["Fake Notes"]);

    let id = connectors.connectors()[0].id;
    connectors.remove(id);
    assert!(agent_tools(&host).is_empty());
    assert!(world.make(&self::host()).connectors().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_silent_server_times_out_and_is_not_saved() {
    let world = World::new();
    let host = host();
    let connectors = world.make_in(world.directory.path().to_path_buf(), &host, Duration::from_secs(1));

    let status = connectors
        .add(
            CustomConnector::new("Silent", CustomEndpoint::Command(fixture_command("fixture_silent_server")), None),
            None,
        )
        .await;

    assert_eq!(status, Status::Failed("The server didn’t answer within 1 second.".into()));
    assert!(connectors.connectors().is_empty());
    assert!(world.make(&host).connectors().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_duplicate_names_are_rejected() {
    let world = World::new();
    let connectors = world.make(&host());
    connectors.add(CustomConnector::new("Fake Notes", fake_server(), None), None).await;

    let duplicate = connectors.add(CustomConnector::new("fake notes", fake_server(), None), None).await;

    assert_eq!(duplicate, Status::Failed("A connector called fake notes already exists.".into()));
    let lookalike = connectors.add(CustomConnector::new("fake_notes", fake_server(), None), None).await;
    assert_eq!(lookalike, Status::Failed("That name is too close to Fake Notes. Pick another.".into()));
    assert_eq!(connectors.connectors().len(), 1);
    connectors.disconnect_all();
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_connector_that_cannot_be_saved_is_disconnected_forgotten_and_its_key_cleared() {
    let world = World::new();
    let host = host();
    let connectors = world.make_in(world.unwritable_directory(), &host, Duration::from_secs(20));

    let status = connectors
        .add(
            CustomConnector::new("Keyed", fake_server(), Some(CustomSecret::Environment("API_KEY".into()))),
            Some("s3cret"),
        )
        .await;

    assert_eq!(status, Status::Failed("I couldn’t save the connector.".into()));
    assert!(connectors.connectors().is_empty());
    assert!(agent_tools(&host).is_empty());
    assert_eq!(world.secrets.accounts_list(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_failed_add_also_says_when_its_key_could_not_be_cleared() {
    let world = World::new();
    let connectors = world.make_in(world.unwritable_directory(), &host(), Duration::from_secs(20));
    world.secrets.refuse(false, true);

    let status = connectors
        .add(
            CustomConnector::new("Keyed", fake_server(), Some(CustomSecret::Environment("API_KEY".into()))),
            Some("s3cret"),
        )
        .await;

    assert_eq!(
        status,
        Status::Failed(format!(
            "I couldn’t save the connector. I couldn’t clear its key from your {}.",
            perry_core::machine::CREDENTIAL_STORE
        ))
    );
    assert_eq!(world.secrets.accounts_list().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_removing_a_connector_whose_key_stays_in_the_keychain_says_so() {
    let world = World::new();
    let connectors = world.make(&host());
    connectors
        .add(
            CustomConnector::new("Keyed", fake_server(), Some(CustomSecret::Environment("API_KEY".into()))),
            Some("s3cret"),
        )
        .await;
    let id = connectors.connectors()[0].id;
    world.secrets.refuse(false, true);

    let failure = connectors.remove(id);

    assert_eq!(
        failure,
        Some(format!(
            "I removed the connector, but couldn’t clear its key from your {}.",
            perry_core::machine::CREDENTIAL_STORE
        ))
    );
    assert!(connectors.connectors().is_empty());
    assert_eq!(world.secrets.accounts_list().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_removing_a_connector_whose_list_cannot_be_saved_says_it_may_come_back() {
    let world = World::new();
    let connectors = world.make(&host());
    connectors.add(CustomConnector::new("Fake Notes", fake_server(), None), None).await;
    let id = connectors.connectors()[0].id;
    world.block_directory();

    let failure = connectors.remove(id);

    assert_eq!(
        failure.as_deref(),
        Some("I couldn’t save the change. The connector may come back when Perry restarts.")
    );
    assert!(connectors.connectors().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_removing_reports_both_a_save_failure_and_a_key_left_in_the_keychain() {
    let world = World::new();
    let connectors = world.make(&host());
    connectors
        .add(
            CustomConnector::new("Keyed", fake_server(), Some(CustomSecret::Environment("API_KEY".into()))),
            Some("s3cret"),
        )
        .await;
    let id = connectors.connectors()[0].id;
    world.secrets.refuse(false, true);
    world.block_directory();

    let failure = connectors.remove(id);

    assert_eq!(
        failure,
        Some(format!(
            "I couldn’t save the change. The connector may come back when Perry restarts. Its key is also still in your {}.",
            perry_core::machine::CREDENTIAL_STORE
        ))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_remote_plain_http_is_rejected_before_the_token_is_stored() {
    let world = World::new();
    let connectors = world.make(&host());

    let status = connectors
        .add(
            CustomConnector::new("Remote", CustomEndpoint::Url(Url::parse("http://example.com/mcp").unwrap()), None),
            Some("token"),
        )
        .await;

    assert_eq!(
        status,
        Status::Failed(format!(
            "Use an https address. Plain http only works for servers on this {}.",
            perry_core::machine::COMPUTER
        ))
    );
    assert!(connectors.connectors().is_empty());
    assert_eq!(world.accounts(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_key_never_reaches_the_slice_the_saved_list_or_an_error() {
    let world = World::new();
    let connectors = world.make(&host());
    let gated = CustomEndpoint::Command(fixture_command("fixture_mcp_server_needing_a_six_letter_notes_key"));

    let refused = connectors
        .add(
            CustomConnector::new("Wrong", gated.clone(), Some(CustomSecret::Environment("NOTES_KEY".into()))),
            Some("seven77"),
        )
        .await;
    let ready = connectors
        .add(CustomConnector::new("Keyed", gated, Some(CustomSecret::Environment("NOTES_KEY".into()))), Some("s3cret"))
        .await;

    assert!(refused.is_failed());
    assert_eq!(ready, Status::Ready { tool_count: 2 });
    let Status::Failed(message) = refused else { unreachable!() };
    assert!(!message.contains("seven77"));
    let slice = serde_json::to_string(&*connectors.subscribe().borrow()).unwrap();
    assert!(!slice.contains("s3cret") && !slice.contains("seven77"));
    let saved = std::fs::read_to_string(world.directory.path().join("connectors.json")).unwrap();
    assert!(!saved.contains("s3cret") && !saved.contains("seven77"));
    connectors.forget_all();
}

#[tokio::test]
async fn a_list_saved_by_the_mac_app_loads_and_is_saved_back_in_its_form() {
    let world = World::new();
    std::fs::write(
        world.directory.path().join("connectors.json"),
        r#"[{"id":"0F8FAD5B-D9CB-469F-A165-70867728950E","name":"Notes","endpoint":{"command":{"_0":"npx notes"}},"secret":{"environment":{"_0":"NOTES_KEY"}}},{"id":"7C9E6679-7425-40DE-944B-E07FC1F90AE7","name":"Hosted","endpoint":{"url":{"_0":"https:\/\/mcp.example.com\/mcp"}},"secret":{"oauth":{}}},{"id":"16FD2706-8BAF-433B-82EB-8C7FADA847DA","name":"Plain","endpoint":{"url":{"_0":"https:\/\/plain.example.com\/mcp"}}}]"#,
    )
    .unwrap();
    let connectors = world.make(&host());

    let loaded = connectors.connectors();

    assert_eq!(
        loaded.iter().map(|connector| connector.name.as_str()).collect::<Vec<_>>(),
        ["Notes", "Hosted", "Plain"]
    );
    assert_eq!(CustomConnector::account(loaded[0].id), "0F8FAD5B-D9CB-469F-A165-70867728950E");
    assert_eq!(loaded[0].endpoint, CustomEndpoint::Command("npx notes".into()));
    assert_eq!(loaded[0].secret, Some(CustomSecret::Environment("NOTES_KEY".into())));
    assert_eq!(loaded[1].endpoint, CustomEndpoint::Url(Url::parse("https://mcp.example.com/mcp").unwrap()));
    assert_eq!(loaded[1].secret, Some(CustomSecret::Oauth));
    assert_eq!(loaded[2].secret, None);

    connectors.remove(loaded[2].id);

    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(world.directory.path().join("connectors.json")).unwrap()).unwrap();
    assert_eq!(
        saved,
        serde_json::json!([
            {"id": "0F8FAD5B-D9CB-469F-A165-70867728950E", "name": "Notes", "endpoint": {"command": {"_0": "npx notes"}}, "secret": {"environment": {"_0": "NOTES_KEY"}}},
            {"id": "7C9E6679-7425-40DE-944B-E07FC1F90AE7", "name": "Hosted", "endpoint": {"url": {"_0": "https://mcp.example.com/mcp"}}, "secret": {"oauth": {}}}
        ])
    );
}
