use perry_brain::mcp::server::socket_auth;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

fn fail(message: &str) -> ! {
    eprintln!("perry-mcp: {message}");
    std::process::exit(2);
}

async fn pump<R: AsyncRead + Unpin>(mut socket: R, debug: bool) {
    let mut pending: Vec<u8> = Vec::new();
    let mut buffer = vec![0u8; 8192];
    let mut stdout = tokio::io::stdout();
    loop {
        let read = match socket.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        pending.extend_from_slice(&buffer[..read]);
        if debug {
            eprintln!("perry-mcp: ← {read} bytes");
        }
        while let Some(newline) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=newline).collect();
            let _ = stdout.write_all(&line).await;
        }
        let _ = stdout.flush().await;
    }
    std::process::exit(0);
}

async fn bridge<S: AsyncRead + AsyncWrite + Send + 'static>(stream: S, token: &str, debug: bool) {
    let (reader, mut writer) = tokio::io::split(stream);
    let _ = writer.write_all(format!("{{\"token\":\"{token}\"}}\n").as_bytes()).await;
    if debug {
        eprintln!("perry-mcp: sent hello");
    }
    tokio::spawn(pump(reader, debug));
    let mut lines = BufReader::new(tokio::io::stdin());
    let mut line = String::new();
    loop {
        line.clear();
        match lines.read_line(&mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = line.strip_suffix('\n').map(|text| text.strip_suffix('\r').unwrap_or(text)).unwrap_or(&line);
        if debug {
            let preview: String = text.chars().take(120).collect();
            eprintln!("perry-mcp: → {preview}");
        }
        if writer.write_all(format!("{text}\n").as_bytes()).await.is_err() {
            break;
        }
    }
    if debug {
        eprintln!("perry-mcp: stdin closed");
    }
    std::process::exit(0);
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let support = socket_auth::support_directory();
    let socket_path = match std::env::var("PERRY_MCP_SOCKET") {
        Ok(path) => path,
        Err(_) => socket_auth::endpoint(&support).unwrap_or_else(|error| fail(&format!("no socket name ({error})"))),
    };
    let token = std::env::var("PERRY_MCP_TOKEN").ok().or_else(|| {
        std::fs::read_to_string(support.join(socket_auth::TOKEN_FILE_NAME))
            .ok()
            .map(|text| perry_core::text::trim(&text).to_owned())
    });
    let Some(token) = token.filter(|token| !token.is_empty()) else {
        fail("no auth token — Perry's MCP socket needs Perry running once to mint it");
    };
    let debug = std::env::var_os("PERRY_MCP_DEBUG").is_some();
    match perry_platform::owner_socket::connect(&socket_path).await {
        Ok(stream) => bridge(stream, &token, debug).await,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            fail(&format!("not sending the token: {error}"))
        }
        Err(error) => fail(&format!("connect failed — is Perry running? ({})", error.raw_os_error().unwrap_or(0))),
    }
}
