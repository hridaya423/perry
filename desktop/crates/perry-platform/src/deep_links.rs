//! The `perry:` URL scheme, in place of `CFBundleURLTypes`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::service::{Events, ServiceError, ServiceResult};
use crate::session_monitor::Subscribers;

pub trait DeepLinks: Send + Sync {
    fn register(&self, scheme: &str) -> ServiceResult<()>;
    fn incoming(&self) -> Events<String>;
}

/// The scheme in `App/Info.plist` (`CFBundleURLSchemes`).
pub const PERRY_SCHEME: &str = "dev.perry.perry";

/// RFC 3986 scheme syntax: a letter, then letters, digits, `+`, `-` or `.`; at most 64 bytes.
pub fn valid_scheme(scheme: &str) -> bool {
    let mut characters = scheme.chars();
    scheme.len() <= 64
        && characters.next().is_some_and(|first| first.is_ascii_alphabetic())
        && characters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The arguments that are URLs of one of `schemes`, compared without case, in order.
pub fn links_in(arguments: &[String], schemes: &[String]) -> Vec<String> {
    arguments
        .iter()
        .filter(|argument| {
            argument.split_once(':').is_some_and(|(scheme, _)| schemes.iter().any(|known| known.eq_ignore_ascii_case(scheme)))
        })
        .cloned()
        .collect()
}

/// Registers schemes for the current user and hands on the links the system launches Perry
/// with. Windows: `HKCU\Software\Classes\<scheme>` with `URL Protocol` and an open command that
/// passes the URL as one argument. Linux: `$XDG_DATA_HOME/applications/<id>.desktop` with an
/// `x-scheme-handler/<scheme>` MIME type and `%u`, set as the default handler in
/// `$XDG_CONFIG_HOME/mimeapps.list`. The URL reaches a new Perry process as an argument; the app
/// passes its own arguments, and each batch `SingleInstance` forwards, to `deliver`.
#[derive(Debug)]
pub struct SystemDeepLinks {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    id: String,
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    executable: PathBuf,
    #[cfg(target_os = "linux")]
    homes: (PathBuf, PathBuf),
    schemes: Mutex<Vec<String>>,
    subscribers: Subscribers<String>,
}

impl SystemDeepLinks {
    pub fn new(id: &str, executable: &Path) -> Self {
        Self {
            id: id.to_owned(),
            executable: executable.to_owned(),
            #[cfg(target_os = "linux")]
            homes: (crate::login_item::linux::data_home(), crate::login_item::linux::config_home()),
            schemes: Mutex::new(Vec::new()),
            subscribers: Subscribers::default(),
        }
    }

    #[cfg(target_os = "linux")]
    pub fn with_homes(id: &str, executable: &Path, data_home: &Path, config_home: &Path) -> Self {
        Self { homes: (data_home.to_owned(), config_home.to_owned()), ..Self::new(id, executable) }
    }

    /// Sends every link among `arguments` to the subscribers.
    pub fn deliver(&self, arguments: &[String]) {
        let schemes = self.schemes.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
        for link in links_in(arguments, &schemes) {
            self.subscribers.send(link);
        }
    }

    /// Removes this app's registration of `scheme`.
    pub fn unregister(&self, scheme: &str) -> ServiceResult<()> {
        check(scheme)?;
        let mut schemes = self.schemes.lock().unwrap_or_else(|poison| poison.into_inner());
        schemes.retain(|known| !known.eq_ignore_ascii_case(scheme));
        imp::unregister(self, scheme, &schemes)
    }
}

fn check(scheme: &str) -> ServiceResult<()> {
    if valid_scheme(scheme) { Ok(()) } else { Err(ServiceError::Denied(format!("{scheme:?} is not a URL scheme"))) }
}

impl DeepLinks for SystemDeepLinks {
    fn register(&self, scheme: &str) -> ServiceResult<()> {
        check(scheme)?;
        let mut schemes = self.schemes.lock().unwrap_or_else(|poison| poison.into_inner());
        if !schemes.iter().any(|known| known.eq_ignore_ascii_case(scheme)) {
            schemes.push(scheme.to_owned());
        }
        imp::register(self, scheme, &schemes)
    }

    fn incoming(&self) -> Events<String> {
        self.subscribers.subscribe()
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::login_item::windows::{delete_tree, quoted, set_string};

    fn key(scheme: &str) -> String {
        format!(r"Software\Classes\{scheme}")
    }

    pub fn register(links: &SystemDeepLinks, scheme: &str, _schemes: &[String]) -> ServiceResult<()> {
        let key = key(scheme);
        set_string(&key, "", "URL:Perry")?;
        set_string(&key, "URL Protocol", "")?;
        set_string(&format!(r"{key}\shell\open\command"), "", &format!("{} \"%1\"", quoted(&links.executable)))?;
        Ok(())
    }

    pub fn unregister(_links: &SystemDeepLinks, scheme: &str, _schemes: &[String]) -> ServiceResult<()> {
        delete_tree(&key(scheme))
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use crate::login_item::linux::{exec_line, write_file};

    pub(crate) fn application_entry(exec: &str, schemes: &[String]) -> String {
        let types: String = schemes.iter().map(|scheme| format!("x-scheme-handler/{scheme};")).collect();
        format!("[Desktop Entry]\nType=Application\nName=Perry\nExec={exec}\nNoDisplay=true\nMimeType={types}\n")
    }

    /// `mimeapps.list` with `mime=desktop` set in `[Default Applications]`, or removed when
    /// `desktop` is `None`; every other line kept.
    pub(crate) fn with_default(text: &str, mime: &str, desktop: Option<&str>) -> String {
        let mut lines: Vec<String> = Vec::new();
        let mut in_defaults = false;
        let mut found = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                if in_defaults && !found && let Some(desktop) = desktop {
                    lines.push(format!("{mime}={desktop}"));
                    found = true;
                }
                in_defaults = trimmed == "[Default Applications]";
            } else if in_defaults && trimmed.split_once('=').is_some_and(|(key, _)| key.trim() == mime) {
                found = true;
                if let Some(desktop) = desktop {
                    lines.push(format!("{mime}={desktop}"));
                }
                continue;
            }
            lines.push(line.to_owned());
        }
        if !found && let Some(desktop) = desktop {
            if !in_defaults {
                lines.push("[Default Applications]".to_owned());
            }
            lines.push(format!("{mime}={desktop}"));
        }
        let mut text = lines.join("\n");
        text.push('\n');
        text
    }

    fn files(links: &SystemDeepLinks) -> (PathBuf, PathBuf) {
        (
            links.homes.0.join("applications").join(format!("{}.desktop", links.id)),
            links.homes.1.join("mimeapps.list"),
        )
    }

    fn update(links: &SystemDeepLinks, scheme: &str, schemes: &[String], desktop: Option<&str>) -> ServiceResult<()> {
        let (application, mimeapps) = files(links);
        if schemes.is_empty() {
            let _ = std::fs::remove_file(&application);
        } else {
            write_changed(&application, &application_entry(&exec_line(&links.executable, Some("%u")), schemes))?;
        }
        let existing = std::fs::read_to_string(&mimeapps).unwrap_or_default();
        write_changed(&mimeapps, &with_default(&existing, &format!("x-scheme-handler/{scheme}"), desktop))
    }

    fn write_changed(path: &std::path::Path, text: &str) -> ServiceResult<()> {
        if std::fs::read_to_string(path).is_ok_and(|current| current == text) {
            return Ok(());
        }
        write_file(path, text)
    }

    pub fn register(links: &SystemDeepLinks, scheme: &str, schemes: &[String]) -> ServiceResult<()> {
        let desktop = format!("{}.desktop", links.id);
        update(links, scheme, schemes, Some(&desktop))
    }

    pub fn unregister(links: &SystemDeepLinks, scheme: &str, schemes: &[String]) -> ServiceResult<()> {
        update(links, scheme, schemes, None)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn mimeapps_defaults_are_set_replaced_and_removed_keeping_other_lines() {
            let mime = "x-scheme-handler/dev.perry.perry";
            assert_eq!(
                with_default("", mime, Some("dev.perry.perry.desktop")),
                "[Default Applications]\nx-scheme-handler/dev.perry.perry=dev.perry.perry.desktop\n"
            );
            let existing = "[Added Associations]\ntext/plain=gedit.desktop\n[Default Applications]\nx-scheme-handler/dev.perry.perry=old.desktop\ntext/html=firefox.desktop\n";
            let replaced = with_default(existing, mime, Some("dev.perry.perry.desktop"));
            assert_eq!(
                replaced,
                "[Added Associations]\ntext/plain=gedit.desktop\n[Default Applications]\nx-scheme-handler/dev.perry.perry=dev.perry.perry.desktop\ntext/html=firefox.desktop\n"
            );
            assert_eq!(
                with_default(&replaced, mime, None),
                "[Added Associations]\ntext/plain=gedit.desktop\n[Default Applications]\ntext/html=firefox.desktop\n"
            );
            let before_another_group = "[Default Applications]\ntext/html=firefox.desktop\n[Removed Associations]\n";
            assert_eq!(
                with_default(before_another_group, mime, Some("p.desktop")),
                "[Default Applications]\ntext/html=firefox.desktop\nx-scheme-handler/dev.perry.perry=p.desktop\n[Removed Associations]\n"
            );
        }

        #[test]
        fn registering_writes_the_handler_and_default_and_unregistering_removes_them() {
            let home = tempfile::tempdir().unwrap();
            let (data, config) = (home.path().join("data"), home.path().join("config"));
            let links = SystemDeepLinks::with_homes("dev.perry.test", Path::new("/opt/perry/perry"), &data, &config);
            links.register(PERRY_SCHEME).unwrap();
            let entry = std::fs::read_to_string(data.join("applications/dev.perry.test.desktop")).unwrap();
            assert!(entry.contains("Exec=/opt/perry/perry %u\n"), "{entry}");
            assert!(entry.contains("MimeType=x-scheme-handler/dev.perry.perry;\n"), "{entry}");
            let defaults = std::fs::read_to_string(config.join("mimeapps.list")).unwrap();
            assert!(defaults.contains("x-scheme-handler/dev.perry.perry=dev.perry.test.desktop"), "{defaults}");
            links.unregister(PERRY_SCHEME).unwrap();
            assert!(!data.join("applications/dev.perry.test.desktop").exists());
            assert!(!std::fs::read_to_string(config.join("mimeapps.list")).unwrap().contains("dev.perry.perry"));
        }

        #[test]
        fn registering_again_unchanged_leaves_both_files_untouched() {
            use std::os::unix::fs::MetadataExt;
            let home = tempfile::tempdir().unwrap();
            let (data, config) = (home.path().join("data"), home.path().join("config"));
            let links = SystemDeepLinks::with_homes("dev.perry.test", Path::new("/opt/perry/perry"), &data, &config);
            let files = [data.join("applications/dev.perry.test.desktop"), config.join("mimeapps.list")];
            let inodes = || files.iter().map(|file| std::fs::metadata(file).unwrap().ino()).collect::<Vec<_>>();
            links.register(PERRY_SCHEME).unwrap();
            let first = inodes();
            links.register(PERRY_SCHEME).unwrap();
            assert_eq!(inodes(), first);
            let moved = SystemDeepLinks::with_homes("dev.perry.test", Path::new("/usr/bin/perry"), &data, &config);
            moved.register(PERRY_SCHEME).unwrap();
            assert_ne!(inodes()[0], first[0]);
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;

    pub fn register(_links: &SystemDeepLinks, _scheme: &str, _schemes: &[String]) -> ServiceResult<()> {
        Err(ServiceError::NotAvailable("URL schemes are registered by the app bundle on this system".into()))
    }

    pub fn unregister(links: &SystemDeepLinks, scheme: &str, schemes: &[String]) -> ServiceResult<()> {
        register(links, scheme, schemes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rfc_3986_schemes_are_accepted() {
        for scheme in ["dev.perry.perry", "perry", "a+b-c.d", "x1"] {
            assert!(valid_scheme(scheme), "{scheme}");
        }
        for scheme in ["", "1perry", "per ry", r"..\..\Run", "perry/open", "perry:", "pérry", &"a".repeat(65)] {
            assert!(!valid_scheme(scheme), "{scheme}");
        }
        let links = SystemDeepLinks::new("dev.perry.test", Path::new("/opt/perry/perry"));
        assert!(matches!(links.register(r"Software\Microsoft"), Err(ServiceError::Denied(_))));
    }

    #[test]
    fn only_links_of_registered_schemes_are_delivered() {
        let arguments: Vec<String> = ["--flag", "DEV.PERRY.PERRY://oauth?code=1", "https://evil.example", "dev.perry.perryx:y", "file:///etc/passwd"]
            .map(Into::into)
            .to_vec();
        assert_eq!(links_in(&arguments, &[PERRY_SCHEME.to_owned()]), ["DEV.PERRY.PERRY://oauth?code=1"]);
        assert!(links_in(&arguments, &[]).is_empty());

        let links = SystemDeepLinks::new("dev.perry.test", Path::new("/opt/perry/perry"));
        let mut incoming = links.incoming();
        links.deliver(&arguments);
        assert!(incoming.try_recv().is_err());
        links.schemes.lock().unwrap().push(PERRY_SCHEME.to_owned());
        links.deliver(&arguments);
        assert_eq!(incoming.try_recv().unwrap(), "DEV.PERRY.PERRY://oauth?code=1");
        assert!(incoming.try_recv().is_err());
    }
}
