//! The local MCP socket: a named pipe on Windows, a Unix socket elsewhere.

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::service::{Events, ServiceError, ServiceResult};

pub trait LocalConnection: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> LocalConnection for T {}

pub trait LocalSocket: Send + Sync {
    fn listen(&self, name: &str) -> ServiceResult<Events<Box<dyn LocalConnection>>>;
}

/// Listens on an endpoint from `owner_socket::endpoint`, so only the current user can connect:
/// on Windows a pipe named for the user's SID and session with an owner-only DACL, created as the
/// first instance so a pipe someone else made first is never joined; on Unix a mode `0600` socket
/// in a folder no other user can write, guarded by an exclusive `flock` on `<socket>.lock`. An
/// endpoint another live listener holds is refused rather than taken over. Must be called inside a Tokio runtime; the listener closes when the receiver
/// is dropped.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemLocalSocket;

impl LocalSocket for SystemLocalSocket {
    fn listen(&self, name: &str) -> ServiceResult<Events<Box<dyn LocalConnection>>> {
        let (sender, receiver) = unbounded_channel();
        imp::listen(name, sender)?;
        Ok(receiver)
    }
}

fn failed(name: &str, error: std::io::Error) -> ServiceError {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => ServiceError::Denied(format!("{name}: {error}")),
        _ => ServiceError::Failed(format!("{name}: {error}")),
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use crate::owner_socket;

    fn hold(name: &str) -> std::io::Result<std::fs::File> {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let path = std::path::Path::new(name);
        if let Some(directory) = path.parent()
            && !directory.exists()
        {
            std::fs::create_dir_all(directory)?;
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(format!("{name}.lock"))?;
        match rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(lock),
            Err(rustix::io::Errno::WOULDBLOCK) => {
                Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another listener holds the endpoint"))
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn listen(name: &str, sender: UnboundedSender<Box<dyn LocalConnection>>) -> ServiceResult<()> {
        let lock = hold(name).map_err(|error| failed(name, error))?;
        let listener = owner_socket::bind(name).map_err(|error| failed(name, error))?;
        tokio::spawn(async move {
            let _lock = lock;
            loop {
                tokio::select! {
                    () = sender.closed() => return,
                    accepted = listener.accept() => match accepted {
                        Ok((stream, _)) => {
                            if sender.send(Box::new(stream)).is_err() {
                                return;
                            }
                        }
                        Err(_) => return,
                    },
                }
            }
        });
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::owner_socket;

    pub fn listen(name: &str, sender: UnboundedSender<Box<dyn LocalConnection>>) -> ServiceResult<()> {
        let mut server = owner_socket::create_server(name, true).map_err(|error| failed(name, error))?;
        let name = name.to_owned();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = sender.closed() => return,
                    connected = server.connect() => {
                        if connected.is_err() {
                            return;
                        }
                        let Ok(next) = owner_socket::create_server(&name, false) else { return };
                        let connection = std::mem::replace(&mut server, next);
                        if sender.send(Box::new(connection)).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::owner_socket;

    fn endpoint(directory: &std::path::Path) -> String {
        owner_socket::endpoint(&directory.join("Perry"), &format!("perry-test-{}", uuid::Uuid::new_v4())).unwrap()
    }

    #[tokio::test]
    async fn a_client_of_the_same_user_reaches_the_listener_and_a_second_listener_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let name = endpoint(directory.path());
        let mut connections = SystemLocalSocket.listen(&name).unwrap();
        assert!(matches!(SystemLocalSocket.listen(&name), Err(ServiceError::Failed(_) | ServiceError::Denied(_))));
        for message in [b"first".as_slice(), b"second".as_slice()] {
            let mut client = owner_socket::connect(&name).await.unwrap();
            client.write_all(message).await.unwrap();
            let mut server = connections.recv().await.unwrap();
            let mut received = vec![0u8; message.len()];
            server.read_exact(&mut received).await.unwrap();
            assert_eq!(received, message);
            server.write_all(b"ok").await.unwrap();
            let mut reply = [0u8; 2];
            client.read_exact(&mut reply).await.unwrap();
            assert_eq!(&reply, b"ok");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_socket_is_owner_only_and_a_shared_folder_is_refused() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let name = endpoint(directory.path());
        let _connections = SystemLocalSocket.listen(&name).unwrap();
        assert_eq!(std::fs::metadata(&name).unwrap().permissions().mode() & 0o777, 0o600);

        let shared = directory.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
        let exposed = shared.join("perry.sock").to_string_lossy().into_owned();
        assert!(matches!(SystemLocalSocket.listen(&exposed), Err(ServiceError::Denied(_))));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_stale_socket_is_replaced_once_its_listener_is_gone() {
        let directory = tempfile::tempdir().unwrap();
        let name = endpoint(directory.path());
        let connections = SystemLocalSocket.listen(&name).unwrap();
        drop(connections);
        for _ in 0..100 {
            if std::os::unix::net::UnixStream::connect(&name).is_err() {
                break;
            }
            tokio::task::yield_now().await;
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _again = SystemLocalSocket.listen(&name).unwrap();
        assert!(owner_socket::connect(&name).await.is_ok());
    }
}
