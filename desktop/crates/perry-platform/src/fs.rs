use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The file operations the persistence code uses, with Foundation `FileManager` semantics.
pub trait FileSystem: Send + Sync {
    fn exists(&self, path: &Path) -> bool;
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// Replaces the file at `path` so that readers see either the old or the new bytes.
    fn write_atomic(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    fn append(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    /// Succeeds when `path` already is a directory.
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;
    /// Fails with `AlreadyExists` when `to` exists.
    fn move_item(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Fails with `AlreadyExists` when `to` exists.
    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Removes a file, or a directory with everything in it.
    fn remove(&self, path: &Path) -> io::Result<()>;
    fn list_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>>;
}

/// The real file system, through `std::fs`, on Windows and Linux.
#[derive(Debug, Default, Clone, Copy)]
pub struct StdFileSystem;

fn refuse_existing(to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} already exists", to.display())));
    }
    Ok(())
}

impl FileSystem for StdFileSystem {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    fn write_atomic(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let name =
            path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
        let temp =
            path.with_file_name(format!(".{}.perry-tmp-{}", name.to_string_lossy(), uuid::Uuid::new_v4().simple()));
        let result = (|| {
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    fn append(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        fs::OpenOptions::new().append(true).open(path)?.write_all(data)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn move_item(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::symlink_metadata(from)?;
        refuse_existing(to)?;
        fs::rename(from, to)
    }

    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        refuse_existing(to)?;
        fs::copy(from, to).map(|_| ())
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        if fs::symlink_metadata(path)?.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        fs::read_dir(path)?.map(|entry| entry.map(|entry| entry.path())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_replaces_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        StdFileSystem.write_atomic(&path, b"one").unwrap();
        StdFileSystem.write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(StdFileSystem.list_dir(dir.path()).unwrap(), vec![path]);
    }

    #[test]
    fn move_and_copy_refuse_an_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        assert_eq!(StdFileSystem.move_item(&a, &b).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(StdFileSystem.copy_file(&a, &b).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&b).unwrap(), b"b");
    }

    #[test]
    fn create_dir_all_fails_on_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, b"x").unwrap();
        assert!(StdFileSystem.create_dir_all(&file).is_err());
        assert!(StdFileSystem.create_dir_all(dir.path()).is_ok());
    }
}
