//! In-memory implementations of every platform trait, for tests.

pub mod accessibility;
pub mod audio_input;
pub mod audio_output;
pub mod auth_session;
pub mod calendar;
pub mod clipboard;
pub mod code_identity;
pub mod deep_links;
pub mod displays;
pub mod events;
pub mod focus_mode;
pub mod global_hotkeys;
pub mod input;
pub mod keyword_spotter;
pub mod language;
pub mod local_socket;
pub mod login_item;
pub mod machine_probe;
pub mod notifier;
pub mod overlay;
pub mod pdf_text;
pub mod session_monitor;
pub mod single_instance;
pub mod speech_to_text;
pub mod text_insertion;
pub mod text_to_speech;
pub mod updater;
pub mod url_opener;
pub mod window_capture;
pub mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::permissions::PlatformPermissions;
use crate::{
    FileSystem, PermissionProbe, PermissionStatus, SecretStore, SecretStoreError, SymbolicHotkey, SystemHotkeys,
};

#[derive(Debug, Clone)]
enum Node {
    File(Vec<u8>),
    Dir,
}

/// A file system held in a map. Paths are used as given; parents must exist.
#[derive(Debug, Default)]
pub struct MemoryFileSystem {
    nodes: Mutex<BTreeMap<PathBuf, Node>>,
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("{} does not exist", path.display()))
}

fn already_exists(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, format!("{} already exists", path.display()))
}

fn require_parent(nodes: &BTreeMap<PathBuf, Node>, path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && parent.parent().is_some() => match nodes.get(parent) {
            Some(Node::Dir) => Ok(()),
            Some(Node::File(_)) => {
                Err(io::Error::new(io::ErrorKind::NotADirectory, format!("{} is a file", parent.display())))
            }
            None => Err(not_found(parent)),
        },
        _ => Ok(()),
    }
}

fn write_file(nodes: &mut BTreeMap<PathBuf, Node>, path: &Path, data: Vec<u8>) -> io::Result<()> {
    require_parent(nodes, path)?;
    if let Some(Node::Dir) = nodes.get(path) {
        return Err(io::Error::new(io::ErrorKind::IsADirectory, format!("{} is a directory", path.display())));
    }
    nodes.insert(path.to_path_buf(), Node::File(data));
    Ok(())
}

impl FileSystem for MemoryFileSystem {
    fn exists(&self, path: &Path) -> bool {
        self.nodes.lock().unwrap().contains_key(path)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.nodes.lock().unwrap().get(path) {
            Some(Node::File(data)) => Ok(data.clone()),
            Some(Node::Dir) => {
                Err(io::Error::new(io::ErrorKind::IsADirectory, format!("{} is a directory", path.display())))
            }
            None => Err(not_found(path)),
        }
    }

    fn write_atomic(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        write_file(&mut self.nodes.lock().unwrap(), path, data.to_vec())
    }

    fn append(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        match self.nodes.lock().unwrap().get_mut(path) {
            Some(Node::File(existing)) => {
                existing.extend_from_slice(data);
                Ok(())
            }
            Some(Node::Dir) => {
                Err(io::Error::new(io::ErrorKind::IsADirectory, format!("{} is a directory", path.display())))
            }
            None => Err(not_found(path)),
        }
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.lock().unwrap();
        let ancestors: Vec<&Path> = path.ancestors().collect();
        for ancestor in ancestors.into_iter().rev() {
            if ancestor.as_os_str().is_empty() || ancestor.parent().is_none() {
                continue;
            }
            match nodes.get(ancestor) {
                Some(Node::Dir) => {}
                Some(Node::File(_)) => return Err(already_exists(ancestor)),
                None => {
                    nodes.insert(ancestor.to_path_buf(), Node::Dir);
                }
            }
        }
        Ok(())
    }

    fn move_item(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.lock().unwrap();
        if !nodes.contains_key(from) {
            return Err(not_found(from));
        }
        if nodes.contains_key(to) {
            return Err(already_exists(to));
        }
        require_parent(&nodes, to)?;
        let moved: Vec<(PathBuf, Node)> = nodes
            .iter()
            .filter(|(path, _)| path.starts_with(from))
            .map(|(path, node)| (path.clone(), node.clone()))
            .collect();
        for (path, node) in moved {
            nodes.remove(&path);
            let suffix = path.strip_prefix(from).unwrap();
            let target = if suffix.as_os_str().is_empty() { to.to_path_buf() } else { to.join(suffix) };
            nodes.insert(target, node);
        }
        Ok(())
    }

    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.lock().unwrap();
        let data = match nodes.get(from) {
            Some(Node::File(data)) => data.clone(),
            Some(Node::Dir) => {
                return Err(io::Error::new(io::ErrorKind::IsADirectory, format!("{} is a directory", from.display())));
            }
            None => return Err(not_found(from)),
        };
        if nodes.contains_key(to) {
            return Err(already_exists(to));
        }
        write_file(&mut nodes, to, data)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.lock().unwrap();
        if !nodes.contains_key(path) {
            return Err(not_found(path));
        }
        nodes.retain(|candidate, _| !candidate.starts_with(path));
        Ok(())
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        let nodes = self.nodes.lock().unwrap();
        match nodes.get(path) {
            Some(Node::Dir) => Ok(nodes.keys().filter(|candidate| candidate.parent() == Some(path)).cloned().collect()),
            Some(Node::File(_)) => {
                Err(io::Error::new(io::ErrorKind::NotADirectory, format!("{} is a file", path.display())))
            }
            None => Err(not_found(path)),
        }
    }
}

/// A secret store held in a map, with an optional status every call fails with.
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    items: Mutex<BTreeMap<(String, String), Vec<u8>>>,
    failure: Mutex<Option<i32>>,
}

impl MemorySecretStore {
    pub fn fail_with(&self, status: Option<i32>) {
        *self.failure.lock().unwrap() = status;
    }

    pub fn insert_raw(&self, service: &str, account: &str, secret: &[u8]) {
        self.items.lock().unwrap().insert((service.to_owned(), account.to_owned()), secret.to_vec());
    }

    fn check(&self) -> Result<(), SecretStoreError> {
        match *self.failure.lock().unwrap() {
            Some(status) => Err(SecretStoreError::new(status)),
            None => Ok(()),
        }
    }
}

impl SecretStore for MemorySecretStore {
    fn save(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), SecretStoreError> {
        self.check()?;
        self.insert_raw(service, account, secret);
        Ok(())
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretStoreError> {
        self.check()?;
        Ok(self.items.lock().unwrap().get(&(service.to_owned(), account.to_owned())).cloned())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretStoreError> {
        self.check()?;
        self.items.lock().unwrap().remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>, SecretStoreError> {
        self.check()?;
        let accounts: BTreeSet<String> = self
            .items
            .lock()
            .unwrap()
            .keys()
            .filter(|(candidate, _)| candidate == service)
            .map(|(_, account)| account.clone())
            .collect();
        Ok(accounts.into_iter().rev().collect())
    }
}

/// A permission probe that reports fixed answers.
#[derive(Debug, Clone, Copy)]
pub struct FixedPermissionProbe {
    pub accessibility: bool,
    pub screen_recording: PermissionStatus,
    pub input_monitoring: bool,
    pub microphone: PermissionStatus,
    pub microphone_request_result: bool,
    pub platform: PlatformPermissions,
}

impl PermissionProbe for FixedPermissionProbe {
    fn check_accessibility(&self) -> bool {
        self.accessibility
    }

    fn check_screen_recording(&self) -> PermissionStatus {
        self.screen_recording
    }

    fn check_input_monitoring(&self) -> bool {
        self.input_monitoring
    }

    fn check_microphone(&self) -> PermissionStatus {
        self.microphone
    }

    fn request_microphone(&self) -> bool {
        self.microphone_request_result
    }

    fn platform(&self) -> PlatformPermissions {
        self.platform
    }
}

/// System hotkeys from a fixed list.
#[derive(Debug, Clone, Default)]
pub struct FixedSystemHotkeys(pub Vec<SymbolicHotkey>);

impl SystemHotkeys for FixedSystemHotkeys {
    fn reserved(&self) -> Vec<SymbolicHotkey> {
        self.0.clone()
    }
}
