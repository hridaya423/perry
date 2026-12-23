//! Local endpoints that only the current user can reach: a named pipe on Windows, a Unix socket elsewhere.
//!
//! Windows names the pipe after the user's SID and session, creates it with a protected DACL that
//! grants only that user, refuses clients from other machines, and fails rather than join a pipe
//! someone else created first. A client checks that the process serving the pipe runs as the same
//! user before it sends anything. Unix keeps the socket in a folder no other user can write,
//! makes it mode `0600`, and a client checks the folder, the socket's owner and the peer's user ID.

use std::io;
use std::path::Path;

/// Who may serve an endpoint: a SID string on Windows, a user ID on Unix.
#[cfg(windows)]
pub type UserId = String;
#[cfg(unix)]
pub type UserId = u32;

/// A connected client.
#[cfg(windows)]
pub type Connection = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
pub type Connection = tokio::net::UnixStream;

/// The current user.
pub fn current_user() -> io::Result<UserId> {
    imp::current_user()
}

/// The endpoint named `base` for the current user: `\\.\pipe\<base>-<SID>-<session>` on Windows,
/// `<support_directory>/<base>.sock` elsewhere.
pub fn endpoint(support_directory: &Path, base: &str) -> io::Result<String> {
    imp::endpoint(support_directory, base)
}

/// Connects to `endpoint` if the current user serves it.
pub async fn connect(endpoint: &str) -> io::Result<Connection> {
    connect_served_by(endpoint, &current_user()?).await
}

/// Connects to `endpoint` if `owner` serves it; fails with `PermissionDenied` otherwise.
pub async fn connect_served_by(endpoint: &str, owner: &UserId) -> io::Result<Connection> {
    imp::connect_served_by(endpoint, owner).await
}

/// Creates one instance of the pipe, reachable only by the current user on this machine. With
/// `first`, fails if the pipe already exists, which is how a pipe squatted by another process shows.
#[cfg(windows)]
pub fn create_server(endpoint: &str, first: bool) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    imp::create_server(endpoint, first)
}

/// Lets the process serving `connection` take the foreground. Windows gives it only to the
/// process the user just started, so a second launch passes it on before forwarding.
#[cfg(windows)]
pub fn allow_server_foreground(connection: &Connection) -> io::Result<()> {
    imp::allow_server_foreground(connection)
}

/// The SDDL text of the pipe instance's DACL, as `D:P(A;;FA;;;S-1-5-...)`.
#[cfg(windows)]
pub fn dacl_text(server: &tokio::net::windows::named_pipe::NamedPipeServer) -> io::Result<String> {
    imp::dacl_text(server)
}

/// Listens on `endpoint`. Creates the folder with mode `0700` when missing, refuses a folder that
/// another user owns or can write, replaces a stale socket of the current user, and leaves the new
/// socket at mode `0600`.
#[cfg(unix)]
pub fn bind(endpoint: &str) -> io::Result<tokio::net::UnixListener> {
    imp::bind(endpoint)
}

fn denied(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message.to_owned())
}

#[cfg(unix)]
mod imp {
    use std::io;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use std::path::Path;

    use super::{Connection, UserId, denied};

    pub fn current_user() -> io::Result<UserId> {
        Ok(rustix::process::getuid().as_raw())
    }

    pub fn endpoint(support_directory: &Path, base: &str) -> io::Result<String> {
        Ok(support_directory.join(format!("{base}.sock")).to_string_lossy().into_owned())
    }

    fn check_directory(directory: &Path, owner: UserId) -> io::Result<()> {
        let metadata = std::fs::metadata(directory)?;
        if metadata.uid() != owner {
            return Err(denied("the socket's folder belongs to another user"));
        }
        if metadata.mode() & 0o022 != 0 {
            return Err(denied("other users can write to the socket's folder"));
        }
        Ok(())
    }

    fn parent(endpoint: &Path) -> io::Result<&Path> {
        endpoint
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the socket path has no folder"))
    }

    pub fn bind(endpoint: &str) -> io::Result<tokio::net::UnixListener> {
        let path = Path::new(endpoint);
        let directory = parent(path)?;
        let owner = current_user()?;
        if !directory.exists() {
            std::fs::create_dir_all(directory)?;
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
        }
        check_directory(directory, owner)?;
        match std::fs::symlink_metadata(path) {
            Ok(existing) if existing.file_type().is_socket() && existing.uid() == owner => std::fs::remove_file(path)?,
            Ok(_) => {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "something else holds the socket's path"));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    }

    pub async fn connect_served_by(endpoint: &str, owner: &UserId) -> io::Result<Connection> {
        let path = Path::new(endpoint);
        check_directory(parent(path)?, *owner)?;
        let metadata = std::fs::symlink_metadata(path)?;
        if !metadata.file_type().is_socket() {
            return Err(denied("the endpoint is not a socket"));
        }
        if metadata.uid() != *owner {
            return Err(denied("another user created the socket"));
        }
        let stream = tokio::net::UnixStream::connect(path).await?;
        if stream.peer_cred()?.uid() != *owner {
            return Err(denied("another user serves the socket"));
        }
        Ok(stream)
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW, GetSecurityInfo, SDDL_REVISION_1,
        SE_KERNEL_OBJECT,
    };
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetTokenInformation, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER, TokenUser,
    };
    use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::core::PWSTR;

    use super::{Connection, UserId, denied};
    use crate::private_file::imp::OwnerOnlyDescriptor;

    fn os(error: windows::core::Error) -> io::Error {
        io::Error::from_raw_os_error(error.code().0 & 0xFFFF)
    }

    fn take_wide(text: PWSTR) -> String {
        // SAFETY: `text` is a NUL-terminated string the system allocated with LocalAlloc; it is read once and freed.
        unsafe {
            let owned = text.to_string().unwrap_or_default();
            let _ = LocalFree(Some(HLOCAL(text.0.cast::<c_void>())));
            owned
        }
    }

    fn token_user(process: HANDLE) -> io::Result<UserId> {
        // SAFETY: the token handle is closed before returning; the TOKEN_USER buffer is u64-aligned, as large as the
        // system asked for, and alive while the SID inside it is converted to text.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(os)?;
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            let mut buffer = vec![0u64; (needed as usize).div_ceil(8).max(1)];
            let filled = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr().cast()), needed, &mut needed);
            let _ = CloseHandle(token);
            filled.map_err(os)?;
            let user = &*(buffer.as_ptr() as *const TOKEN_USER);
            sid_text(user.User.Sid)
        }
    }

    fn sid_text(sid: PSID) -> io::Result<String> {
        let mut text = PWSTR::null();
        // SAFETY: `sid` points to a valid SID; the system allocates `text`, which `take_wide` frees.
        unsafe { ConvertSidToStringSidW(sid, &mut text).map_err(os)? };
        Ok(take_wide(text))
    }

    pub fn current_user() -> io::Result<UserId> {
        // SAFETY: GetCurrentProcess returns a pseudo handle that needs no closing.
        token_user(unsafe { GetCurrentProcess() })
    }

    pub fn endpoint(_support_directory: &Path, base: &str) -> io::Result<String> {
        let mut session = 0u32;
        // SAFETY: writes the session ID of this process to a local.
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session).map_err(os)? };
        Ok(format!(r"\\.\pipe\{base}-{}-{session}", current_user()?))
    }

    pub fn create_server(endpoint: &str, first: bool) -> io::Result<NamedPipeServer> {
        let mut descriptor = OwnerOnlyDescriptor::new()?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.as_ptr().0,
            bInheritHandle: false.into(),
        };
        let mut options = ServerOptions::new();
        options.first_pipe_instance(first).reject_remote_clients(true);
        // SAFETY: `attributes` and the descriptor it points to are valid and outlive the call, which copies them.
        unsafe {
            options.create_with_security_attributes_raw(
                endpoint,
                (&mut attributes as *mut SECURITY_ATTRIBUTES).cast::<c_void>(),
            )
        }
    }

    pub fn dacl_text(server: &NamedPipeServer) -> io::Result<String> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the pipe handle is valid; the system allocates `descriptor`, freed below after conversion.
        unsafe {
            GetSecurityInfo(
                HANDLE(server.as_raw_handle()),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                Some(&mut descriptor),
            )
            .ok()
            .map_err(os)?;
            let mut text = PWSTR::null();
            let converted = ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                None,
            );
            let _ = LocalFree(Some(HLOCAL(descriptor.0)));
            converted.map_err(os)?;
            Ok(take_wide(text))
        }
    }

    pub fn allow_server_foreground(client: &Connection) -> io::Result<()> {
        let mut server = 0u32;
        // SAFETY: the client handle is valid; the server's process ID is written to a local.
        unsafe { GetNamedPipeServerProcessId(HANDLE(client.as_raw_handle()), &mut server).map_err(os)? };
        // SAFETY: takes a process ID and touches no memory.
        unsafe { AllowSetForegroundWindow(server).map_err(os) }
    }

    pub async fn connect_served_by(endpoint: &str, owner: &UserId) -> io::Result<Connection> {
        let client = ClientOptions::new().open(endpoint)?;
        let mut server = 0u32;
        // SAFETY: the client handle is valid; the server's process ID is written to a local.
        unsafe { GetNamedPipeServerProcessId(HANDLE(client.as_raw_handle()), &mut server).map_err(os)? };
        // SAFETY: the process handle is checked and closed.
        let served_by = unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, server)
                .map_err(|_| denied("the process serving the pipe cannot be checked"))?;
            let user = token_user(process);
            let _ = CloseHandle(process);
            user.map_err(|_| denied("the process serving the pipe cannot be checked"))?
        };
        if !served_by.eq_ignore_ascii_case(owner) {
            return Err(denied("another user serves the pipe"));
        }
        Ok(client)
    }
}
