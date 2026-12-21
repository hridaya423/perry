mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::mcp_world::*;
use perry_brain::error::BrainError;
use perry_brain::mcp::authorization::{McpAuthError, McpOAuthCredential};
use perry_brain::mcp::oauth_session::McpOAuthSession;

fn session(credential: McpOAuthCredential, world: &Arc<FakeWorld>) -> McpOAuthSession {
    McpOAuthSession::new(credential, world.clone(), Arc::new(clock), Arc::new(|_| Ok(())), Arc::new(|| {}))
}

fn refusing_session(world: &Arc<FakeWorld>, reports: &Arc<AtomicUsize>) -> McpOAuthSession {
    let reports = reports.clone();
    McpOAuthSession::new(
        credential(30.0, Some("rt-1")),
        world.clone(),
        Arc::new(clock),
        Arc::new(|_| Err(BrainError::other("Refused"))),
        Arc::new(move || {
            reports.fetch_add(1, Ordering::SeqCst);
        }),
    )
}

#[tokio::test]
async fn test_a_fresh_token_is_returned_without_touching_the_network() {
    let world = FakeWorld::new();
    let session = session(default_credential(), &world);

    let token = session.access_token().await.unwrap();

    assert_eq!(token, "at-1");
    assert!(world.requests().is_empty());
}

#[tokio::test]
async fn test_an_expiring_token_is_refreshed_with_the_resource_and_the_rotated_token_is_persisted() {
    let world = FakeWorld::new();
    world.route("POST", "https://mcp.linear.app/token", |_| token_reply("at-2", Some("rt-2"), 7200));
    let saved: Arc<Mutex<Vec<McpOAuthCredential>>> = Arc::default();
    let sink = saved.clone();
    let session = McpOAuthSession::new(
        credential(30.0, Some("rt-1")),
        world.clone(),
        Arc::new(clock),
        Arc::new(move |credential| {
            sink.lock().unwrap().push(credential.clone());
            Ok(())
        }),
        Arc::new(|| {}),
    );

    let token = session.access_token().await.unwrap();

    assert_eq!(token, "at-2");
    let request = world.requests().first().cloned().unwrap();
    assert_eq!(form_field(&request, "grant_type").as_deref(), Some("refresh_token"));
    assert_eq!(form_field(&request, "refresh_token").as_deref(), Some("rt-1"));
    assert_eq!(form_field(&request, "client_id").as_deref(), Some("dcr-client"));
    assert_eq!(form_field(&request, "resource").as_deref(), Some("https://mcp.linear.app/mcp"));
    let saved = saved.lock().unwrap().clone();
    assert_eq!(
        saved.iter().map(|credential| credential.refresh_token.clone()).collect::<Vec<_>>(),
        [Some("rt-2".to_owned())]
    );
    assert_eq!(saved.first().unwrap().expires_at, Some(clock().adding(7200.0)));
}

#[tokio::test]
async fn test_a_refreshed_sign_in_that_cannot_be_saved_is_reported_once_and_the_request_still_gets_the_new_token() {
    let world = FakeWorld::new();
    world.route("POST", "https://mcp.linear.app/token", |_| token_reply("at-2", Some("rt-2"), 7200));
    let reports = Arc::new(AtomicUsize::new(0));
    let session = refusing_session(&world, &reports);

    let first = session.access_token().await.unwrap();
    let second = session.access_token().await.unwrap();
    let rejected = session.refreshed("at-1").await.unwrap();

    assert_eq!([first, second, rejected], ["at-2", "at-2", "at-2"]);
    assert_eq!(reports.load(Ordering::SeqCst), 1);
    assert_eq!(world.requests().len(), 1);
}

#[tokio::test]
async fn test_a_save_failure_is_still_reported_once_when_a_later_refresh_also_fails_to_save() {
    let world = FakeWorld::new();
    world.route("POST", "https://mcp.linear.app/token", |_| token_reply("at-2", Some("rt-2"), 7200));
    let reports = Arc::new(AtomicUsize::new(0));
    let session = refusing_session(&world, &reports);

    session.access_token().await.unwrap();
    session.refreshed("at-2").await.unwrap();

    assert_eq!(reports.load(Ordering::SeqCst), 1);
    assert_eq!(world.requests().len(), 2);
}

#[tokio::test]
async fn test_a_refresh_response_without_a_new_refresh_token_keeps_the_old_one() {
    let world = FakeWorld::new();
    world.route("POST", "https://mcp.linear.app/token", |_| token_reply("at-2", None, 3600));
    let session = session(credential(30.0, Some("rt-1")), &world);

    session.access_token().await.unwrap();

    let again = session.refreshed("at-2").await.unwrap();
    assert_eq!(again, "at-2");
    assert_eq!(
        world.requests().iter().map(|request| form_field(request, "refresh_token")).collect::<Vec<_>>(),
        [Some("rt-1".to_owned()), Some("rt-1".to_owned())]
    );
}

#[tokio::test]
async fn test_another_caller_already_refreshing_means_no_second_refresh() {
    let world = FakeWorld::new();
    world.route("POST", "https://mcp.linear.app/token", |_| token_reply("at-2", Some("rt-2"), 3600));
    let session = session(default_credential(), &world);

    let first = session.refreshed("at-1").await.unwrap();
    let second = session.refreshed("at-1").await.unwrap();

    assert_eq!([first, second], ["at-2", "at-2"]);
    assert_eq!(world.urls("POST").len(), 1);
}

#[tokio::test]
async fn test_a_rejected_refresh_token_means_signing_in_again() {
    let world = FakeWorld::new();
    world
        .route("POST", "https://mcp.linear.app/token", |_| (400, Vec::new(), br#"{"error":"invalid_grant"}"#.to_vec()));
    let session = session(credential(30.0, Some("rt-1")), &world);

    match session.access_token().await {
        Ok(token) => panic!("expected sign-in to be required, got {token}"),
        Err(error) => assert_eq!(error, BrainError::McpAuth(McpAuthError::SignInRequired)),
    }
}

#[tokio::test]
async fn test_no_refresh_token_means_signing_in_again() {
    let session = session(credential(3600.0, None), &FakeWorld::new());
    match session.refreshed("at-1").await {
        Ok(token) => panic!("expected sign-in to be required, got {token}"),
        Err(error) => assert_eq!(error, BrainError::McpAuth(McpAuthError::SignInRequired)),
    }
}
