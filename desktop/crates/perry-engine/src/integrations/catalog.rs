//! `RemoteIntegrationCatalog.swift`: the remote integrations Perry knows, the reads each one allows,
//! and the per-integration switch for writes.

use std::collections::BTreeMap;
use std::sync::Arc;

use perry_brain::json_value::JsonValue;
use perry_core::date::Date;
use perry_core::integration_descriptor::{CredentialReference, IntegrationDescriptor};
use perry_core::network_endpoint_policy::{NetworkEndpointError, require_safe};
use perry_platform::defaults::Defaults;
use url::Url;

use super::oauth_credentials::{INTEGRATIONS_SERVICE, OAuthToken};
use super::sign_in::{BundledClientKeys, OAuthRedirectKind, OAuthRevocation};
use super::writes::{RemoteIntegrationWriteOperation, RemoteIntegrationWriteRequest};
use crate::preferences::remote_writes_key;

pub use perry_brain::oauth::OAuthClientAuth;

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteIntegrationQuickAction {
    pub id: String,
    pub title: String,
    pub method: String,
    pub path: String,
    pub body: Option<BTreeMap<String, JsonValue>>,
    pub search_field: Option<String>,
}

impl RemoteIntegrationQuickAction {
    pub fn new(id: &str, title: &str, path: &str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            method: "GET".into(),
            path: path.into(),
            body: None,
            search_field: None,
        }
    }

    fn post(id: &str, title: &str, path: &str, body: BTreeMap<String, JsonValue>) -> Self {
        Self { method: "POST".into(), body: Some(body), ..Self::new(id, title, path) }
    }

    pub fn resolved_path(&self, now: Date) -> String {
        self.path.replace("{now}", &now.iso8601())
    }

    pub fn body_data(&self) -> Option<Vec<u8>> {
        self.body.as_ref().map(|body| JsonValue::Object(body.clone()).data())
    }

    pub fn searching(&self, query: &str) -> Self {
        let Some(field) = &self.search_field else { return self.clone() };
        let mut action = self.clone();
        if let Some(body) = action.body.as_mut() {
            body.insert(field.clone(), JsonValue::string(query));
        }
        action
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteIntegrationDefinition {
    pub descriptor: IntegrationDescriptor,
    pub base_url: Url,
    pub authorization_url: Url,
    pub token_url: Url,
    pub scopes: Vec<String>,
    pub writes_enabled_by_default: bool,
    pub oauth_style: OAuthClientAuth,
    pub authorization_parameters: BTreeMap<String, String>,
    pub redirect_kind: OAuthRedirectKind,
    pub write_scopes: Vec<String>,
    pub bundled_client_keys: Option<BundledClientKeys>,
    pub device_authorization_url: Option<Url>,
    pub revocation: Option<OAuthRevocation>,
    pub authorization_scope_parameter: String,
    pub authorization_scope_separator: String,
    pub forced_token_type: Option<String>,
    pub default_headers: BTreeMap<String, String>,
    pub connection_hint: String,
    pub connection_label_paths: Vec<String>,
    pub connection_test: RemoteIntegrationQuickAction,
    pub allowed_read_path_prefixes: Vec<String>,
    pub allowed_write_path_prefixes: Vec<String>,
    pub allowed_write_operations: Vec<RemoteIntegrationWriteOperation>,
    pub quick_actions: Vec<RemoteIntegrationQuickAction>,
}

const REJECTED_QUERY_FRAGMENTS: [&str; 13] = [
    "accesstoken",
    "clientid",
    "clientsecret",
    "code",
    "cookie",
    "credential",
    "key",
    "password",
    "redirecturi",
    "refreshtoken",
    "secret",
    "state",
    "token",
];

fn url(text: &str) -> Url {
    Url::parse(text).expect("catalog URLs parse")
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn pairs(items: &[(&str, &str)]) -> BTreeMap<String, String> {
    items.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
}

impl RemoteIntegrationDefinition {
    /// The memberwise initializer's required fields; everything else takes Swift's defaults.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        descriptor: IntegrationDescriptor,
        base_url: Url,
        authorization_url: Url,
        token_url: Url,
        scopes: Vec<String>,
        writes_enabled_by_default: bool,
        oauth_style: OAuthClientAuth,
        authorization_parameters: BTreeMap<String, String>,
    ) -> Self {
        Self {
            descriptor,
            base_url,
            authorization_url,
            token_url,
            scopes,
            writes_enabled_by_default,
            oauth_style,
            authorization_parameters,
            redirect_kind: OAuthRedirectKind::CustomScheme,
            write_scopes: Vec::new(),
            bundled_client_keys: None,
            device_authorization_url: None,
            revocation: None,
            authorization_scope_parameter: "scope".into(),
            authorization_scope_separator: " ".into(),
            forced_token_type: None,
            default_headers: BTreeMap::new(),
            connection_hint: "Read data from this app.".into(),
            connection_label_paths: Vec::new(),
            connection_test: RemoteIntegrationQuickAction::new("test", "Test connection", "/"),
            allowed_read_path_prefixes: Vec::new(),
            allowed_write_path_prefixes: Vec::new(),
            allowed_write_operations: Vec::new(),
            quick_actions: Vec::new(),
        }
    }

    pub fn id(&self) -> &str {
        &self.descriptor.id
    }

    pub fn display_name(&self) -> &str {
        &self.descriptor.display_name
    }

    pub fn credential_account(&self) -> String {
        match &self.descriptor.credential_reference {
            Some(reference) => reference.account.clone(),
            None => format!("integration.{}", self.descriptor.id),
        }
    }

    pub fn requires_client_secret(&self) -> bool {
        self.oauth_style.requires_client_secret()
    }

    pub fn shows_callback_url(&self) -> bool {
        self.redirect_kind == OAuthRedirectKind::CustomScheme
    }

    pub fn redirect_instructions(&self) -> &'static str {
        match self.redirect_kind {
            OAuthRedirectKind::CustomScheme => {
                "Add this callback URL in the provider’s developer settings, then enter its credentials."
            }
            OAuthRedirectKind::Loopback => {
                "Create a desktop-app client with a loopback redirect (http://127.0.0.1, any port), then enter its credentials."
            }
            OAuthRedirectKind::DeviceFlow => {
                "Enable device flow in the provider’s developer settings, then enter the client ID. No callback URL is needed."
            }
        }
    }

    pub fn authorization_header(&self, token: &OAuthToken) -> String {
        format!("{} {}", self.forced_token_type.as_deref().unwrap_or(&token.token_type), token.access_token)
    }

    pub fn require_safe_endpoints(&self) -> Result<(), NetworkEndpointError> {
        require_safe(self.base_url.as_str())?;
        require_safe(self.authorization_url.as_str())?;
        require_safe(self.token_url.as_str())?;
        if let Some(device) = &self.device_authorization_url {
            require_safe(device.as_str())?;
        }
        if let Some(revocation) = &self.revocation {
            require_safe(revocation.url().as_str())?;
        }
        Ok(())
    }

    pub fn allows_read(&self, path: &str) -> bool {
        self.allows(path, &self.allowed_read_path_prefixes)
    }

    pub fn allows_remote_write(&self, request: &RemoteIntegrationWriteRequest) -> bool {
        request.operation().provider_id() == self.id()
            && self.allowed_write_operations.contains(&request.operation())
            && self.allows(&request.path(), &self.allowed_write_path_prefixes)
    }

    fn allows(&self, path: &str, prefixes: &[String]) -> bool {
        if self.require_safe_endpoints().is_err() {
            return false;
        }
        let Some(components) = RelativeReference::parse(path) else { return false };
        if !components.is_path_only()
            || !components.path.starts_with('/')
            || !components.has_safe_query()
            || components.path.contains("..")
            || components.path.contains('\\')
        {
            return false;
        }
        prefixes.iter().any(|prefix| components.path == *prefix || components.path.starts_with(&format!("{prefix}/")))
    }
}

/// A URL reference read the way `URLComponents(string:)` reads one: `None` for a string that is not
/// a valid RFC 3986 reference. `path` is percent-decoded, as `URLComponents.path` returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelativeReference {
    pub scheme: Option<String>,
    pub authority: Option<String>,
    pub path: String,
    pub percent_encoded_query: Option<String>,
}

impl RelativeReference {
    pub fn parse(text: &str) -> Option<Self> {
        let valid = |part: &str, extra: &[u8]| {
            let bytes = part.as_bytes();
            let mut index = 0;
            while index < bytes.len() {
                let byte = bytes[index];
                if byte == b'%' {
                    let hex = bytes.get(index + 1..index + 3)?;
                    if !hex.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    index += 3;
                    continue;
                }
                let allowed =
                    byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&byte) || extra.contains(&byte);
                if !allowed {
                    return None;
                }
                index += 1;
            }
            Some(())
        };
        let (before_fragment, fragment) = match text.split_once('#') {
            Some((before, fragment)) => (before, Some(fragment)),
            None => (text, None),
        };
        let (before_query, query) = match before_fragment.split_once('?') {
            Some((before, query)) => (before, Some(query)),
            None => (before_fragment, None),
        };
        let scheme =
            before_query.split_once(':').map(|(scheme, _)| scheme).filter(|scheme| !scheme.contains('/')).filter(
                |scheme| {
                    let mut chars = scheme.chars();
                    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
                        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
                },
            );
        let rest = match scheme {
            Some(scheme) => &before_query[scheme.len() + 1..],
            None => before_query,
        };
        let (authority, path) = match rest.strip_prefix("//") {
            Some(after) => {
                let end = after.find('/').unwrap_or(after.len());
                (Some(&after[..end]), &after[end..])
            }
            None => (None, rest),
        };
        if let Some(authority) = authority {
            valid(authority, b"[]")?;
        }
        valid(path, b"/")?;
        if let Some(query) = query {
            valid(query, b"/?")?;
        }
        if let Some(fragment) = fragment {
            valid(fragment, b"/?")?;
        }
        Some(Self {
            scheme: scheme.map(str::to_owned),
            authority: authority.map(str::to_owned),
            path: perry_brain::http::urls::percent_decode(path),
            percent_encoded_query: query.map(str::to_owned),
        })
    }

    /// No scheme, host, user, password or port.
    pub fn is_path_only(&self) -> bool {
        self.scheme.is_none() && self.authority.is_none()
    }

    fn has_safe_query(&self) -> bool {
        let Some(query) = &self.percent_encoded_query else { return true };
        if query.is_empty() {
            return true;
        }
        query.split('&').all(|item| {
            let name = item.split_once('=').map_or(item, |(name, _)| name);
            let name: String = perry_brain::http::urls::percent_decode(name)
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphabetic() || c.is_numeric())
                .collect();
            !REJECTED_QUERY_FRAGMENTS.iter().any(|fragment| name.contains(fragment))
        })
    }
}

fn descriptor(id: &str, display_name: &str) -> IntegrationDescriptor {
    IntegrationDescriptor {
        id: id.into(),
        display_name: display_name.into(),
        credential_reference: Some(CredentialReference {
            service: INTEGRATIONS_SERVICE.into(),
            account: format!("integration.{id}"),
        }),
    }
}

struct Google<'a> {
    id: &'a str,
    display_name: &'a str,
    scope: &'a str,
    bundled: bool,
    hint: &'a str,
    test: RemoteIntegrationQuickAction,
    label_paths: &'a [&'a str],
    prefix: &'a str,
    quick_actions: Vec<RemoteIntegrationQuickAction>,
}

fn google(google: Google<'_>) -> RemoteIntegrationDefinition {
    RemoteIntegrationDefinition {
        redirect_kind: OAuthRedirectKind::Loopback,
        bundled_client_keys: google.bundled.then(|| BundledClientKeys {
            client_id_key: "PerryOAuthGoogleClientID".into(),
            client_secret_key: Some("PerryOAuthGoogleClientSecret".into()),
        }),
        revocation: Some(OAuthRevocation::TokenForm {
            url: url("https://oauth2.googleapis.com/revoke"),
            sends_type_hint: false,
        }),
        connection_hint: google.hint.into(),
        connection_label_paths: strings(google.label_paths),
        connection_test: google.test,
        allowed_read_path_prefixes: vec![google.prefix.into()],
        quick_actions: google.quick_actions,
        ..RemoteIntegrationDefinition::new(
            descriptor(google.id, google.display_name),
            url("https://www.googleapis.com"),
            url("https://accounts.google.com/o/oauth2/v2/auth"),
            url("https://oauth2.googleapis.com/token"),
            vec![google.scope.into()],
            false,
            OAuthClientAuth::Pkce,
            pairs(&[("access_type", "offline"), ("prompt", "consent")]),
        )
    }
}

fn object(entries: &[(&str, JsonValue)]) -> BTreeMap<String, JsonValue> {
    entries.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect()
}

/// `RemoteIntegrationDefinition.catalog`.
pub fn catalog() -> Vec<RemoteIntegrationDefinition> {
    vec![
        RemoteIntegrationDefinition {
            bundled_client_keys: Some(BundledClientKeys {
                client_id_key: "PerryOAuthNotionClientID".into(),
                client_secret_key: Some("PerryOAuthNotionClientSecret".into()),
            }),
            revocation: Some(OAuthRevocation::BasicJson(url("https://api.notion.com/v1/oauth/revoke"))),
            default_headers: pairs(&[("Notion-Version", "2026-03-11")]),
            connection_hint: "Read your pages and databases.".into(),
            connection_label_paths: strings(&["bot.name", "workspace_name"]),
            connection_test: RemoteIntegrationQuickAction::new("test", "Test connection", "/v1/users/me"),
            allowed_read_path_prefixes: strings(&[
                "/v1/users/me",
                "/v1/search",
                "/v1/pages",
                "/v1/databases",
                "/v1/data_sources",
                "/v1/blocks",
            ]),
            allowed_write_path_prefixes: strings(&["/v1/pages", "/v1/blocks"]),
            allowed_write_operations: vec![
                RemoteIntegrationWriteOperation::NotionCreatePage,
                RemoteIntegrationWriteOperation::NotionUpdatePage,
                RemoteIntegrationWriteOperation::NotionAppendBlock,
            ],
            quick_actions: vec![RemoteIntegrationQuickAction {
                search_field: Some("query".into()),
                ..RemoteIntegrationQuickAction::post(
                    "search",
                    "Search pages",
                    "/v1/search",
                    object(&[("page_size", JsonValue::Number(10.0))]),
                )
            }],
            ..RemoteIntegrationDefinition::new(
                descriptor("notion", "Notion"),
                url("https://api.notion.com"),
                url("https://api.notion.com/v1/oauth/authorize"),
                url("https://api.notion.com/v1/oauth/token"),
                Vec::new(),
                false,
                OAuthClientAuth::BasicSecret,
                pairs(&[("owner", "user")]),
            )
        },
        RemoteIntegrationDefinition {
            write_scopes: strings(&["chat:write"]),
            bundled_client_keys: Some(BundledClientKeys {
                client_id_key: "PerryOAuthSlackClientID".into(),
                client_secret_key: None,
            }),
            revocation: Some(OAuthRevocation::BearerHeader(url("https://slack.com/api/auth.revoke"))),
            authorization_scope_parameter: "user_scope".into(),
            authorization_scope_separator: ",".into(),
            forced_token_type: Some("Bearer".into()),
            connection_hint: "Read your channels and messages.".into(),
            connection_label_paths: strings(&["team"]),
            connection_test: RemoteIntegrationQuickAction::new("test", "Test connection", "/auth.test"),
            allowed_read_path_prefixes: strings(&[
                "/auth.test",
                "/conversations.list",
                "/conversations.history",
                "/conversations.replies",
                "/users.list",
                "/team.info",
            ]),
            allowed_write_path_prefixes: strings(&["/chat.postMessage"]),
            allowed_write_operations: vec![RemoteIntegrationWriteOperation::SlackSendMessage],
            quick_actions: vec![
                RemoteIntegrationQuickAction::new(
                    "channels",
                    "List channels",
                    "/conversations.list?limit=20&exclude_archived=true",
                ),
                RemoteIntegrationQuickAction::new("team", "Read workspace", "/team.info"),
            ],
            ..RemoteIntegrationDefinition::new(
                descriptor("slack", "Slack"),
                url("https://slack.com/api"),
                url("https://slack.com/oauth/v2/authorize"),
                url("https://slack.com/api/oauth.v2.access"),
                strings(&[
                    "channels:read",
                    "channels:history",
                    "groups:read",
                    "groups:history",
                    "users:read",
                    "team:read",
                ]),
                false,
                OAuthClientAuth::Pkce,
                BTreeMap::new(),
            )
        },
        RemoteIntegrationDefinition {
            write_scopes: strings(&["write"]),
            bundled_client_keys: Some(BundledClientKeys {
                client_id_key: "PerryOAuthLinearClientID".into(),
                client_secret_key: None,
            }),
            revocation: Some(OAuthRevocation::TokenForm {
                url: url("https://api.linear.app/oauth/revoke"),
                sends_type_hint: true,
            }),
            authorization_scope_separator: ",".into(),
            connection_hint: "Read your issues and projects.".into(),
            connection_label_paths: strings(&["data.viewer.name"]),
            connection_test: RemoteIntegrationQuickAction::post(
                "test",
                "Test connection",
                "/graphql",
                object(&[("query", JsonValue::string("query { viewer { id name email } }"))]),
            ),
            allowed_read_path_prefixes: strings(&["/graphql"]),
            allowed_write_path_prefixes: strings(&["/graphql"]),
            allowed_write_operations: vec![RemoteIntegrationWriteOperation::LinearUpdateIssue],
            quick_actions: vec![RemoteIntegrationQuickAction::post(
                "issues",
                "Read recent issues",
                "/graphql",
                object(&[(
                    "query",
                    JsonValue::string(
                        "query { issues(first: 10, orderBy: updatedAt) { nodes { identifier title url state { name } } } }",
                    ),
                )]),
            )],
            ..RemoteIntegrationDefinition::new(
                descriptor("linear", "Linear"),
                url("https://api.linear.app"),
                url("https://linear.app/oauth/authorize"),
                url("https://api.linear.app/oauth/token"),
                strings(&["read"]),
                false,
                OAuthClientAuth::Pkce,
                BTreeMap::new(),
            )
        },
        RemoteIntegrationDefinition {
            redirect_kind: OAuthRedirectKind::DeviceFlow,
            bundled_client_keys: Some(BundledClientKeys {
                client_id_key: "PerryOAuthGitHubClientID".into(),
                client_secret_key: None,
            }),
            device_authorization_url: Some(url("https://github.com/login/device/code")),
            default_headers: pairs(&[
                ("Accept", "application/vnd.github+json"),
                ("X-GitHub-Api-Version", "2022-11-28"),
            ]),
            connection_hint: "Read your notifications.".into(),
            connection_label_paths: strings(&["login"]),
            connection_test: RemoteIntegrationQuickAction::new("test", "Test connection", "/user"),
            allowed_read_path_prefixes: strings(&["/user", "/notifications", "/issues"]),
            quick_actions: vec![
                RemoteIntegrationQuickAction::new("profile", "Read your profile", "/user"),
                RemoteIntegrationQuickAction::new(
                    "notifications",
                    "Read recent notifications",
                    "/notifications?per_page=10",
                ),
                RemoteIntegrationQuickAction::new(
                    "issues",
                    "Read issues assigned to you",
                    "/issues?filter=assigned&per_page=10",
                ),
            ],
            ..RemoteIntegrationDefinition::new(
                descriptor("github", "GitHub"),
                url("https://api.github.com"),
                url("https://github.com/login/oauth/authorize"),
                url("https://github.com/login/oauth/access_token"),
                strings(&["read:user", "notifications"]),
                false,
                OAuthClientAuth::Pkce,
                BTreeMap::new(),
            )
        },
        google(Google {
            id: "google-calendar",
            display_name: "Google Calendar",
            scope: "https://www.googleapis.com/auth/calendar.readonly",
            bundled: true,
            hint: "Read your events.",
            test: RemoteIntegrationQuickAction::new("test", "Test connection", "/calendar/v3/calendars/primary"),
            label_paths: &["summary"],
            prefix: "/calendar/v3",
            quick_actions: vec![RemoteIntegrationQuickAction::new(
                "events",
                "Read upcoming events",
                "/calendar/v3/calendars/primary/events?maxResults=10&singleEvents=true&orderBy=startTime&timeMin={now}",
            )],
        }),
        google(Google {
            id: "google-drive",
            display_name: "Google Drive",
            scope: "https://www.googleapis.com/auth/drive.file",
            bundled: true,
            hint: "Read files you open with Perry.",
            test: RemoteIntegrationQuickAction::new(
                "test",
                "Test connection",
                "/drive/v3/about?fields=user(displayName,emailAddress)",
            ),
            label_paths: &["user.displayName"],
            prefix: "/drive/v3",
            quick_actions: vec![RemoteIntegrationQuickAction::new(
                "files",
                "Read recent Drive files",
                "/drive/v3/files?pageSize=10&orderBy=modifiedTime%20desc&fields=files(id,name,mimeType,modifiedTime)",
            )],
        }),
        google(Google {
            id: "google-gmail",
            display_name: "Gmail",
            scope: "https://www.googleapis.com/auth/gmail.readonly",
            bundled: false,
            hint: "Read your mail. You need your own Google setup until Google reviews Perry.",
            test: RemoteIntegrationQuickAction::new("test", "Test connection", "/gmail/v1/users/me/profile"),
            label_paths: &["emailAddress"],
            prefix: "/gmail/v1",
            quick_actions: vec![RemoteIntegrationQuickAction::new(
                "messages",
                "Read recent Gmail messages",
                "/gmail/v1/users/me/messages?maxResults=10",
            )],
        }),
        RemoteIntegrationDefinition {
            redirect_kind: OAuthRedirectKind::Loopback,
            bundled_client_keys: Some(BundledClientKeys {
                client_id_key: "PerryOAuthMicrosoftClientID".into(),
                client_secret_key: None,
            }),
            connection_hint: "Read your mail, calendar and files.".into(),
            connection_label_paths: strings(&["displayName", "userPrincipalName"]),
            connection_test: RemoteIntegrationQuickAction::new("test", "Test connection", "/v1.0/me"),
            allowed_read_path_prefixes: strings(&["/v1.0/me"]),
            quick_actions: vec![
                RemoteIntegrationQuickAction::new(
                    "messages",
                    "Read recent Outlook messages",
                    "/v1.0/me/messages?$top=10&$select=subject,from,receivedDateTime",
                ),
                RemoteIntegrationQuickAction::new(
                    "events",
                    "Read upcoming events",
                    "/v1.0/me/events?$top=10&$select=subject,start,end&$orderby=start/dateTime",
                ),
                RemoteIntegrationQuickAction::new(
                    "files",
                    "Read recent OneDrive files",
                    "/v1.0/me/drive/recent?$top=10",
                ),
            ],
            ..RemoteIntegrationDefinition::new(
                descriptor("microsoft", "Microsoft 365"),
                url("https://graph.microsoft.com"),
                url("https://login.microsoftonline.com/common/oauth2/v2.0/authorize"),
                url("https://login.microsoftonline.com/common/oauth2/v2.0/token"),
                strings(&["offline_access", "User.Read", "Mail.Read", "Calendars.Read", "Files.Read"]),
                false,
                OAuthClientAuth::Pkce,
                BTreeMap::new(),
            )
        },
    ]
}

/// The catalog entry with this id.
pub fn definition(id: &str) -> Option<RemoteIntegrationDefinition> {
    catalog().into_iter().find(|definition| definition.id() == id)
}

/// `RemoteIntegrationPermissionStore`: whether Perry may write through an integration, per integration.
#[derive(Clone)]
pub struct RemoteIntegrationPermissionStore {
    defaults: Arc<dyn Defaults>,
}

impl RemoteIntegrationPermissionStore {
    pub fn new(defaults: Arc<dyn Defaults>) -> Self {
        Self { defaults }
    }

    pub fn writes_enabled(&self, definition: &RemoteIntegrationDefinition) -> bool {
        match self.defaults.object(&remote_writes_key(definition.id())) {
            Some(serde_json::Value::Bool(stored)) => stored,
            _ => definition.writes_enabled_by_default,
        }
    }

    pub fn set_writes_enabled(&self, enabled: bool, definition: &RemoteIntegrationDefinition) {
        self.defaults.set_object(&remote_writes_key(definition.id()), serde_json::Value::Bool(enabled));
    }
}
