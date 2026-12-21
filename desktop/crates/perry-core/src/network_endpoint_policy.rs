use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkEndpointError {
    MissingScheme,
    MissingHost,
    InsecureRemoteEndpoint,
    UnsupportedScheme(String),
}

impl fmt::Display for NetworkEndpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingScheme => f.write_str("network endpoint is missing a scheme"),
            Self::MissingHost => f.write_str("network endpoint is missing a host"),
            Self::InsecureRemoteEndpoint => f.write_str("plaintext network endpoints are allowed only on loopback"),
            Self::UnsupportedScheme(scheme) => write!(f, "unsupported network endpoint scheme: {scheme}"),
        }
    }
}

impl std::error::Error for NetworkEndpointError {}

/// The scheme and host of a URL string, as RFC 3986 and Foundation's `URL.scheme` and `URL.host` read them.
pub fn scheme_and_host(url: &str) -> (Option<&str>, Option<&str>) {
    let (scheme, host) = parts(url);
    (scheme, host.map(|(host, _)| host))
}

fn parts(url: &str) -> (Option<&str>, Option<(&str, bool)>) {
    let scheme = url.split_once(':').map(|(scheme, _)| scheme).filter(|scheme| {
        let mut chars = scheme.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    let rest = match scheme {
        Some(scheme) => &url[scheme.len() + 1..],
        None => url,
    };
    let Some(authority) = rest.strip_prefix("//") else {
        return (scheme, None);
    };
    let authority = &authority[..authority.find(['/', '?', '#']).unwrap_or(authority.len())];
    let host_and_port = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match host_and_port.strip_prefix('[') {
        Some(bracketed) => bracketed.split_once(']').map(|(host, _)| (host, true)),
        None => Some((host_and_port.split(':').next().unwrap_or_default(), false)),
    };
    (scheme, host.filter(|(host, _)| !host.is_empty()))
}

/// The host as Foundation's `URL.host` returns it: percent-decoded, except inside brackets.
/// `None` for a malformed escape or bytes that are not UTF-8, which Foundation refuses to parse.
fn decoded_host(host: &str, bracketed: bool) -> Option<String> {
    if bracketed {
        return Some(host.to_owned());
    }
    let bytes = host.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes.get(index + 1..index + 3).filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))?;
            decoded.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok().filter(|host| !host.is_empty())
}

/// Allows encrypted endpoints anywhere and plaintext ones only on loopback.
pub fn require_safe(url: &str) -> Result<(), NetworkEndpointError> {
    let (scheme, host) = parts(url);
    let scheme = scheme.map(str::to_lowercase).ok_or(NetworkEndpointError::MissingScheme)?;
    let host = host
        .and_then(|(host, bracketed)| decoded_host(host, bracketed))
        .map(|host| host.to_lowercase())
        .ok_or(NetworkEndpointError::MissingHost)?;
    match scheme.as_str() {
        "https" | "wss" => Ok(()),
        "http" | "ws" if is_loopback(&host) => Ok(()),
        "http" | "ws" => Err(NetworkEndpointError::InsecureRemoteEndpoint),
        _ => Err(NetworkEndpointError::UnsupportedScheme(scheme)),
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host.parse::<Ipv4Addr>().is_ok_and(|address| address.is_loopback())
        || host.parse::<Ipv6Addr>().is_ok_and(|address| address.is_loopback())
}
