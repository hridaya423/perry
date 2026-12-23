//! File identity and directory-anchored file operations.
//!
//! A [`Directory`] is an open handle. Every operation through it names one entry of that
//! directory and never follows a link in that name, so a path checked once cannot be
//! redirected later by swapping a component for a symbolic link or junction.
//!
//! Identity is `(device, inode)`. A bare inode number is not enough on Linux: ext4 hands a
//! freed inode number to the next new file at once, and its birth time is stamped from the
//! coarse clock, so a file removed and recreated within one tick can match both. On Linux the
//! `inode` value therefore mixes the inode number with the birth time and the kernel file
//! handle, which carries the inode generation number. On Windows it is the `FILE_ID_INFO` file ID,
//! whose NTFS sequence number changes when a file record is reused.

use std::any::Any;
use std::io::{self, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    File,
    Directory,
    /// A symbolic link, or on Windows a junction or other name-surrogate reparse point.
    Link,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileIdentity {
    pub device: u64,
    pub inode: u64,
    pub kind: FileKind,
}

impl FileIdentity {
    pub fn same_file(&self, other: &FileIdentity) -> bool {
        self.device == other.device && self.inode == other.inode
    }
}

pub trait AnchoredFileSystem: Send + Sync {
    /// The identity of `path` itself; a final link is not followed.
    fn identity(&self, path: &Path) -> io::Result<FileIdentity>;
    /// `path` with every link resolved, like Foundation's `resolvingSymlinksInPath`: the part
    /// that exists is resolved and the rest is appended unchanged. Windows verbatim prefixes
    /// are removed from the result.
    fn resolve(&self, path: &Path) -> PathBuf;
    /// Opens the root of the absolute `path` and returns it with the names below it.
    fn open_root(&self, path: &Path) -> io::Result<(Box<dyn Directory>, Vec<String>)>;
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;
}

pub trait Directory: Send + Sync + Any {
    fn identity(&self) -> io::Result<FileIdentity>;
    /// Opens the child directory `name`. Fails when `name` is a link or not a directory.
    fn open_directory(&self, name: &str) -> io::Result<Box<dyn Directory>>;
    fn identity_at(&self, name: &str) -> io::Result<FileIdentity>;
    /// Creates `name` for reading and writing, owner-only, failing with `AlreadyExists`
    /// when any entry of that name exists, including a dangling link.
    fn create_file(&self, name: &str) -> io::Result<Box<dyn CreatedFile>>;
    fn create_directory(&self, name: &str) -> io::Result<()>;
    /// Moves entry `name` to `new_name` in `destination`, failing with `AlreadyExists`
    /// instead of replacing an existing entry.
    fn rename_exclusive(&self, name: &str, destination: &dyn Directory, new_name: &str) -> io::Result<()>;
    /// Flushes the directory's entries to stable storage.
    fn sync(&self) -> io::Result<()>;
    fn as_any(&self) -> &dyn Any;
}

pub trait CreatedFile: Read + Write + Seek + Send {
    fn identity(&self) -> io::Result<FileIdentity>;
    fn len(&self) -> io::Result<u64>;
    fn is_empty(&self) -> io::Result<bool> {
        Ok(self.len()? == 0)
    }
    fn sync(&self) -> io::Result<()>;
}

/// The real file system on Linux, Windows and macOS.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemAnchoredFileSystem;

fn invalid_name(name: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("invalid entry name {name:?}"))
}

fn check_name(name: &str) -> io::Result<()> {
    let separator = name.contains('/') || (cfg!(windows) && (name.contains('\\') || name.contains(':')));
    if name.is_empty() || name == "." || name == ".." || name.contains('\0') || separator {
        return Err(invalid_name(name));
    }
    Ok(())
}

fn resolve_with(path: &Path, canonicalize: impl Fn(&Path) -> io::Result<PathBuf>) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    loop {
        if let Ok(resolved) = canonicalize(&existing) {
            let mut resolved = strip_verbatim(&resolved);
            for name in rest.iter().rev() {
                resolved.push(name);
            }
            return resolved;
        }
        match (existing.file_name().map(|name| name.to_os_string()), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Removes a Windows verbatim prefix: `\\?\C:\x` becomes `C:\x` and `\\?\UNC\s\h` becomes `\\s\h`.
pub fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

fn root_and_names(path: &Path) -> io::Result<(PathBuf, Vec<String>)> {
    let mut root = PathBuf::new();
    let mut names = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => root.push(prefix.as_os_str()),
            Component::RootDir => root.push(Component::RootDir.as_os_str()),
            Component::Normal(name) => names.push(
                name.to_str()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path is not valid Unicode"))?
                    .to_owned(),
            ),
            Component::CurDir | Component::ParentDir => {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "path is not normalized"));
            }
        }
    }
    if !path.has_root() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "path is not absolute"));
    }
    Ok((root, names))
}

#[cfg(unix)]
mod imp {
    use std::any::Any;
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsFd, OwnedFd};
    use std::path::{Path, PathBuf};

    use rustix::fs::{AtFlags, CWD, Mode, OFlags, RenameFlags};

    use super::{CreatedFile, Directory, FileIdentity, FileKind, check_name};

    pub struct UnixDirectory(OwnedFd);

    fn kind(mode: u32) -> FileKind {
        match rustix::fs::FileType::from_raw_mode(mode as _) {
            rustix::fs::FileType::RegularFile => FileKind::File,
            rustix::fs::FileType::Directory => FileKind::Directory,
            rustix::fs::FileType::Symlink => FileKind::Link,
            _ => FileKind::Other,
        }
    }

    #[cfg(target_os = "linux")]
    fn mix(inode: u64, seed: impl IntoIterator<Item = u8>) -> u64 {
        let mut z = seed
            .into_iter()
            .fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3));
        z ^= 0x9E37_79B9_7F4A_7C15;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let mixed = inode ^ (z & 0xFFFF_FFFF_0000_0000);
        if mixed == 0 { 1 } else { mixed }
    }

    /// The kernel's file handle for the inode, which on ext4, XFS and Btrfs carries the inode
    /// generation number. A reused inode number gets a new generation, so the handle tells the
    /// new file from the old one where the inode number and the tick-grained birth time cannot.
    #[cfg(target_os = "linux")]
    #[allow(unsafe_code)]
    fn file_handle<Fd: AsFd>(dir: Fd, name: &str, empty_path: bool) -> Option<Vec<u8>> {
        use std::os::fd::AsRawFd;
        #[repr(C)]
        struct Handle {
            bytes: libc::c_uint,
            kind: libc::c_int,
            data: [u8; 128],
        }
        let name = std::ffi::CString::new(name).ok()?;
        let mut handle = Handle { bytes: 128, kind: 0, data: [0; 128] };
        let mut mount_id: libc::c_int = 0;
        let flags = if empty_path { libc::AT_EMPTY_PATH } else { 0 };
        // SAFETY: `handle` starts with the `struct file_handle` header and has room for
        // MAX_HANDLE_SZ (128) bytes, as `handle.bytes` says; `name` is NUL-terminated.
        let status = unsafe {
            libc::name_to_handle_at(
                dir.as_fd().as_raw_fd(),
                name.as_ptr(),
                (&mut handle as *mut Handle).cast(),
                &mut mount_id,
                flags,
            )
        };
        if status != 0 {
            return None;
        }
        let length = (handle.bytes as usize).min(handle.data.len());
        let mut identity = handle.kind.to_le_bytes().to_vec();
        identity.extend_from_slice(&handle.data[..length]);
        Some(identity)
    }

    #[cfg(target_os = "linux")]
    fn stat_at<Fd: AsFd>(dir: Fd, name: &str, flags: AtFlags) -> io::Result<FileIdentity> {
        use rustix::fs::{StatxFlags, statx};
        let stat = statx(&dir, name, flags, StatxFlags::TYPE | StatxFlags::INO | StatxFlags::BTIME)?;
        let device = rustix::fs::makedev(stat.stx_dev_major, stat.stx_dev_minor);
        let birth = StatxFlags::from_bits_retain(stat.stx_mask)
            .contains(StatxFlags::BTIME)
            .then_some((stat.stx_btime.tv_sec, stat.stx_btime.tv_nsec));
        let handle = file_handle(&dir, name, flags.contains(AtFlags::EMPTY_PATH));
        let inode = linux_inode(stat.stx_ino, birth, handle.as_deref());
        Ok(FileIdentity { device, inode, kind: kind(stat.stx_mode as u32) })
    }

    #[cfg(target_os = "linux")]
    fn linux_inode(inode: u64, birth: Option<(i64, u32)>, handle: Option<&[u8]>) -> u64 {
        let mut seed = Vec::new();
        if let Some((seconds, nanoseconds)) = birth {
            seed.extend_from_slice(&seconds.to_le_bytes());
            seed.extend_from_slice(&nanoseconds.to_le_bytes());
        }
        if let Some(handle) = handle {
            seed.extend_from_slice(handle);
        }
        if seed.is_empty() { inode } else { mix(inode, seed) }
    }

    #[cfg(all(test, target_os = "linux"))]
    mod tests {
        use rustix::fs::{AtFlags, CWD, StatxFlags, statx};

        use super::{file_handle, linux_inode, stat_at};

        #[test]
        fn the_kernel_file_handle_is_part_of_the_identity() {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("file");
            std::fs::write(&path, "x").unwrap();
            let name = path.to_str().unwrap();
            let stat = statx(CWD, name, AtFlags::SYMLINK_NOFOLLOW, StatxFlags::INO | StatxFlags::BTIME).unwrap();
            let birth = StatxFlags::from_bits_retain(stat.stx_mask)
                .contains(StatxFlags::BTIME)
                .then_some((stat.stx_btime.tv_sec, stat.stx_btime.tv_nsec));
            let handle = file_handle(CWD, name, false).expect("this file system gives file handles");
            let identity = stat_at(CWD, name, AtFlags::SYMLINK_NOFOLLOW).unwrap();

            assert_eq!(identity.inode, linux_inode(stat.stx_ino, birth, Some(&handle)));
            assert_ne!(identity.inode, linux_inode(stat.stx_ino, birth, None));
            let mut reused = handle.clone();
            *reused.last_mut().unwrap() ^= 1;
            assert_ne!(identity.inode, linux_inode(stat.stx_ino, birth, Some(&reused)));
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn stat_at<Fd: AsFd>(dir: Fd, name: &str, flags: AtFlags) -> io::Result<FileIdentity> {
        let stat = rustix::fs::statat(dir, name, flags)?;
        Ok(FileIdentity { device: stat.st_dev as u64, inode: stat.st_ino as u64, kind: kind(stat.st_mode as u32) })
    }

    #[cfg(target_os = "linux")]
    fn fd_identity<Fd: AsFd>(fd: Fd) -> io::Result<FileIdentity> {
        stat_at(fd, "", AtFlags::EMPTY_PATH)
    }

    #[cfg(not(target_os = "linux"))]
    fn fd_identity<Fd: AsFd>(fd: Fd) -> io::Result<FileIdentity> {
        let stat = rustix::fs::fstat(fd)?;
        Ok(FileIdentity { device: stat.st_dev as u64, inode: stat.st_ino as u64, kind: kind(stat.st_mode as u32) })
    }

    pub fn identity(path: &Path) -> io::Result<FileIdentity> {
        let path = path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path is not Unicode"))?;
        stat_at(CWD, path, AtFlags::SYMLINK_NOFOLLOW)
    }

    pub fn open_root(root: &Path) -> io::Result<Box<dyn Directory>> {
        let fd = rustix::fs::open(root, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        Ok(Box::new(UnixDirectory(fd)))
    }

    pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    struct UnixFile(File);

    impl io::Read for UnixFile {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl io::Write for UnixFile {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0.write(buffer)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    impl io::Seek for UnixFile {
        fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
            self.0.seek(position)
        }
    }

    impl CreatedFile for UnixFile {
        fn identity(&self) -> io::Result<FileIdentity> {
            fd_identity(&self.0)
        }

        fn len(&self) -> io::Result<u64> {
            Ok(self.0.metadata()?.len())
        }

        fn sync(&self) -> io::Result<()> {
            Ok(rustix::fs::fsync(&self.0)?)
        }
    }

    impl Directory for UnixDirectory {
        fn identity(&self) -> io::Result<FileIdentity> {
            fd_identity(&self.0)
        }

        fn open_directory(&self, name: &str) -> io::Result<Box<dyn Directory>> {
            check_name(name)?;
            let fd = rustix::fs::openat(
                &self.0,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            if fd_identity(&fd)?.kind != FileKind::Directory {
                return Err(io::Error::new(io::ErrorKind::NotADirectory, "not a directory"));
            }
            Ok(Box::new(UnixDirectory(fd)))
        }

        fn identity_at(&self, name: &str) -> io::Result<FileIdentity> {
            check_name(name)?;
            stat_at(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)
        }

        fn create_file(&self, name: &str) -> io::Result<Box<dyn CreatedFile>> {
            check_name(name)?;
            let fd = rustix::fs::openat(
                &self.0,
                name,
                OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )?;
            Ok(Box::new(UnixFile(File::from(fd))))
        }

        fn create_directory(&self, name: &str) -> io::Result<()> {
            check_name(name)?;
            Ok(rustix::fs::mkdirat(&self.0, name, Mode::RWXU)?)
        }

        fn rename_exclusive(&self, name: &str, destination: &dyn Directory, new_name: &str) -> io::Result<()> {
            check_name(name)?;
            check_name(new_name)?;
            let destination = destination
                .as_any()
                .downcast_ref::<UnixDirectory>()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "foreign directory handle"))?;
            Ok(rustix::fs::renameat_with(&self.0, name, &destination.0, new_name, RenameFlags::NOREPLACE)?)
        }

        fn sync(&self) -> io::Result<()> {
            Ok(rustix::fs::fsync(&self.0)?)
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::any::Any;
    use std::ffi::OsStr;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};

    use std::os::windows::io::{FromRawHandle, RawHandle};

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_ID_INFO, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
        FileAttributeTagInfo, FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx, SYNCHRONIZE,
    };

    use super::{CreatedFile, Directory, FileIdentity, FileKind, check_name};

    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
    const NAME_SURROGATE: u32 = 0x2000_0000;

    const OBJ_CASE_INSENSITIVE: u32 = 0x40;
    const FILE_OPEN: u32 = 1;
    const FILE_CREATE: u32 = 2;
    const FILE_DIRECTORY_FILE: u32 = 0x1;
    const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x20;
    const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
    const FILE_OPEN_REPARSE_POINT_OPTION: u32 = 0x0020_0000;

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }

    #[repr(C)]
    struct ObjectAttributes {
        length: u32,
        root_directory: HANDLE,
        object_name: *const UnicodeString,
        attributes: u32,
        security_descriptor: *const std::ffi::c_void,
        security_quality_of_service: *const std::ffi::c_void,
    }

    #[repr(C)]
    struct IoStatusBlock {
        status: usize,
        information: usize,
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        /// Opens or creates `object_attributes.object_name` relative to the open directory
        /// `object_attributes.root_directory`. Win32 has no call that opens a file relative to
        /// a directory handle, so a path-free child open has to go through the native API.
        fn NtCreateFile(
            file_handle: *mut HANDLE,
            desired_access: u32,
            object_attributes: *const ObjectAttributes,
            io_status_block: *mut IoStatusBlock,
            allocation_size: *const i64,
            file_attributes: u32,
            share_access: u32,
            create_disposition: u32,
            create_options: u32,
            ea_buffer: *const std::ffi::c_void,
            ea_length: u32,
        ) -> i32;
        /// Sets file information by handle. Renaming with `FileRenameInformation` relative to a
        /// destination directory handle needs this native call: Win32 `SetFileInformationByHandle`
        /// refuses a non-null `RootDirectory` with `ERROR_INVALID_PARAMETER`.
        fn NtSetInformationFile(
            file_handle: HANDLE,
            io_status_block: *mut IoStatusBlock,
            file_information: *const std::ffi::c_void,
            length: u32,
            file_information_class: i32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }

    const FILE_RENAME_INFORMATION_CLASS: i32 = 10;

    #[allow(unsafe_code)]
    fn nt_error(status: i32) -> io::Error {
        // SAFETY: plain conversion of a status code.
        io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
    }

    /// Opens the entry `name` of the directory `directory` without resolving any path: a
    /// junction or symbolic link swapped in for an ancestor after `directory` was opened cannot
    /// redirect it. The final component is opened as itself, never followed.
    #[allow(unsafe_code)]
    fn open_at(
        directory: &File,
        name: &str,
        access: u32,
        share: u32,
        disposition: u32,
        options: u32,
    ) -> io::Result<File> {
        let wide: Vec<u16> = OsStr::new(name).encode_wide().collect();
        let bytes = u16::try_from(wide.len() * 2)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "entry name is too long"))?;
        let object_name = UnicodeString { length: bytes, maximum_length: bytes, buffer: wide.as_ptr() };
        let attributes = ObjectAttributes {
            length: size_of::<ObjectAttributes>() as u32,
            root_directory: handle(directory),
            object_name: &object_name,
            attributes: OBJ_CASE_INSENSITIVE,
            security_descriptor: std::ptr::null(),
            security_quality_of_service: std::ptr::null(),
        };
        let mut io_status = IoStatusBlock { status: 0, information: 0 };
        let mut opened: HANDLE = std::ptr::null_mut();
        // SAFETY: every pointer refers to a local that outlives the call; `object_name` points
        // into `wide`, whose length in bytes it records; `directory` is an open handle.
        let status = unsafe {
            NtCreateFile(
                &mut opened,
                access | SYNCHRONIZE,
                &attributes,
                &mut io_status,
                std::ptr::null(),
                FILE_ATTRIBUTE_NORMAL,
                share,
                disposition,
                options | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT_OPTION,
                std::ptr::null(),
                0,
            )
        };
        if status < 0 {
            return Err(nt_error(status));
        }
        // SAFETY: NtCreateFile succeeded, so `opened` is a new handle that nothing else owns.
        Ok(unsafe { File::from_raw_handle(opened as RawHandle) })
    }

    fn pinned(file: File, path: PathBuf) -> io::Result<WindowsDirectory> {
        match file_identity(&file)?.kind {
            FileKind::Directory => Ok(WindowsDirectory { path, file }),
            FileKind::Link => Err(io::Error::new(io::ErrorKind::InvalidInput, "directory entry is a link")),
            _ => Err(io::Error::new(io::ErrorKind::NotADirectory, "not a directory")),
        }
    }

    fn verbatim(path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        if text.starts_with(r"\\?\") {
            path.to_path_buf()
        } else if let Some(share) = text.strip_prefix(r"\\") {
            PathBuf::from(format!(r"\\?\UNC\{share}"))
        } else {
            PathBuf::from(format!(r"\\?\{text}"))
        }
    }

    fn handle(file: &File) -> HANDLE {
        file.as_raw_handle() as HANDLE
    }

    #[allow(unsafe_code)]
    fn file_identity(file: &File) -> io::Result<FileIdentity> {
        // SAFETY: all-zero values are valid for these plain-data records.
        let mut tag: FILE_ATTRIBUTE_TAG_INFO = unsafe { zeroed() };
        // SAFETY: the pointer and size describe `tag`.
        if unsafe {
            GetFileInformationByHandleEx(
                handle(file),
                FileAttributeTagInfo,
                (&mut tag as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let link = tag.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && (tag.ReparseTag == IO_REPARSE_TAG_SYMLINK
                || tag.ReparseTag == IO_REPARSE_TAG_MOUNT_POINT
                || tag.ReparseTag & NAME_SURROGATE != 0);
        let kind = if link {
            FileKind::Link
        } else if tag.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            FileKind::Directory
        } else {
            FileKind::File
        };
        // SAFETY: an all-zero FILE_ID_INFO is valid.
        let mut id: FILE_ID_INFO = unsafe { zeroed() };
        // SAFETY: the pointer and size describe `id`.
        let by_id = unsafe {
            GetFileInformationByHandleEx(
                handle(file),
                FileIdInfo,
                (&mut id as *mut FILE_ID_INFO).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        };
        let (device, inode) = if by_id != 0 {
            let bytes = id.FileId.Identifier;
            let low = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            let high = u64::from_le_bytes(bytes[8..].try_into().unwrap());
            (id.VolumeSerialNumber, low ^ high)
        } else {
            // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid.
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
            // SAFETY: `info` is a valid out pointer.
            if unsafe { GetFileInformationByHandle(handle(file), &mut info) } == 0 {
                return Err(io::Error::last_os_error());
            }
            (info.dwVolumeSerialNumber as u64, ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64)
        };
        Ok(FileIdentity { device, inode, kind })
    }

    fn open_metadata(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(verbatim(path))
    }

    const DIRECTORY_ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;

    fn open_pinned_directory(path: &Path) -> io::Result<WindowsDirectory> {
        let file = OpenOptions::new()
            .access_mode(DIRECTORY_ACCESS)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(verbatim(path))?;
        pinned(file, path.to_path_buf())
    }

    pub fn identity(path: &Path) -> io::Result<FileIdentity> {
        file_identity(&open_metadata(path)?)
    }

    pub fn open_root(root: &Path) -> io::Result<Box<dyn Directory>> {
        Ok(Box::new(open_pinned_directory(root)?))
    }

    pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    /// A directory whose handle denies delete sharing, so neither it nor any ancestor opened
    /// the same way can be renamed or replaced while the handle is open.
    pub struct WindowsDirectory {
        path: PathBuf,
        file: File,
    }

    struct WindowsFile(File);

    impl io::Read for WindowsFile {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl io::Write for WindowsFile {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0.write(buffer)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    impl io::Seek for WindowsFile {
        fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
            self.0.seek(position)
        }
    }

    impl CreatedFile for WindowsFile {
        fn identity(&self) -> io::Result<FileIdentity> {
            file_identity(&self.0)
        }

        fn len(&self) -> io::Result<u64> {
            Ok(self.0.metadata()?.len())
        }

        fn sync(&self) -> io::Result<()> {
            self.0.sync_all()
        }
    }

    impl Directory for WindowsDirectory {
        fn identity(&self) -> io::Result<FileIdentity> {
            file_identity(&self.file)
        }

        fn open_directory(&self, name: &str) -> io::Result<Box<dyn Directory>> {
            check_name(name)?;
            let file = open_at(
                &self.file,
                name,
                DIRECTORY_ACCESS,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE,
            )?;
            Ok(Box::new(pinned(file, self.path.join(name))?))
        }

        fn identity_at(&self, name: &str) -> io::Result<FileIdentity> {
            check_name(name)?;
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
            file_identity(&open_at(&self.file, name, FILE_READ_ATTRIBUTES, share, FILE_OPEN, 0)?)
        }

        fn create_file(&self, name: &str) -> io::Result<Box<dyn CreatedFile>> {
            check_name(name)?;
            let access = FILE_GENERIC_READ | FILE_GENERIC_WRITE;
            let file = open_at(&self.file, name, access, FILE_SHARE_READ, FILE_CREATE, FILE_NON_DIRECTORY_FILE)?;
            Ok(Box::new(WindowsFile(file)))
        }

        fn create_directory(&self, name: &str) -> io::Result<()> {
            check_name(name)?;
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
            open_at(&self.file, name, FILE_LIST_DIRECTORY, share, FILE_CREATE, FILE_DIRECTORY_FILE).map(drop)
        }

        #[allow(unsafe_code)]
        fn rename_exclusive(&self, name: &str, destination: &dyn Directory, new_name: &str) -> io::Result<()> {
            check_name(name)?;
            check_name(new_name)?;
            let destination = destination
                .as_any()
                .downcast_ref::<WindowsDirectory>()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "foreign directory handle"))?;
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
            let source = open_at(&self.file, name, DELETE, share, FILE_OPEN, 0)?;
            let target: Vec<u16> = OsStr::new(new_name).encode_wide().collect();
            let name_offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
            let size = name_offset + (target.len() + 1) * size_of::<u16>();
            let mut buffer = vec![0u64; size.max(size_of::<FILE_RENAME_INFO>()).div_ceil(size_of::<u64>())];
            let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            // SAFETY: `buffer` is zeroed, 8-byte aligned and at least `size` bytes long, so it holds
            // the fixed fields and `target` plus a NUL after `FileName`'s offset.
            unsafe {
                (*info).Anonymous.ReplaceIfExists = false;
                (*info).RootDirectory = handle(&destination.file);
                (*info).FileNameLength = (target.len() * size_of::<u16>()) as u32;
                std::ptr::copy_nonoverlapping(
                    target.as_ptr(),
                    buffer.as_mut_ptr().cast::<u8>().add(name_offset).cast::<u16>(),
                    target.len(),
                );
            }
            let mut io_status = IoStatusBlock { status: 0, information: 0 };
            // SAFETY: `source` is an open handle with DELETE access, `buffer` holds a complete
            // FILE_RENAME_INFORMATION of `size` bytes, and `io_status` outlives the call.
            let status = unsafe {
                NtSetInformationFile(
                    handle(&source),
                    &mut io_status,
                    buffer.as_ptr().cast(),
                    size as u32,
                    FILE_RENAME_INFORMATION_CLASS,
                )
            };
            if status < 0 {
                return Err(nt_error(status));
            }
            Ok(())
        }

        fn sync(&self) -> io::Result<()> {
            OpenOptions::new()
                .access_mode(FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(verbatim(&self.path))?
                .sync_all()
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }
}

impl AnchoredFileSystem for SystemAnchoredFileSystem {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        imp::identity(path)
    }

    fn resolve(&self, path: &Path) -> PathBuf {
        resolve_with(path, imp::canonicalize)
    }

    fn open_root(&self, path: &Path) -> io::Result<(Box<dyn Directory>, Vec<String>)> {
        if !path.is_absolute() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "path is not absolute"));
        }
        let (root, names) = root_and_names(path)?;
        Ok((imp::open_root(&root)?, names))
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }
}

#[cfg(feature = "testing")]
pub mod testing {
    //! A file system held in memory, with links, that never reuses an inode number.

    use std::any::Any;
    use std::collections::{BTreeMap, HashMap};
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::path::{Component, Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use super::{AnchoredFileSystem, CreatedFile, Directory, FileIdentity, FileKind, check_name, root_and_names};

    #[derive(Debug, Clone)]
    enum Node {
        File(Vec<u8>),
        Directory(BTreeMap<String, u64>),
        Link(PathBuf),
    }

    #[derive(Debug)]
    struct State {
        nodes: HashMap<u64, Node>,
        next: u64,
    }

    const ROOT: u64 = 1;

    #[derive(Debug, Clone)]
    pub struct MemoryAnchoredFileSystem {
        state: Arc<Mutex<State>>,
    }

    impl Default for MemoryAnchoredFileSystem {
        fn default() -> Self {
            let mut nodes = HashMap::new();
            nodes.insert(ROOT, Node::Directory(BTreeMap::new()));
            Self { state: Arc::new(Mutex::new(State { nodes, next: ROOT + 1 })) }
        }
    }

    fn not_found() -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, "no such entry")
    }

    fn kind(node: &Node) -> FileKind {
        match node {
            Node::File(_) => FileKind::File,
            Node::Directory(_) => FileKind::Directory,
            Node::Link(_) => FileKind::Link,
        }
    }

    impl State {
        fn identity(&self, id: u64) -> io::Result<FileIdentity> {
            let node = self.nodes.get(&id).ok_or_else(not_found)?;
            Ok(FileIdentity { device: 1, inode: id, kind: kind(node) })
        }

        fn entries(&mut self, id: u64) -> io::Result<&mut BTreeMap<String, u64>> {
            match self.nodes.get_mut(&id) {
                Some(Node::Directory(entries)) => Ok(entries),
                Some(_) => Err(io::Error::new(io::ErrorKind::NotADirectory, "not a directory")),
                None => Err(not_found()),
            }
        }

        fn child(&mut self, id: u64, name: &str) -> io::Result<u64> {
            self.entries(id)?.get(name).copied().ok_or_else(not_found)
        }

        fn insert(&mut self, parent: u64, name: &str, node: Node) -> io::Result<u64> {
            let id = self.next;
            let entries = self.entries(parent)?;
            if entries.contains_key(name) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "entry exists"));
            }
            entries.insert(name.to_owned(), id);
            self.nodes.insert(id, node);
            self.next += 1;
            Ok(id)
        }

        fn walk(&mut self, path: &Path, follow_last: bool, depth: usize) -> io::Result<u64> {
            if depth > 32 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "too many links"));
            }
            let (_, names) = root_and_names(path)?;
            let mut current = ROOT;
            let mut walked = PathBuf::from("/");
            for (index, name) in names.iter().enumerate() {
                let next = self.child(current, name)?;
                let last = index + 1 == names.len();
                if let Some(Node::Link(target)) = self.nodes.get(&next).cloned()
                    && (!last || follow_last)
                {
                    let target = if target.has_root() { target } else { walked.join(target) };
                    current = self.walk(&normalize(&target), true, depth + 1)?;
                } else {
                    current = next;
                }
                walked.push(name);
            }
            Ok(current)
        }

        fn path_of(&self, id: u64) -> Option<PathBuf> {
            if id == ROOT {
                return Some(PathBuf::from("/"));
            }
            self.nodes.iter().find_map(|(parent, node)| match node {
                Node::Directory(entries) => entries
                    .iter()
                    .find(|(_, child)| **child == id)
                    .and_then(|(name, _)| self.path_of(*parent).map(|path| path.join(name))),
                _ => None,
            })
        }
    }

    fn normalize(path: &Path) -> PathBuf {
        let mut out = PathBuf::from("/");
        for component in path.components() {
            match component {
                Component::Normal(name) => out.push(name),
                Component::ParentDir => {
                    out.pop();
                }
                _ => {}
            }
        }
        out
    }

    impl MemoryAnchoredFileSystem {
        pub fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
            let (parent, name) = self.parent_and_name(path)?;
            self.state.lock().unwrap().insert(parent, &name, Node::File(data.to_vec())).map(|_| ())
        }

        pub fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            let mut state = self.state.lock().unwrap();
            let id = state.walk(path, true, 0)?;
            match state.nodes.get(&id) {
                Some(Node::File(data)) => Ok(data.clone()),
                _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file")),
            }
        }

        pub fn symlink(&self, path: &Path, target: &Path) -> io::Result<()> {
            let (parent, name) = self.parent_and_name(path)?;
            self.state.lock().unwrap().insert(parent, &name, Node::Link(target.to_path_buf())).map(|_| ())
        }

        pub fn remove(&self, path: &Path) -> io::Result<()> {
            let (parent, name) = self.parent_and_name(path)?;
            let mut state = self.state.lock().unwrap();
            let id = state.entries(parent)?.remove(&name).ok_or_else(not_found)?;
            state.nodes.remove(&id);
            Ok(())
        }

        pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            let (from_parent, from_name) = self.parent_and_name(from)?;
            let (to_parent, to_name) = self.parent_and_name(to)?;
            let mut state = self.state.lock().unwrap();
            let id = state.entries(from_parent)?.remove(&from_name).ok_or_else(not_found)?;
            state.entries(to_parent)?.insert(to_name, id);
            Ok(())
        }

        pub fn exists(&self, path: &Path) -> bool {
            self.state.lock().unwrap().walk(path, false, 0).is_ok()
        }

        fn parent_and_name(&self, path: &Path) -> io::Result<(u64, String)> {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no name"))?
                .to_owned();
            let parent = self.state.lock().unwrap().walk(path.parent().unwrap_or(Path::new("/")), true, 0)?;
            Ok((parent, name))
        }
    }

    impl AnchoredFileSystem for MemoryAnchoredFileSystem {
        fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
            let mut state = self.state.lock().unwrap();
            let id = state.walk(path, false, 0)?;
            state.identity(id)
        }

        fn resolve(&self, path: &Path) -> PathBuf {
            let mut state = self.state.lock().unwrap();
            let mut existing = path.to_path_buf();
            let mut rest = Vec::new();
            loop {
                if let Ok(id) = state.walk(&existing, true, 0)
                    && let Some(mut resolved) = state.path_of(id)
                {
                    for name in rest.iter().rev() {
                        resolved.push(name);
                    }
                    return resolved;
                }
                match (existing.file_name().map(|name| name.to_os_string()), existing.parent()) {
                    (Some(name), Some(parent)) => {
                        rest.push(name);
                        existing = parent.to_path_buf();
                    }
                    _ => return path.to_path_buf(),
                }
            }
        }

        fn open_root(&self, path: &Path) -> io::Result<(Box<dyn Directory>, Vec<String>)> {
            let (_, names) = root_and_names(path)?;
            Ok((Box::new(MemoryDirectory { state: self.state.clone(), id: ROOT }), names))
        }

        fn create_dir_all(&self, path: &Path) -> io::Result<()> {
            let (_, names) = root_and_names(path)?;
            let mut state = self.state.lock().unwrap();
            let mut current = ROOT;
            for name in names {
                current = match state.child(current, &name) {
                    Ok(id) => id,
                    Err(_) => state.insert(current, &name, Node::Directory(BTreeMap::new()))?,
                };
            }
            Ok(())
        }
    }

    pub struct MemoryDirectory {
        state: Arc<Mutex<State>>,
        id: u64,
    }

    impl Directory for MemoryDirectory {
        fn identity(&self) -> io::Result<FileIdentity> {
            self.state.lock().unwrap().identity(self.id)
        }

        fn open_directory(&self, name: &str) -> io::Result<Box<dyn Directory>> {
            check_name(name)?;
            let mut state = self.state.lock().unwrap();
            let id = state.child(self.id, name)?;
            match state.identity(id)?.kind {
                FileKind::Directory => Ok(Box::new(MemoryDirectory { state: self.state.clone(), id })),
                FileKind::Link => Err(io::Error::new(io::ErrorKind::InvalidInput, "directory entry is a link")),
                _ => Err(io::Error::new(io::ErrorKind::NotADirectory, "not a directory")),
            }
        }

        fn identity_at(&self, name: &str) -> io::Result<FileIdentity> {
            check_name(name)?;
            let mut state = self.state.lock().unwrap();
            let id = state.child(self.id, name)?;
            state.identity(id)
        }

        fn create_file(&self, name: &str) -> io::Result<Box<dyn CreatedFile>> {
            check_name(name)?;
            let id = self.state.lock().unwrap().insert(self.id, name, Node::File(Vec::new()))?;
            Ok(Box::new(MemoryFile { state: self.state.clone(), id, position: 0 }))
        }

        fn create_directory(&self, name: &str) -> io::Result<()> {
            check_name(name)?;
            self.state.lock().unwrap().insert(self.id, name, Node::Directory(BTreeMap::new())).map(|_| ())
        }

        fn rename_exclusive(&self, name: &str, destination: &dyn Directory, new_name: &str) -> io::Result<()> {
            check_name(name)?;
            check_name(new_name)?;
            let destination = destination
                .as_any()
                .downcast_ref::<MemoryDirectory>()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "foreign directory handle"))?;
            let mut state = self.state.lock().unwrap();
            let id = state.child(self.id, name)?;
            if state.entries(destination.id)?.contains_key(new_name) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "entry exists"));
            }
            state.entries(self.id)?.remove(name);
            state.entries(destination.id)?.insert(new_name.to_owned(), id);
            Ok(())
        }

        fn sync(&self) -> io::Result<()> {
            Ok(())
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    struct MemoryFile {
        state: Arc<Mutex<State>>,
        id: u64,
        position: u64,
    }

    impl MemoryFile {
        fn with_data<T>(&self, operation: impl FnOnce(&mut Vec<u8>) -> T) -> io::Result<T> {
            match self.state.lock().unwrap().nodes.get_mut(&self.id) {
                Some(Node::File(data)) => Ok(operation(data)),
                _ => Err(not_found()),
            }
        }
    }

    impl Read for MemoryFile {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let position = self.position as usize;
            let count = self.with_data(|data| {
                let available = data.len().saturating_sub(position);
                let count = available.min(buffer.len());
                buffer[..count].copy_from_slice(&data[position..position + count]);
                count
            })?;
            self.position += count as u64;
            Ok(count)
        }
    }

    impl Write for MemoryFile {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            let position = self.position as usize;
            self.with_data(|data| {
                if data.len() < position + buffer.len() {
                    data.resize(position + buffer.len(), 0);
                }
                data[position..position + buffer.len()].copy_from_slice(buffer);
            })?;
            self.position += buffer.len() as u64;
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for MemoryFile {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            let length = self.with_data(|data| data.len() as i64)?;
            let next = match position {
                SeekFrom::Start(offset) => offset as i64,
                SeekFrom::End(offset) => length + offset,
                SeekFrom::Current(offset) => self.position as i64 + offset,
            };
            if next < 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start"));
            }
            self.position = next as u64;
            Ok(self.position)
        }
    }

    impl CreatedFile for MemoryFile {
        fn identity(&self) -> io::Result<FileIdentity> {
            self.state.lock().unwrap().identity(self.id)
        }

        fn len(&self) -> io::Result<u64> {
            self.with_data(|data| data.len() as u64)
        }

        fn sync(&self) -> io::Result<()> {
            Ok(())
        }
    }
}
