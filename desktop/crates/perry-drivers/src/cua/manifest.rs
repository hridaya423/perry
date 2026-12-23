//! `CuaCapabilityManifest`: the tools and apps the embedded `cua-driver` may use, written as the
//! YAML file its bounded permission mode reads.
//!
//! An app is named the way cua-driver 0.46.1 matches it (`session_manifest.rs`): a bundle ID on
//! macOS; on Windows an absolute executable path (compared case-insensitively with the path of
//! the running process) or, for a running app Perry only knows by name, that name; on Linux the
//! desktop file ID plus, where `Exec=` resolves, the absolute executable path, and, when that
//! path is a script, the ELF program beside it that the script `exec`s. Each identity is its
//! own entry, because cua-driver refuses an entry that declares both, and each identity is written
//! once, because cua-driver refuses the whole manifest when two entries repeat one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use perry_core::protected_apps::normalized_app_id;
use perry_core::trust_guard::{TrustGuard, WindowContext};
use perry_platform::workspace::Workspace;

pub const TOOL_ALLOW_LIST: [&str; 15] = [
    "check_permissions",
    "start_session",
    "end_session",
    "list_windows",
    "get_window_state",
    "click",
    "right_click",
    "double_click",
    "scroll",
    "type_text",
    "press_key",
    "hotkey",
    "drag",
    "set_value",
    "run_steps",
];

/// One app the manifest may list.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CapabilityApp {
    pub bundle_id: String,
    pub executables: Vec<String>,
}

impl CapabilityApp {
    pub fn named(bundle_id: impl Into<String>) -> Self {
        Self { bundle_id: bundle_id.into(), executables: Vec::new() }
    }

    fn identifiers(&self) -> impl Iterator<Item = &str> {
        let file_names = self.executables.iter().filter_map(|path| Path::new(path).file_name()?.to_str());
        std::iter::once(self.bundle_id.as_str()).chain(file_names)
    }
}

/// `materialize`: writes `capabilities.yaml` into `directory` and returns its path, or `None`
/// when no app is left to allow or the file cannot be written. Perry itself and every blocked
/// app are left out.
pub fn materialize(
    directory: &Path,
    host_bundle_id: &str,
    blocked_bundle_ids: &[String],
    application_directories: &[PathBuf],
    extra_apps: &[CapabilityApp],
) -> Option<PathBuf> {
    let guard = TrustGuard::new(blocked_bundle_ids, Vec::<String>::new());
    let host = normalized_app_id(host_bundle_id);
    let mut apps: BTreeMap<String, CapabilityApp> = BTreeMap::new();
    for app in extra_apps.iter().cloned().chain(scanned_apps(application_directories)) {
        apps.entry(app.bundle_id.clone()).or_insert(app);
    }
    let allowed: Vec<CapabilityApp> = apps
        .into_values()
        .filter(|app| {
            app.identifiers().all(|identifier| {
                normalized_app_id(identifier) != host
                    && !guard.is_window_blocked(Some(&WindowContext::new(identifier, "")))
            })
        })
        .collect();
    if allowed.is_empty() {
        return None;
    }
    let mut yaml = String::from("version: 3\nexpires_after: 8h\nidle_timeout: 30m\n\nallow:\n  tools:\n");
    for tool in TOOL_ALLOW_LIST {
        yaml.push_str(&format!("    - {tool}\n"));
    }
    yaml.push_str("\nresources:\n  desktop:\n    display: true\n\n  apps:\n");
    let mut written = std::collections::BTreeSet::new();
    for app in &allowed {
        let identities = std::iter::once(("bundle_id", &app.bundle_id))
            .chain(app.executables.iter().map(|path| ("executable", path)));
        for (key, value) in identities.filter(|identity| written.insert(*identity)) {
            yaml.push_str(&format!(
                "    - {key}: {}\n      launch: true\n      windows: all\n      terminate: deny\n",
                escaped(value)
            ));
        }
    }
    std::fs::create_dir_all(directory).ok()?;
    let url = directory.join("capabilities.yaml");
    let temporary = directory.join(format!(".capabilities.yaml.{}", uuid::Uuid::new_v4()));
    if std::fs::write(&temporary, yaml).and_then(|()| std::fs::rename(&temporary, &url)).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return None;
    }
    Some(url)
}

/// The folders apps are installed in on this system.
pub fn application_directories() -> Vec<PathBuf> {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    if cfg!(windows) {
        let mut directories: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(env).collect();
        directories.extend(env("LOCALAPPDATA").map(|local| local.join("Programs")));
        directories
    } else if cfg!(target_os = "macos") {
        let mut directories = vec![PathBuf::from("/Applications"), PathBuf::from("/System/Applications")];
        directories.extend(env("HOME").map(|home| home.join("Applications")));
        directories
    } else {
        let mut directories: Vec<PathBuf> = [
            "/usr/share/applications",
            "/usr/local/share/applications",
            "/var/lib/flatpak/exports/share/applications",
            "/var/lib/snapd/desktop/applications",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect();
        let data_home = env("XDG_DATA_HOME").or_else(|| env("HOME").map(|home| home.join(".local/share")));
        if let Some(data_home) = data_home {
            directories.push(data_home.join("applications"));
            directories.push(data_home.join("flatpak/exports/share/applications"));
        }
        directories
    }
}

/// The apps running now, by the identifier `Workspace` gives them.
pub fn running_apps(workspace: &dyn Workspace) -> Vec<CapabilityApp> {
    workspace.running_apps().into_iter().map(|app| CapabilityApp::named(app.id)).collect()
}

fn scanned_apps(application_directories: &[PathBuf]) -> Vec<CapabilityApp> {
    let mut apps = Vec::new();
    for directory in application_directories {
        for (entry, prefix) in app_entries(directory) {
            apps.extend(app_at(&entry, &prefix));
        }
    }
    apps
}

/// App files in `directory` and in its direct subfolders, with the subfolder name a Linux desktop
/// file ID carries as its prefix.
fn app_entries(directory: &Path) -> Vec<(PathBuf, String)> {
    let mut entries = Vec::new();
    for entry in visible_children(directory) {
        if is_app(&entry) {
            entries.push((entry, String::new()));
        } else {
            let prefix = format!("{}-", entry.file_name().unwrap_or_default().to_string_lossy());
            entries.extend(
                visible_children(&entry).into_iter().filter(|child| is_app(child)).map(|c| (c, prefix.clone())),
            );
        }
    }
    entries
}

fn visible_children(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else { return Vec::new() };
    let mut children: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .collect();
    children.sort();
    children
}

fn is_app(path: &Path) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
    if cfg!(windows) {
        extension.eq_ignore_ascii_case("exe") && path.is_file()
    } else if cfg!(target_os = "macos") {
        extension == "app"
    } else {
        extension == "desktop" && path.is_file()
    }
}

fn app_at(path: &Path, prefix: &str) -> Option<CapabilityApp> {
    if cfg!(windows) {
        Some(CapabilityApp::named(path.to_string_lossy()))
    } else if cfg!(target_os = "macos") {
        bundle_identifier(&path.join("Contents").join("Info.plist")).map(CapabilityApp::named)
    } else {
        let id = format!("{prefix}{}", path.file_name()?.to_string_lossy());
        let entry = std::fs::read_to_string(path).ok()?;
        Some(CapabilityApp { bundle_id: id, executables: desktop_executables(&entry) })
    }
}

fn bundle_identifier(info_plist: &Path) -> Option<String> {
    let plist = std::fs::read_to_string(info_plist).ok()?;
    let after = &plist[plist.find("<key>CFBundleIdentifier</key>")? + "<key>CFBundleIdentifier</key>".len()..];
    let value = after.trim_start().strip_prefix("<string>")?;
    Some(value[..value.find("</string>")?].trim().to_owned()).filter(|id| !id.is_empty())
}

/// The program a desktop entry's `Exec=` line runs, as an absolute path, skipping `env` and
/// `NAME=value` words; when it is a script, also the program the script `exec`s
/// ([`script_exec_target`]).
fn desktop_executables(entry: &str) -> Vec<String> {
    let mut in_entry = false;
    let Some(exec) = entry.lines().find_map(|line| {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            return None;
        }
        line.strip_prefix("Exec=").filter(|_| in_entry)
    }) else {
        return Vec::new();
    };
    let Some(program) =
        exec.split_whitespace().map(|word| word.trim_matches('"')).find(|word| *word != "env" && !word.contains('='))
    else {
        return Vec::new();
    };
    let path = Path::new(program);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        let Some(found) = std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths).map(|directory| directory.join(program)).find(|candidate| candidate.is_file())
        }) else {
            return Vec::new();
        };
        found
    };
    let resolved = std::fs::canonicalize(&resolved).unwrap_or(resolved);
    let target = script_exec_target(&resolved);
    std::iter::once(resolved).chain(target).map(|path| path.to_string_lossy().into_owned()).collect()
}

/// The ELF program a launcher script `exec`s, when the script names it as `<dir>/<name>`, where
/// `<dir>` is the script's own folder written out or a single `$VAR`/`${VAR}`, and `<name>` is a
/// plain file name. Only `<name>` in the script's own folder is considered: no globbing, no parent
/// or other folders, no symbolic links. Chrome's `/opt/google/chrome/google-chrome` ends with
/// `exec -a "$0" "$HERE/chrome" "$@"`.
fn script_exec_target(script: &Path) -> Option<PathBuf> {
    const MAX_SCRIPT_BYTES: u64 = 64 * 1024;
    if std::fs::metadata(script).ok()?.len() > MAX_SCRIPT_BYTES {
        return None;
    }
    let text = String::from_utf8(std::fs::read(script).ok()?).ok()?;
    if !text.starts_with("#!") {
        return None;
    }
    let directory = std::fs::canonicalize(script.parent()?).ok()?;
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace().map(|word| word.trim_matches('"'));
        if words.next()? != "exec" {
            return None;
        }
        let mut word = words.next()?;
        while word.starts_with('-') {
            if word == "-a" {
                words.next()?;
            }
            word = words.next()?;
        }
        let (folder, name) = word.rsplit_once('/')?;
        let variable = folder
            .strip_prefix("${")
            .and_then(|rest| rest.strip_suffix('}'))
            .or_else(|| folder.strip_prefix('$'))
            .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        let plain_name = !name.is_empty()
            && name != "."
            && name != ".."
            && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !(variable || Path::new(folder) == directory) || !plain_name {
            return None;
        }
        let candidate = directory.join(name);
        let metadata = std::fs::symlink_metadata(&candidate).ok()?;
        let mut magic = [0u8; 4];
        let elf = metadata.is_file()
            && std::io::Read::read_exact(&mut std::fs::File::open(&candidate).ok()?, &mut magic).is_ok()
            && magic == *b"\x7fELF";
        elf.then_some(candidate)
    })
}

fn escaped(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}
