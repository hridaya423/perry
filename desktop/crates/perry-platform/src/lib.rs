//! Operating-system services the Perry engine needs, as traits.
//!
//! Each trait has a real implementation per operating system and, behind the
//! `testing` feature, an in-memory implementation for tests.

pub mod accessibility;
pub mod audio_input;
pub mod audio_output;
pub mod auth_session;
pub mod calendar;
pub mod child_process;
pub mod clipboard;
#[cfg(windows)]
mod com;
pub mod claude_release;
pub mod code_identity;
pub mod deep_links;
pub mod defaults;
pub mod displays;
pub mod embedding;
pub mod focus_mode;
#[cfg(target_os = "linux")]
pub mod file_chooser;
#[cfg(windows)]
pub mod file_dialog;
#[cfg(windows)]
pub mod legacy_install;
mod fs;
pub mod geometry;
pub mod global_hotkeys;
pub mod helper_link;
pub mod hotkeys;
pub mod identity;
pub mod image_codec;
pub mod input;
pub mod keyword_spotter;
pub mod language;
pub mod local_socket;
pub mod locale_time;
pub mod log;
pub mod login_item;
pub mod loopback;
pub mod machine_probe;
pub mod models;
pub mod names;
pub mod notifier;
pub mod on_device_model;
pub mod onnx;
pub mod overlay;
pub mod owner_socket;
pub mod pdf_text;
pub mod permissions;
pub mod private_file;
pub mod process;
pub mod secrets;
pub mod service;
pub mod session_monitor;
pub mod single_instance;
pub mod speech_to_text;
pub mod status_notifier;
#[cfg(feature = "testing")]
pub mod testing;
pub mod text_insertion;
pub mod terminal;
pub mod text_to_speech;
pub mod updater;
pub mod url_opener;
pub mod window_capture;
pub mod workspace;

pub use fs::{FileSystem, StdFileSystem};
pub use hotkeys::{SymbolicHotkey, SystemHotkeys};
pub use permissions::{PermissionProbe, PermissionStatus};
pub use secrets::{SecretStore, SecretStoreError};

/// The folder that holds Perry's helpers, native libraries and `resources`: the executable's own,
/// or `../lib/Perry` beside it, where the Tauri bundler installs them on Linux.
pub fn host_directory() -> std::path::PathBuf {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default();
    let bundled = beside.parent().map(|parent| parent.join("lib").join("Perry"));
    match bundled {
        Some(bundled) if !beside.join("resources").is_dir() && bundled.join("resources").is_dir() => bundled,
        _ => beside,
    }
}
