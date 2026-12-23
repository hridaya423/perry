//! One Perry per user session.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::owner_socket;
use crate::service::{Events, ServiceError, ServiceResult};

pub enum Instance {
    /// This process is the only one. It receives the arguments later launches forward.
    Primary(Events<Vec<String>>),
    /// Another Perry runs; this process's arguments went to it and this process should exit.
    Forwarded,
}

pub trait SingleInstance: Send + Sync {
    fn acquire(&self, arguments: Vec<String>) -> ServiceResult<Instance>;
}

/// The largest forwarded message, in bytes; a longer one is dropped unread.
pub const MAX_MESSAGE: u64 = 64 * 1024;

const FORWARD_PATIENCE: Duration = Duration::from_secs(3);

/// One primary per user and session. The first process takes the endpoint (Windows: the
/// first instance of a pipe named for the user's SID and session, owner-only DACL; Linux: an
/// exclusive `flock` on `<support>/perry-instance.lock`, then a mode `0600` socket beside it) and
/// receives each later launch's arguments as one JSON line, at most `MAX_MESSAGE` bytes. A later
/// launch connects only to an endpoint the same user serves, so another user's process can
/// neither receive the arguments nor pose as Perry. The primary listens on a thread of its own
/// until the receiver is dropped.
#[derive(Debug, Clone)]
pub struct SystemSingleInstance {
    endpoint: String,
    #[cfg(unix)]
    lock: std::path::PathBuf,
}

impl SystemSingleInstance {
    pub fn new(support_directory: &Path) -> io::Result<Self> {
        Self::named(support_directory, "perry-instance")
    }

    fn named(support_directory: &Path, base: &str) -> io::Result<Self> {
        Ok(Self {
            endpoint: owner_socket::endpoint(support_directory, base)?,
            #[cfg(unix)]
            lock: support_directory.join(format!("{base}.lock")),
        })
    }
}

impl SingleInstance for SystemSingleInstance {
    fn acquire(&self, arguments: Vec<String>) -> ServiceResult<Instance> {
        let (sender, receiver) = unbounded_channel();
        if serve(self.clone(), sender).map_err(|error| failed(&self.endpoint, error))? {
            return Ok(Instance::Primary(receiver));
        }
        let endpoint = self.endpoint.clone();
        on_own_runtime(move |runtime| runtime.block_on(forward(&endpoint, &arguments)))
            .map_err(|error| failed(&self.endpoint, error))?;
        Ok(Instance::Forwarded)
    }
}

fn failed(endpoint: &str, error: io::Error) -> ServiceError {
    match error.kind() {
        io::ErrorKind::PermissionDenied => ServiceError::Denied(format!("{endpoint}: {error}")),
        _ => ServiceError::Failed(format!("{endpoint}: {error}")),
    }
}

fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread().enable_io().build()
}

fn on_own_runtime<T: Send + 'static>(
    work: impl FnOnce(&tokio::runtime::Runtime) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    std::thread::spawn(move || work(&runtime()?)).join().map_err(|_| io::Error::other("the forwarding thread panicked"))?
}

async fn forward(endpoint: &str, arguments: &[String]) -> io::Result<()> {
    let deadline = Instant::now() + FORWARD_PATIENCE;
    let connection = loop {
        match owner_socket::connect(endpoint).await {
            Ok(connection) => break connection,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied || Instant::now() >= deadline => {
                return Err(error);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    #[cfg(windows)]
    if let Err(error) = owner_socket::allow_server_foreground(&connection) {
        crate::log::warning(
            "ai.perry.platform",
            "single-instance",
            &format!("the running Perry may open behind other windows: {error}"),
        );
    }
    send_arguments(connection, arguments).await
}

pub(crate) async fn send_arguments(connection: impl AsyncRead + AsyncWrite + Unpin, arguments: &[String]) -> io::Result<()> {
    let mut connection = BufReader::new(connection);
    let mut line = serde_json::to_string(arguments).map_err(io::Error::other)?;
    line.push('\n');
    connection.get_mut().write_all(line.as_bytes()).await?;
    connection.get_mut().flush().await?;
    let mut reply = String::new();
    connection.read_line(&mut reply).await?;
    if reply.trim_end() == "ok" { Ok(()) } else { Err(io::Error::other("the running Perry did not take the arguments")) }
}

pub(crate) async fn receive_arguments(connection: impl AsyncRead + AsyncWrite + Unpin) -> Option<Vec<String>> {
    let mut reader = BufReader::new(connection).take(MAX_MESSAGE + 1);
    let mut line = String::new();
    reader.read_line(&mut line).await.ok()?;
    if line.len() as u64 > MAX_MESSAGE || !line.ends_with('\n') {
        return None;
    }
    let arguments: Vec<String> = serde_json::from_str(&line).ok()?;
    let mut connection = reader.into_inner().into_inner();
    connection.write_all(b"ok\n").await.ok()?;
    let _ = connection.flush().await;
    Some(arguments)
}

fn serve(instance: SystemSingleInstance, sender: UnboundedSender<Vec<String>>) -> io::Result<bool> {
    let (ready, started) = std::sync::mpsc::channel::<io::Result<bool>>();
    std::thread::Builder::new().name("perry-single-instance".into()).spawn(move || {
        let runtime = match runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        runtime.block_on(async move {
            let listener = match imp::try_primary(&instance) {
                Ok(Some(listener)) => listener,
                Ok(None) => {
                    let _ = ready.send(Ok(false));
                    return;
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            let _ = ready.send(Ok(true));
            imp::accept_loop(&instance.endpoint, listener, sender).await;
        });
    })?;
    started.recv().map_err(|_| io::Error::other("the single-instance thread ended"))?
}

#[cfg(unix)]
mod imp {
    use std::fs::File;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    use super::*;

    pub struct Primary(tokio::net::UnixListener, File);

    pub fn try_primary(instance: &SystemSingleInstance) -> io::Result<Option<Primary>> {
        if let Some(directory) = instance.lock.parent()
            && !directory.exists()
        {
            std::fs::create_dir_all(directory)?;
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;
        }
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&instance.lock)?;
        match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(Primary(owner_socket::bind(&instance.endpoint)?, file))),
            Err(rustix::io::Errno::WOULDBLOCK) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn accept_loop(_endpoint: &str, Primary(listener, _lock): Primary, sender: UnboundedSender<Vec<String>>) {
        loop {
            tokio::select! {
                () = sender.closed() => return,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { return };
                    if let Some(arguments) = receive_arguments(stream).await
                        && sender.send(arguments).is_err()
                    {
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use tokio::net::windows::named_pipe::NamedPipeServer;

    use super::*;

    pub struct Primary(NamedPipeServer);

    pub fn try_primary(instance: &SystemSingleInstance) -> io::Result<Option<Primary>> {
        match owner_socket::create_server(&instance.endpoint, true) {
            Ok(server) => Ok(Some(Primary(server))),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn accept_loop(endpoint: &str, Primary(mut server): Primary, sender: UnboundedSender<Vec<String>>) {
        loop {
            tokio::select! {
                () = sender.closed() => return,
                connected = server.connect() => {
                    if connected.is_err() {
                        return;
                    }
                    let Ok(next) = owner_socket::create_server(endpoint, false) else { return };
                    let connection = std::mem::replace(&mut server, next);
                    if let Some(arguments) = receive_arguments(connection).await
                        && sender.send(arguments).is_err()
                    {
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(directory: &Path) -> SystemSingleInstance {
        SystemSingleInstance::named(&directory.join("Perry"), &format!("perry-instance-test-{}", uuid::Uuid::new_v4())).unwrap()
    }

    #[test]
    fn the_first_launch_is_primary_and_later_launches_forward_their_arguments() {
        let directory = tempfile::tempdir().unwrap();
        let instance = instance(directory.path());
        let Instance::Primary(mut forwarded) = instance.acquire(vec!["first".into()]).unwrap() else {
            panic!("the first launch must be primary");
        };
        let link = vec!["dev.perry.perry://open?x=1".to_owned()];
        assert!(matches!(instance.acquire(link.clone()).unwrap(), Instance::Forwarded));
        assert!(matches!(instance.acquire(vec![]).unwrap(), Instance::Forwarded));
        assert_eq!(forwarded.blocking_recv().unwrap(), link);
        assert_eq!(forwarded.blocking_recv().unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_new_primary_takes_over_once_the_old_one_is_gone() {
        let directory = tempfile::tempdir().unwrap();
        let instance = instance(directory.path());
        let Instance::Primary(first) = instance.acquire(vec![]).unwrap() else { panic!("expected primary") };
        drop(first);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match instance.acquire(vec![]) {
                Ok(Instance::Primary(_)) => break,
                _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                _ => panic!("no new primary after the old one ended"),
            }
        }
    }

    #[tokio::test]
    async fn oversized_and_malformed_messages_are_dropped() {
        for message in [vec![b'a'; MAX_MESSAGE as usize + 10], b"not json\n".to_vec(), b"[\"no newline\"]".to_vec()] {
            let (mut client, server) = tokio::io::duplex(256 * 1024);
            client.write_all(&message).await.unwrap();
            client.shutdown().await.unwrap();
            assert_eq!(receive_arguments(server).await, None);
        }
        let at_limit = |total: usize| format!("[\"{}\"]\n", "a".repeat(total - 5)).into_bytes();
        for (message, accepted) in [(at_limit(MAX_MESSAGE as usize), true), (at_limit(MAX_MESSAGE as usize + 1), false)] {
            let (mut client, server) = tokio::io::duplex(256 * 1024);
            client.write_all(&message).await.unwrap();
            assert_eq!(receive_arguments(server).await.is_some(), accepted, "{} bytes", message.len());
        }
        let (client, server) = tokio::io::duplex(1024);
        let arguments = vec!["a".to_owned(), "b c".to_owned()];
        let sent = arguments.clone();
        let sending = tokio::spawn(async move { send_arguments(client, &sent).await });
        assert_eq!(receive_arguments(server).await, Some(arguments));
        sending.await.unwrap().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_launch_never_forwards_through_a_folder_other_users_can_write() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let support = directory.path().join("Perry");
        let instance = SystemSingleInstance::named(&support, &format!("perry-instance-test-{}", uuid::Uuid::new_v4())).unwrap();
        let Instance::Primary(_forwarded) = instance.acquire(vec![]).unwrap() else { panic!("expected primary") };
        std::fs::set_permissions(&support, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(instance.acquire(vec!["secret".into()]), Err(ServiceError::Denied(_))));
    }
}
