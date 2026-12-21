use std::env;
use std::path::PathBuf;
use std::process::Command;

use super::reserved::{
    GNOME_CUSTOM_SCHEMA, GNOME_SCHEMAS, gvariant_strings, parse_gsettings_list, parse_gtk_accelerator,
    parse_kglobalshortcutsrc,
};
use super::{SymbolicHotkey, SystemHotkeys};
use crate::permissions::Desktop;

fn gsettings(arguments: &[&str]) -> Option<String> {
    let output = Command::new("gsettings").args(arguments).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn gnome_reserved() -> Vec<SymbolicHotkey> {
    let mut reserved: Vec<SymbolicHotkey> = GNOME_SCHEMAS
        .iter()
        .filter_map(|schema| gsettings(&["list-recursively", schema]))
        .flat_map(|output| parse_gsettings_list(&output))
        .collect();
    let paths = gsettings(&["get", "org.gnome.settings-daemon.plugins.media-keys", "custom-keybindings"])
        .map(|value| gvariant_strings(&value))
        .unwrap_or_default();
    for path in paths {
        let schema = format!("{GNOME_CUSTOM_SCHEMA}:{path}");
        if let Some(binding) = gsettings(&["get", &schema, "binding"]) {
            reserved
                .extend(gvariant_strings(&binding).iter().filter_map(|accelerator| parse_gtk_accelerator(accelerator)));
        }
    }
    reserved
}

fn kde_reserved() -> Vec<SymbolicHotkey> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    config
        .and_then(|config| std::fs::read_to_string(config.join("kglobalshortcutsrc")).ok())
        .map(|text| parse_kglobalshortcutsrc(&text))
        .unwrap_or_default()
}

/// The global shortcuts the desktop has configured: GNOME's from GSettings
/// (through the `gsettings` tool, which reads the user's dconf database and
/// the schema defaults), KDE's from `kglobalshortcutsrc`. On another or an
/// unknown desktop both sources are read, and whichever exists answers.
/// Read afresh on each call.
#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxSystemHotkeys;

impl SystemHotkeys for LinuxSystemHotkeys {
    fn reserved(&self) -> Vec<SymbolicHotkey> {
        let desktop = Desktop::detect(
            env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            env::var("DESKTOP_SESSION").ok().as_deref(),
        );
        match desktop {
            Desktop::Gnome => gnome_reserved(),
            Desktop::Kde => kde_reserved(),
            Desktop::Other | Desktop::Unknown => {
                let mut reserved = gnome_reserved();
                reserved.extend(kde_reserved());
                reserved
            }
        }
    }
}
