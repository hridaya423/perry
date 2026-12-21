//! File URLs as Foundation's `URL` writes and reads them in plans.
//!
//! Plans carry workspaces and executables as `URL`s, which `JSONEncoder` writes as their
//! `absoluteString`. The approval digest hashes those bytes, so a path must become exactly
//! the string Foundation produces. On Windows a path such as `C:\work` becomes
//! `file:///C:/work`, the form swift-corelibs-foundation uses.

use std::fmt;
use std::path::{Component, Path, PathBuf, Prefix};

use crate::workspace_path::PathStyle;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileUrl {
    absolute: String,
}

fn allowed_in_path(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!$&'()*+,-.:;=@_~/".contains(&byte)
}

fn allowed_in_url(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!$&'()*+,-.:;=@_~/?#[]%".contains(&byte)
}

fn encode(text: &str, allowed: impl Fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if allowed(byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}

fn encode_invalid(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let escape = byte == b'%'
            && bytes.get(index + 1).copied().and_then(hex).is_some()
            && bytes.get(index + 2).copied().and_then(hex).is_some();
        if escape || (byte != b'%' && allowed_in_url(byte)) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
        index += 1;
    }
    out
}

fn decode_keeping_slash_escapes(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) =
                (bytes.get(index + 1).copied().and_then(hex), bytes.get(index + 2).copied().and_then(hex))
        {
            let decoded = high * 16 + low;
            if decoded == b'/' {
                out.extend_from_slice(&bytes[index..index + 3]);
            } else {
                out.push(decoded);
            }
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Parts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: &'a str,
}

fn split(absolute: &str) -> Parts<'_> {
    let scheme_end = absolute.find(':').filter(|&end| {
        let scheme = &absolute[..end];
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
    });
    let (scheme, rest) = match scheme_end {
        Some(end) => (Some(&absolute[..end]), &absolute[end + 1..]),
        None => (None, absolute),
    };
    let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find('/').unwrap_or(after.len());
            Parts { scheme, authority: Some(&after[..end]), path: &after[end..] }
        }
        None => Parts { scheme, authority: None, path: rest },
    }
}

impl FileUrl {
    /// `URL(fileURLWithPath:isDirectory:)` for an absolute path in `/`-separated form.
    ///
    /// Foundation on macOS also decomposes the path to NFD, the file-system representation of
    /// HFS+ and APFS. ext4 and NTFS store names byte for byte, so this keeps them unchanged.
    pub fn from_path(path: &str, is_directory: bool) -> Self {
        let mut path = path.to_owned();
        if path.len() > 1 && path.ends_with('/') && !is_directory {
            path.pop();
        }
        if is_directory && !path.ends_with('/') {
            path.push('/');
        }
        Self { absolute: format!("file://{}", encode(&path, allowed_in_path)) }
    }

    /// A native path as a file URL: `/home/a` stays as it is, `C:\work` becomes `/C:/work`,
    /// and `\\server\share\x` becomes `file://server/share/x`.
    pub fn from_native(path: &Path, is_directory: bool) -> Self {
        let text = perry_platform::identity::strip_verbatim(path).to_string_lossy().into_owned();
        if cfg!(windows) {
            let mut components = Path::new(&text).components();
            if let Some(Component::Prefix(prefix)) = components.next() {
                let rest: Vec<String> = components
                    .filter_map(|component| match component {
                        Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                        _ => None,
                    })
                    .collect();
                let tail = rest.join("/");
                match prefix.kind() {
                    Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                        return Self::from_path(&format!("/{}:/{tail}", letter as char), is_directory);
                    }
                    Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                        let path = Self::from_path(&format!("/{}/{tail}", share.to_string_lossy()), is_directory);
                        let server = encode(&server.to_string_lossy(), allowed_in_path);
                        return Self { absolute: path.absolute.replacen("file://", &format!("file://{server}"), 1) };
                    }
                    _ => {}
                }
            }
        }
        Self::from_path(&text.replace('\\', "/"), is_directory)
    }

    /// `URL(string:)`, which on macOS 14 and later percent-encodes characters a URL may not hold.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        Some(Self { absolute: encode_invalid(text) })
    }

    pub fn absolute_string(&self) -> &str {
        &self.absolute
    }

    pub fn scheme(&self) -> Option<&str> {
        split(&self.absolute).scheme
    }

    pub fn is_file_url(&self) -> bool {
        self.scheme().is_some_and(|scheme| scheme.eq_ignore_ascii_case("file"))
    }

    /// `URL.host`: nil for an empty authority.
    pub fn host(&self) -> Option<String> {
        let authority = split(&self.absolute).authority?;
        let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        let host = match host.rsplit_once(':') {
            Some((name, port)) if !host.ends_with(']') && port.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => host,
        };
        (!host.is_empty()).then(|| decode_keeping_slash_escapes(host))
    }

    /// `URL.path`: percent-decoded except `%2F`, without a trailing slash except for `/`.
    pub fn path(&self) -> String {
        let mut path = decode_keeping_slash_escapes(split(&self.absolute).path);
        while path.len() > 1 && path.ends_with('/') {
            path.pop();
        }
        path
    }

    /// `standardizedFileURL.path`: `.` and `..` resolved without touching the disk.
    pub fn standardized_path(&self) -> String {
        standardize_posix(&self.path())
    }

    /// `appendingPathComponent(_:isDirectory:)`.
    pub fn appending(&self, component: &str, is_directory: bool) -> Self {
        let split_at = self.absolute.find(['?', '#']).unwrap_or(self.absolute.len());
        let (head, tail) = self.absolute.split_at(split_at);
        let mut head = head.to_owned();
        if !head.ends_with('/') {
            head.push('/');
        }
        head.push_str(&encode(component.trim_end_matches('/'), allowed_in_path));
        if is_directory {
            head.push('/');
        }
        Self { absolute: format!("{head}{tail}") }
    }

    /// The standardized path in the native form of `style`, when it names a local absolute path.
    pub fn to_native(&self, style: PathStyle) -> Option<PathBuf> {
        if !self.is_file_url() || self.host().is_some_and(|host| host != "localhost") {
            return None;
        }
        let path = self.standardized_path();
        if path.contains('\0') || !path.starts_with('/') {
            return None;
        }
        match style {
            PathStyle::Posix => Some(PathBuf::from(path)),
            PathStyle::Windows => {
                let bytes = path.as_bytes();
                let drive = bytes.len() >= 3
                    && bytes[1].is_ascii_alphabetic()
                    && bytes[2] == b':'
                    && (bytes.len() == 3 || bytes[3] == b'/');
                if !drive || path.contains('\\') {
                    return None;
                }
                let native = path[1..].replace('/', "\\");
                Some(PathBuf::from(if native.len() == 2 { format!("{native}\\") } else { native }))
            }
        }
    }
}

/// `NSString.standardizingPath` for an absolute `/`-separated path.
pub fn standardize_posix(path: &str) -> String {
    if !path.starts_with('/') {
        return path.to_owned();
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

impl fmt::Display for FileUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.absolute)
    }
}
