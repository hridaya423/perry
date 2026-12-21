use std::path::{Path, PathBuf};

use super::LoginItem;
use crate::fs::{FileSystem, StdFileSystem};
use crate::service::{ServiceError, ServiceResult};

pub(crate) fn config_home() -> PathBuf {
    xdg_home("XDG_CONFIG_HOME", ".config")
}

pub(crate) fn data_home() -> PathBuf {
    xdg_home("XDG_DATA_HOME", ".local/share")
}

fn xdg_home(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(fallback))
}

pub(crate) fn exec_argument(argument: &str) -> String {
    let reserved = |c: char| c.is_whitespace() || "\"'\\><~|&;$*?#()`".contains(c);
    let quoted = if argument.is_empty() || argument.chars().any(reserved) {
        let mut quoted = String::from('"');
        for c in argument.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                quoted.push('\\');
            }
            quoted.push(c);
        }
        quoted.push('"');
        quoted
    } else {
        argument.to_owned()
    };
    quoted.replace('\\', "\\\\").replace('%', "%%")
}

pub(crate) fn exec_line(executable: &Path, field_code: Option<&str>) -> String {
    let program = exec_argument(&executable.to_string_lossy());
    match field_code {
        Some(code) => format!("{program} {code}"),
        None => program,
    }
}

pub(crate) fn entry_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if in_entry
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim());
        }
    }
    None
}

pub(crate) fn autostart_entry(exec: &str) -> String {
    format!("[Desktop Entry]\nType=Application\nName=Perry\nExec={exec}\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n")
}

pub(crate) fn autostarts(text: &str, exec: &str) -> bool {
    entry_value(text, "Exec") == Some(exec)
        && entry_value(text, "Hidden") != Some("true")
        && entry_value(text, "X-GNOME-Autostart-enabled") != Some("false")
}

pub(crate) fn write_file(path: &Path, text: &str) -> ServiceResult<()> {
    let failed = |error: std::io::Error| ServiceError::Failed(format!("{}: {error}", path.display()));
    if let Some(parent) = path.parent() {
        StdFileSystem.create_dir_all(parent).map_err(failed)?;
    }
    StdFileSystem.write_atomic(path, text.as_bytes()).map_err(failed)
}

/// An XDG autostart entry, `$XDG_CONFIG_HOME/autostart/<id>.desktop`. It counts as enabled while
/// it runs this executable and neither `Hidden` nor GNOME's switch turns it off; turning it off
/// deletes the file.
#[derive(Debug, Clone)]
pub struct SystemLoginItem {
    path: PathBuf,
    exec: String,
}

impl SystemLoginItem {
    pub fn new(id: &str, executable: &Path) -> Self {
        Self::in_config_home(&config_home(), id, executable)
    }

    pub fn in_config_home(config_home: &Path, id: &str, executable: &Path) -> Self {
        Self { path: config_home.join("autostart").join(format!("{id}.desktop")), exec: exec_line(executable, None) }
    }
}

impl LoginItem for SystemLoginItem {
    fn enabled(&self) -> bool {
        std::fs::read_to_string(&self.path).is_ok_and(|text| autostarts(&text, &self.exec))
    }

    fn set(&self, enabled: bool) -> ServiceResult<()> {
        if enabled {
            return write_file(&self.path, &autostart_entry(&self.exec));
        }
        match std::fs::remove_file(&self.path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(ServiceError::Failed(format!("{}: {error}", self.path.display())))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_arguments_are_quoted_and_escaped() {
        assert_eq!(exec_argument("/opt/perry/perry"), "/opt/perry/perry");
        assert_eq!(exec_argument("/home/a b/Perry.AppImage"), "\"/home/a b/Perry.AppImage\"");
        assert_eq!(exec_argument("/x/$HOME"), "\"/x/\\\\$HOME\"");
        assert_eq!(exec_argument("/x/100%"), "/x/100%%");
        assert_eq!(exec_argument(""), "\"\"");
        assert_eq!(exec_line(Path::new("/opt/perry/perry"), Some("%u")), "/opt/perry/perry %u");
    }

    #[test]
    fn autostart_reads_only_the_desktop_entry_group_and_its_switches() {
        let exec = "/opt/perry/perry";
        let entry = autostart_entry(exec);
        assert!(autostarts(&entry, exec));
        assert!(!autostarts(&entry, "/usr/bin/other"));
        assert!(!autostarts(&format!("{entry}Hidden=true\n"), exec));
        assert!(!autostarts(&entry.replace("X-GNOME-Autostart-enabled=true", "X-GNOME-Autostart-enabled=false"), exec));
        assert!(!autostarts("[Other]\nExec=/opt/perry/perry\n", exec));
    }

    #[test]
    fn the_login_item_is_written_read_and_removed() {
        let home = tempfile::tempdir().unwrap();
        let item = SystemLoginItem::in_config_home(home.path(), "dev.perry.test", Path::new("/opt/perry/perry"));
        assert!(!item.enabled());
        item.set(true).unwrap();
        assert!(item.enabled());
        let path = home.path().join("autostart/dev.perry.test.desktop");
        assert_eq!(entry_value(&std::fs::read_to_string(&path).unwrap(), "Exec"), Some("/opt/perry/perry"));
        let other = SystemLoginItem::in_config_home(home.path(), "dev.perry.test", Path::new("/opt/old/perry"));
        assert!(!other.enabled());
        item.set(false).unwrap();
        assert!(!path.exists());
        assert!(!item.enabled());
        item.set(false).unwrap();
    }
}
