mod integrations_support;

use integrations_support::*;
use perry_core::date::Date;
use perry_engine::integrations::app_icons::{self, ENTRIES};
use perry_engine::integrations::catalog::RemoteIntegrationQuickAction;
use perry_engine::integrations::client::RemoteIntegrationClient;
use perry_engine::integrations::oauth_credentials::{
    INTEGRATIONS_SERVICE, OAuthCredentialStore, OAuthToken, StoredOAuthCredential,
};
use perry_engine::integrations::sign_in::OAuthClientCredentials;

const ACCESS: &str = "xoxp-access-7f3a";
const REFRESH: &str = "xoxe-refresh-91bc";
const SECRET: &str = "client-secret-55de";

fn credential(expires_at: Date) -> StoredOAuthCredential {
    StoredOAuthCredential::new(
        OAuthToken::new(ACCESS).refresh_token(REFRESH).expires_at(expires_at),
        "client",
        Some(SECRET.into()),
        None,
    )
}

fn assert_hides_secrets(text: &str) {
    for secret in [ACCESS, REFRESH, SECRET] {
        assert!(!text.contains(secret), "{secret} leaked into {text}");
    }
}

#[test]
fn debug_output_never_shows_a_token_or_client_secret() {
    let stored = credential(Date::from_reference(0.0));

    assert_hides_secrets(&format!("{stored:?} {:?} {:#?}", stored.token, stored));
    assert_hides_secrets(&format!("{:?}", OAuthClientCredentials::new("client", Some(SECRET))));
}

#[tokio::test]
async fn a_failed_refresh_or_read_never_puts_a_token_in_the_error() {
    let definition = catalog("slack");
    for (expires_at, status) in [(Date::from_reference(-1.0e9), 400), (Date::from_reference(1.0e10), 500)] {
        let keychain = keychain(INTEGRATIONS_SERVICE).0;
        OAuthCredentialStore::new(keychain.clone()).save(&credential(expires_at), &definition).await.unwrap();
        let echo = ScriptedTransport::always(
            status,
            &format!(
                r#"{{"error":"bad","access_token":"{ACCESS}","refresh_token":"{REFRESH}","client_secret":"{SECRET}"}}"#
            ),
        );
        let client = RemoteIntegrationClient::new(keychain, Some(echo.transport()), permissions());

        let error = client
            .preview(&definition, &RemoteIntegrationQuickAction::new("probe", "Probe", "/conversations.list"))
            .await
            .expect_err("the provider refused");

        assert_hides_secrets(&error.to_string());
        assert_hides_secrets(&format!("{error:?}"));
    }
}

#[tokio::test]
async fn a_reply_that_echoes_a_token_is_redacted_before_anyone_sees_it() {
    let definition = catalog("slack");
    let keychain = keychain(INTEGRATIONS_SERVICE).0;
    OAuthCredentialStore::new(keychain.clone())
        .save(&credential(Date::from_reference(1.0e10)), &definition)
        .await
        .unwrap();
    let echo = ScriptedTransport::always(
        200,
        &format!(
            r#"{{"ok":true,"authed_user":{{"access_token":"{ACCESS}","refresh_token":"{REFRESH}"}},"client_secret":"{SECRET}"}}"#
        ),
    );
    let client = RemoteIntegrationClient::new(keychain, Some(echo.transport()), permissions());

    let text = client
        .preview(&definition, &RemoteIntegrationQuickAction::new("probe", "Probe", "/conversations.list"))
        .await
        .unwrap();

    assert!(text.contains("[redacted]"), "{text}");
    assert_hides_secrets(&text);
}

#[test]
fn integration_code_writes_nothing_to_a_log_or_the_console() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/integrations");
    for entry in std::fs::read_dir(&directory).unwrap() {
        let path = entry.unwrap().path();
        let source = std::fs::read_to_string(&path).unwrap();
        for call in [
            "println!",
            "eprintln!",
            "print!",
            "eprint!",
            "dbg!",
            "tracing::",
            "log::",
            "info!",
            "debug!",
            "warn!",
            "error!",
            "trace!",
        ] {
            let called = source
                .match_indices(call)
                .any(|(at, _)| !source[..at].ends_with(|before: char| before.is_alphanumeric() || before == '_'));
            assert!(!called, "{} calls {call}", path.display());
        }
    }
}

#[test]
fn every_brand_entry_names_the_mac_bundle_id_from_swift() {
    let bundles: Vec<(&str, Vec<&str>)> =
        ENTRIES.iter().map(|entry| (entry.id, entry.apps.iter().map(|app| app.macos).collect())).collect();

    assert_eq!(
        bundles,
        vec![
            ("notion", vec!["notion.id"]),
            ("slack", vec!["com.tinyspeck.slackmacgap"]),
            ("linear", vec!["com.linear"]),
            ("github", vec!["com.github.GitHubClient"]),
            ("google-drive", vec!["com.google.drivefs"]),
            ("google-calendar", vec![]),
            ("google-gmail", vec![]),
            ("microsoft", vec!["com.microsoft.Outlook", "com.microsoft.Outlook"]),
            ("apple-calendar", vec!["com.apple.iCal"]),
            ("chatgpt", vec!["com.openai.chat", "com.openai.codex"]),
            ("claude", vec!["com.anthropic.claudefordesktop"]),
        ]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn brand_icons_look_up_bundle_ids_on_macos() {
    assert_eq!(
        app_icons::icon_candidates("chatgpt", Some("com.example.app")),
        ["com.openai.chat", "com.openai.codex", "com.example.app"]
    );
    assert_eq!(app_icons::icon_candidates("apple-calendar", None), ["com.apple.iCal"]);
    assert_eq!(app_icons::icon_candidates("microsoft", None), ["com.microsoft.Outlook"]);
}

#[cfg(windows)]
#[test]
fn brand_icons_look_up_executables_and_app_ids_on_windows() {
    assert_eq!(
        app_icons::icon_candidates("microsoft", Some("chrome.exe")),
        ["OUTLOOK.EXE", "Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows", "chrome.exe"]
    );
    assert_eq!(app_icons::icon_candidates("chatgpt", None), ["ChatGPT.exe"]);
    assert_eq!(app_icons::icon_candidates("slack", None), ["slack.exe"]);
    assert_eq!(app_icons::icon_candidates("apple-calendar", None), Vec::<String>::new());
}

#[cfg(target_os = "linux")]
#[test]
fn brand_icons_look_up_desktop_entries_on_linux() {
    assert_eq!(app_icons::icon_candidates("slack", Some("code.desktop")), ["slack.desktop", "code.desktop"]);
    assert_eq!(app_icons::icon_candidates("notion", None), Vec::<String>::new());
    assert_eq!(app_icons::icon_candidates("apple-calendar", None), Vec::<String>::new());
}
