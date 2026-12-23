mod integrations_support;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use integrations_support::*;
use perry_brain::error::BrainError;
use perry_brain::mcp::authorization::{AuthorizationUrlMaker, McpAuthorizationUserAgent};
use perry_brain::model_fit::ModelFit;
use perry_engine::brain::local::brain::LocalBrain;
use perry_engine::brain::local::downloader::ModelDownloader;
use perry_engine::brain::local::provider::model_name;
use perry_engine::integrations::catalog::RemoteIntegrationDefinition;
use perry_engine::integrations::client::{RemoteIntegrationClient, RemoteIntegrationError};
use perry_engine::integrations::connections::{IntegrationConnections, IntegrationOperationState};
use perry_engine::integrations::oauth::OAuthCoordinator;
use perry_engine::integrations::oauth_credentials::{IntegrationError, OAuthError};
use perry_engine::integrations::sign_in::{BundledOAuthClients, WebAuthenticationSessionUserAgent};
use perry_engine::preferences::LOCAL_MODEL;
use perry_engine::settings::{gigabytes_in, is_unsaved, running_note};
use perry_platform::defaults::MemoryDefaults;
use perry_platform::service::ServiceError;
use tokio::sync::oneshot;
use url::Url;

#[derive(Default)]
struct HangingAgent {
    began: AtomicBool,
}

#[async_trait]
impl McpAuthorizationUserAgent for HangingAgent {
    async fn authorize(&self, _make_authorization_url: AuthorizationUrlMaker) -> Result<Url, BrainError> {
        self.began.store(true, Ordering::SeqCst);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            _ = perry_brain::cancel::cancelled() => {}
        }
        Err(BrainError::Cancelled)
    }
}

fn make_connections(agent: Arc<HangingAgent>) -> (IntegrationConnections, RemoteIntegrationDefinition) {
    let permissions = permissions();
    let coordinator: OAuthCoordinator = platform_coordinator(credential_store())
        .with_session_agent(Arc::new(move |_redirect: Url| -> Arc<dyn McpAuthorizationUserAgent> { agent.clone() }))
        .with_transport(ScriptedTransport::unreachable().transport());
    let client = RemoteIntegrationClient::new(
        keychain("dev.perry.tests.rough-edges").0,
        Some(ScriptedTransport::unreachable().transport()),
        permissions.clone(),
    );
    let bundled =
        BundledOAuthClients::new(Some(BTreeMap::from([("PerryOAuthLinearClientID".to_owned(), "lin-id".to_owned())])));
    let connections = IntegrationConnections::new(Arc::new(coordinator), Arc::new(client), permissions, bundled);
    (connections, catalog("linear"))
}

#[tokio::test]
async fn test_cancelling_a_sign_in_mid_flow_returns_the_row_to_idle() {
    let agent = Arc::new(HangingAgent::default());
    let (connections, linear) = make_connections(agent.clone());
    let (sender, finished) = oneshot::channel();
    connections.connect(&linear, "", None, None, Box::new(move |result| drop(sender.send(result))));
    for _ in 0..500 {
        if agent.began.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(agent.began.load(Ordering::SeqCst));

    connections.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(5), finished).await.expect("sign-in ended").unwrap();

    let error = outcome.expect_err("expected a failure");
    assert_eq!(IntegrationOperationState::resulting(&error), IntegrationOperationState::Idle);
}

#[test]
fn test_state_mapping_treats_cancellation_as_idle_and_expiry_as_reconnect() {
    let state = |error: IntegrationError| IntegrationOperationState::resulting(&error);
    assert_eq!(state(BrainError::Cancelled.into()), IntegrationOperationState::Idle);
    assert_eq!(state(OAuthError::Cancelled.into()), IntegrationOperationState::Idle);
    assert_eq!(state(OAuthError::RefreshFailed(400).into()), IntegrationOperationState::NeedsReconnect);
    assert_eq!(state(RemoteIntegrationError::AuthenticationRequired.into()), IntegrationOperationState::NeedsReconnect);
    assert_eq!(
        state(RemoteIntegrationError::ProviderReturned("nope".into()).into()),
        IntegrationOperationState::Failed("nope".into())
    );
}

#[tokio::test]
async fn test_testing_an_integration_without_a_credential_asks_to_reconnect() {
    let (connections, linear) = make_connections(Arc::new(HangingAgent::default()));
    let outcome = tokio::time::timeout(Duration::from_secs(5), connections.test(&linear)).await.expect("test ended");
    let error = outcome.expect_err("expected a failure");
    assert_eq!(IntegrationOperationState::resulting(&error), IntegrationOperationState::NeedsReconnect);
}

#[test]
fn test_closing_the_system_sign_in_sheet_becomes_the_cancelled_error() {
    let mapped = WebAuthenticationSessionUserAgent::normalized(ServiceError::Denied("closed".into()));
    assert!(matches!(mapped, BrainError::Cancelled));
    assert_eq!(IntegrationOperationState::resulting(&mapped.into()), IntegrationOperationState::Idle);

    let other = WebAuthenticationSessionUserAgent::normalized(ServiceError::NotAvailable("no window".into()));
    assert!(!matches!(other, BrainError::Cancelled));
}

#[test]
fn test_profile_fields_save_only_when_they_changed() {
    let fields =
        |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<Vec<_>>();
    assert!(!is_unsaved("Name", &fields(&[("Name", "Ada")]), &fields(&[("Name", "Ada")])));
    assert!(!is_unsaved("Name", &fields(&[]), &fields(&[("Name", "")])));
    assert!(is_unsaved("Name", &fields(&[("Name", "Ada L")]), &fields(&[("Name", "Ada")])));
    assert!(is_unsaved("Work", &fields(&[("Work", "Math")]), &fields(&[])));
}

#[test]
fn test_a_chosen_model_that_is_not_downloaded_offers_a_download_and_names_the_one_running() {
    let directory = tempfile::tempdir().unwrap();
    let lineup = ModelFit::lineup();
    let (large, small) = (lineup[0].clone(), lineup[1].clone());
    let installed = directory.path().join(small.id());
    std::fs::create_dir_all(&installed).unwrap();
    for file in &small.files {
        std::fs::write(installed.join(file), b"").unwrap();
    }
    let defaults = Arc::new(MemoryDefaults::default());
    LOCAL_MODEL.set(defaults.as_ref(), Some(large.id()));
    let local = LocalBrain::new(
        None,
        ModelDownloader::default(),
        directory.path(),
        directory.path().join("bench.json"),
        defaults,
    );

    assert_eq!(local.phase(), perry_contract::state::brain::LocalPhase::Ready);
    assert_eq!(local.installed().map(|rung| rung.id()), Some(small.id()));
    assert_eq!(local.substitute(&large).map(|rung| rung.id()), Some(small.id()));
    assert_eq!(local.substitute(&small), None);
    assert_eq!(
        running_note(&large, &small, &[]),
        format!("Using {} until {} is downloaded.", model_name(&small), model_name(&large))
    );
}

#[test]
fn test_gigabyte_figures_use_the_current_locale() {
    assert_eq!(gigabytes_in(4.5, 1, "en_US.UTF-8"), "4.5");
    assert_eq!(gigabytes_in(4.5, 1, "de_DE.UTF-8"), "4,5");
    assert_eq!(gigabytes_in(8.0, 0, "en_US.UTF-8"), "8");
    assert_eq!(gigabytes_in(8.0, 0, "fr_FR"), "8");
}
