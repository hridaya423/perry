//! A two-way byte stream to a helper process started through [`ProcessLauncher`].
//!
//! The launcher closes the child's standard input, so the parent listens on a loopback port
//! and the helper connects back. The helper proves it is the child Perry started by sending a
//! random token it received in its environment; the parent accepts one connection and closes
//! the port. When the parent drops the link, the helper sees end of stream and exits; the
//! launcher's process group or job object ends it otherwise.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::child_process::{ChildProcess, LaunchRequest, ProcessLauncher, SignalTarget, StopSignal};

/// The variable that carries `host:port` to the helper.
pub const ENDPOINT_VARIABLE: &str = "PERRY_HELPER_ENDPOINT";
/// The variable that carries the token the helper must send first.
pub const TOKEN_VARIABLE: &str = "PERRY_HELPER_TOKEN";
const TOKEN_BYTES: usize = 32;

/// A running helper and its connected stream. Dropping it closes the stream and ends the
/// helper's whole group.
pub struct HelperLink {
    pub stream: TcpStream,
    child: Box<dyn ChildProcess>,
}

impl HelperLink {
    /// Starts `request` and waits up to `timeout` for the helper to connect back.
    pub fn launch(launcher: &dyn ProcessLauncher, request: &LaunchRequest, timeout: Duration) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let mut token = [0u8; TOKEN_BYTES];
        getrandom::fill(&mut token).map_err(|error| io::Error::other(error.to_string()))?;
        let token = hex(&token);
        let mut request = request.clone();
        request.environment.insert(ENDPOINT_VARIABLE.into(), listener.local_addr()?.to_string());
        request.environment.insert(TOKEN_VARIABLE.into(), token.clone());
        let child = launcher.launch(&request)?;
        let stream = accept(&listener, &token, child.as_ref(), timeout);
        match stream {
            Ok(stream) => Ok(Self { stream, child }),
            Err(error) => {
                end(child.as_ref());
                Err(error)
            }
        }
    }

    pub fn is_running(&self) -> bool {
        self.child.is_running()
    }

    pub fn process_id(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for HelperLink {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        end(self.child.as_ref());
    }
}

fn end(child: &dyn ChildProcess) {
    let target = child.group().map_or(SignalTarget::Process(child.id()), SignalTarget::Group);
    if child.is_running() || child.group_is_running() {
        let _ = child.send(target, StopSignal::Kill);
    }
    let _ = child.wait();
}

fn accept(listener: &TcpListener, token: &str, child: &dyn ChildProcess, timeout: Duration) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(10))))?;
                let mut received = vec![0u8; token.len()];
                if stream.read_exact(&mut received).is_ok() && received == token.as_bytes() {
                    stream.set_read_timeout(None)?;
                    stream.set_nodelay(true)?;
                    return Ok(stream);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                format!("the helper exited with status {status} before it connected"),
            ));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the helper did not connect in time"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// In the helper: connects to the parent named in the environment and sends the token.
pub fn connect_to_parent() -> io::Result<TcpStream> {
    let endpoint = std::env::var(ENDPOINT_VARIABLE)
        .map_err(|_| io::Error::new(io::ErrorKind::NotFound, format!("{ENDPOINT_VARIABLE} is not set")))?;
    let token = std::env::var(TOKEN_VARIABLE)
        .map_err(|_| io::Error::new(io::ErrorKind::NotFound, format!("{TOKEN_VARIABLE} is not set")))?;
    let mut stream = TcpStream::connect(endpoint)?;
    stream.write_all(token.as_bytes())?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// A frame: one kind byte, a little-endian `u32` length, then the payload.
pub fn write_frame(writer: &mut dyn Write, kind: u8, payload: &[u8]) -> io::Result<()> {
    let length = u32::try_from(payload.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    let mut header = [0u8; 5];
    header[0] = kind;
    header[1..].copy_from_slice(&length.to_le_bytes());
    writer.write_all(&header)?;
    writer.write_all(payload)?;
    writer.flush()
}

/// Reads one frame; `None` at a clean end of stream.
pub fn read_frame(reader: &mut dyn Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; 5];
    match reader.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
    let mut payload = vec![0u8; length];
    reader.read_exact(&mut payload)?;
    Ok(Some((header[0], payload)))
}
