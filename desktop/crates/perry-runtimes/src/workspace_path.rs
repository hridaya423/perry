//! The rules that keep a plan's relative paths inside its workspace.
//!
//! A plan is portable data, so its own validation splits paths on `/` only, as on macOS.
//! Execution then applies the rules of the system it runs on. On Windows that adds `\` as a
//! separator, and refuses names Win32 would reinterpret: drive or stream syntax (`:`), names
//! with a trailing dot or space (which Win32 strips, so two names reach one file), and DOS
//! device names such as `CON` or `nul.txt`.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PathStyle {
    Posix,
    Windows,
}

impl PathStyle {
    pub const NATIVE: PathStyle = if cfg!(windows) { PathStyle::Windows } else { PathStyle::Posix };

    fn is_separator(self, c: char) -> bool {
        c == '/' || (self == PathStyle::Windows && c == '\\')
    }
}

const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
    "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn windows_name_is_safe(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ').to_ascii_lowercase();
    !name.contains(':')
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && !name.chars().any(|c| (c as u32) < 0x20 || "<>\"|?*".contains(c))
        && !DEVICE_NAMES.contains(&stem.as_str())
}

/// One name inside a directory: not empty, `.` or `..`, and free of NUL and the style's separators.
pub fn is_safe_entry_name(name: &str, style: PathStyle) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\0'])
        && (style == PathStyle::Posix || (!name.contains('\\') && windows_name_is_safe(name)))
}

/// The components of a workspace-relative path, or `None` when it is absolute, empty, or
/// steps outside through `.` or `..`. `WorkspaceFileRuntime.relativeComponents` on macOS.
pub fn relative_components(path: &str, style: PathStyle) -> Option<Vec<String>> {
    if path.is_empty() || path.starts_with(|c| style.is_separator(c)) {
        return None;
    }
    let components: Vec<String> = path.split(|c| style.is_separator(c)).map(str::to_owned).collect();
    let safe = components.iter().all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component.contains('\0')
            && (style == PathStyle::Posix || windows_name_is_safe(component))
    });
    safe.then_some(components)
}

/// `path` lexically joined under `base`, or `None` when it leaves `base`.
pub fn contained_join(base: &Path, path: &str, style: PathStyle) -> Option<PathBuf> {
    if path.is_empty() || path.contains('\0') || path.starts_with(|c| style.is_separator(c)) {
        return None;
    }
    let mut joined = base.to_path_buf();
    let mut depth = 0usize;
    for component in path.split(|c| style.is_separator(c)) {
        match component {
            "" | "." => {}
            ".." => {
                depth = depth.checked_sub(1)?;
                joined.pop();
            }
            name => {
                if style == PathStyle::Windows && !windows_name_is_safe(name) {
                    return None;
                }
                depth += 1;
                joined.push(name);
            }
        }
    }
    (depth > 0).then_some(joined)
}

/// Whether two native paths name the same location: exact on Linux, case-insensitive on Windows.
pub fn same_native_path(a: &Path, b: &Path, style: PathStyle) -> bool {
    match style {
        PathStyle::Posix => a == b,
        PathStyle::Windows => a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase(),
    }
}
