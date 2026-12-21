//! OAuth 2 pieces shared by integrations and MCP sign-in.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use rand::RngCore;
use sha2::{Digest, Sha256};
use url::Url;

use crate::http::HttpRequest;
use crate::json_value::{JsonLookup, JsonValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthClientAuth {
    BasicSecret,
    FormSecret,
    Pkce,
}

impl OAuthClientAuth {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::BasicSecret => "basicSecret",
            Self::FormSecret => "formSecret",
            Self::Pkce => "pkce",
        }
    }

    pub fn requires_client_secret(self) -> bool {
        matches!(self, Self::BasicSecret | Self::FormSecret)
    }
}

pub mod pkce {
    use super::*;

    fn base64_url(data: &[u8]) -> String {
        crate::providers::base64(data).replace('+', "-").replace('/', "_").replace('=', "")
    }

    pub fn random_token(byte_count: usize) -> String {
        let mut bytes = vec![0u8; byte_count];
        rand::rng().fill_bytes(&mut bytes);
        base64_url(&bytes)
    }

    pub fn challenge(verifier: &str) -> String {
        base64_url(&Sha256::digest(verifier.as_bytes()))
    }
}

/// `OAuthForm.encode`: `application/x-www-form-urlencoded` with only RFC 3986 unreserved bytes left bare.
pub fn form_encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", percent_encode(name), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct OAuthGrant {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: Option<String>,
    pub expires_at: Option<perry_core::Date>,
    pub scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthGrantError {
    Provider(String),
    Invalid,
}

impl OAuthGrant {
    pub fn scopes(&self) -> BTreeSet<String> {
        self.scope
            .as_deref()
            .unwrap_or("")
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn parse(data: &[u8], now: perry_core::Date) -> Result<OAuthGrant, OAuthGrantError> {
        let Ok(JsonValue::Object(mut object)) = JsonValue::parse(data) else { return Err(OAuthGrantError::Invalid) };
        if let (Some(error), Some(description)) =
            (object.get("error").str().map(str::to_owned), object.get("error_description").str().map(str::to_owned))
        {
            return Err(OAuthGrantError::Provider(format!("{error}: {description}")));
        }
        if !object.contains_key("access_token")
            && let Some(user) = object.get("authed_user").obj().cloned()
        {
            object = user;
        }
        let Some(access_token) = object.get("access_token").str().filter(|token| !token.is_empty()).map(str::to_owned)
        else {
            return Err(OAuthGrantError::Invalid);
        };
        let scope = match object.get("scope") {
            Some(JsonValue::String(text)) => Some(text.clone()),
            Some(JsonValue::Array(items)) if items.iter().all(|item| item.as_str().is_some()) => {
                Some(items.iter().filter_map(JsonValue::as_str).collect::<Vec<_>>().join(" "))
            }
            _ => None,
        };
        let expires_in = match object.get("expires_in") {
            Some(JsonValue::Number(number)) => Some(*number),
            Some(JsonValue::Bool(flag)) => Some(if *flag { 1.0 } else { 0.0 }),
            _ => None,
        };
        Ok(OAuthGrant {
            access_token,
            refresh_token: object.get("refresh_token").str().map(str::to_owned),
            token_type: object.get("token_type").str().map(str::to_owned),
            expires_at: expires_in.map(|seconds| now.adding(seconds)),
            scope,
        })
    }
}

/// `OAuthTokenRequest.make`.
pub fn token_request(
    endpoint: &Url,
    auth: OAuthClientAuth,
    client_id: &str,
    client_secret: Option<&str>,
    fields: &[(&str, &str)],
) -> HttpRequest {
    let mut request = HttpRequest::new(endpoint.clone());
    request.method = "POST".into();
    request.set_header("Accept", "application/json");
    request.timeout = Duration::from_secs(20);
    let secret = client_secret.filter(|secret| !secret.is_empty());
    match auth {
        OAuthClientAuth::BasicSecret => {
            let credentials = crate::providers::base64(format!("{client_id}:{}", secret.unwrap_or("")).as_bytes());
            request.set_header("Authorization", format!("Basic {credentials}"));
            request.set_header("Content-Type", "application/json");
            let object: BTreeMap<String, JsonValue> =
                fields.iter().map(|(key, value)| ((*key).to_owned(), JsonValue::string(*value))).collect();
            request.body = Some(JsonValue::Object(object).data());
        }
        OAuthClientAuth::FormSecret | OAuthClientAuth::Pkce => {
            let mut all: Vec<(&str, &str)> = fields.to_vec();
            all.push(("client_id", client_id));
            if let Some(secret) = secret {
                all.push(("client_secret", secret));
            }
            request.set_header("Content-Type", "application/x-www-form-urlencoded");
            request.body = Some(form_encode(&all).into_bytes());
        }
    }
    request
}
