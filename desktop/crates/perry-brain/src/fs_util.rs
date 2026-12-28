//! File operations with Foundation semantics that hold on Windows and Linux too.

use std::io;
use std::path::Path;

/// `Data.write(to:options: .atomic)`: a temporary file in the same folder, then a rename over the target.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    perry_platform::FileSystem::write_atomic(&perry_platform::StdFileSystem, path, data)
}

/// `FileManager.replaceItemAt(_:withItemAt:)` as Darwin does it: the destination may be missing.
/// Corelibs Foundation throws on Linux and traps on Windows here; a rename works on both.
pub fn replace_item(destination: &Path, source: &Path) -> io::Result<()> {
    std::fs::rename(source, destination)
}

/// `posixPermissions: 0o600`; on Windows, a protected DACL for the current user only.
pub fn set_owner_only(path: &Path) -> io::Result<()> {
    perry_platform::private_file::restrict_to_owner(path)
}

/// `posixPermissions: 0o700` for a folder.
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// `String(contentsOf:encoding: .utf8)`, `None` on any failure.
pub fn read_string(path: &Path) -> Option<String> {
    String::from_utf8(std::fs::read(path).ok()?).ok()
}

/// Deletes a directory tree when dropped.
pub struct RemoveOnDrop(pub std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_ok() || !cfg!(windows) {
            return;
        }
        // Windows keeps a folder while a process still works in it, and ending a job does not wait for its processes.
        let path = std::mem::take(&mut self.0);
        std::thread::spawn(move || {
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if std::fs::remove_dir_all(&path).is_ok() {
                    break;
                }
            }
        });
    }
}

/// `NSHomeDirectory()`: `HOME`, or `USERPROFILE` on Windows.
pub fn home_directory() -> std::path::PathBuf {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(variable).map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir)
}
