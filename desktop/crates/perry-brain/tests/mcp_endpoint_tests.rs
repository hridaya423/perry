use std::process::Stdio;
use std::time::Duration;

use perry_platform::owner_socket;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

fn bridge(endpoint: &str) -> tokio::process::Child {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_perry-mcp"))
        .env("PERRY_MCP_SOCKET", endpoint)
        .env("PERRY_MCP_TOKEN", "t0k")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

async fn serve_one<S: AsyncRead + AsyncWrite + Unpin>(connection: S) -> String {
    let mut lines = BufReader::new(connection);
    let mut hello = String::new();
    lines.read_line(&mut hello).await.unwrap();
    lines.get_mut().write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n").await.unwrap();
    lines.get_mut().flush().await.unwrap();
    hello
}

async fn bridge_round_trip(mut child: tokio::process::Child) -> String {
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(10), stdout.read_line(&mut line))
        .await
        .expect("the bridge relays")
        .unwrap();
    drop(child.stdin.take());
    line
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    async fn refused(child: tokio::process::Child) -> String {
        let output = tokio::time::timeout(Duration::from_secs(10), child.wait_with_output())
            .await
            .expect("the bridge exits")
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn mode(path: &std::path::Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[tokio::test]
    async fn test_the_bridge_hands_its_token_to_a_socket_of_the_same_user() {
        let root = tempfile::tempdir().unwrap();
        let support = root.path().join("Perry");
        let endpoint = owner_socket::endpoint(&support, "perry-mcp").unwrap();
        assert!(endpoint.ends_with("perry-mcp.sock"));
        let listener = owner_socket::bind(&endpoint).unwrap();
        assert_eq!(mode(&support), 0o700);
        assert_eq!(mode(std::path::Path::new(&endpoint)), 0o600);
        let child = bridge(&endpoint);
        let (connection, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept()).await.unwrap().unwrap();
        assert_eq!(serve_one(connection).await, "{\"token\":\"t0k\"}\n");
        assert_eq!(bridge_round_trip(child).await, "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n");
    }

    #[tokio::test]
    async fn test_a_socket_in_a_folder_other_users_can_write_gets_no_token() {
        let root = tempfile::tempdir().unwrap();
        let support = root.path().join("Perry");
        let endpoint = owner_socket::endpoint(&support, "perry-mcp").unwrap();
        let listener = owner_socket::bind(&endpoint).unwrap();
        std::fs::set_permissions(&support, std::fs::Permissions::from_mode(0o777)).unwrap();
        let stderr = refused(bridge(&endpoint)).await;
        assert!(stderr.contains("not sending the token"), "{stderr}");
        assert!(
            tokio::time::timeout(Duration::from_millis(300), listener.accept()).await.is_err(),
            "the bridge connected"
        );
        assert_eq!(owner_socket::bind(&endpoint).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[tokio::test]
    async fn test_a_socket_served_by_another_user_gets_no_connection() {
        let root = tempfile::tempdir().unwrap();
        let endpoint = owner_socket::endpoint(&root.path().join("Perry"), "perry-mcp").unwrap();
        let _listener = owner_socket::bind(&endpoint).unwrap();
        let other = owner_socket::current_user().unwrap() + 1;
        let error = owner_socket::connect_served_by(&endpoint, &other).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(owner_socket::connect(&endpoint).await.is_ok());
    }

    #[tokio::test]
    async fn test_binding_replaces_a_stale_socket_but_not_a_file() {
        let root = tempfile::tempdir().unwrap();
        let endpoint = owner_socket::endpoint(&root.path().join("Perry"), "perry-mcp").unwrap();
        drop(owner_socket::bind(&endpoint).unwrap());
        let listener = owner_socket::bind(&endpoint).unwrap();
        drop(listener);
        std::fs::remove_file(&endpoint).unwrap();
        std::fs::write(&endpoint, b"not a socket").unwrap();
        assert_eq!(owner_socket::bind(&endpoint).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&endpoint).unwrap(), b"not a socket");
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    fn unique_endpoint() -> String {
        owner_socket::endpoint(std::path::Path::new(""), &format!("perry-mcp-test-{}", uuid::Uuid::new_v4())).unwrap()
    }

    #[tokio::test]
    async fn test_the_pipe_is_named_for_the_user_and_session_and_grants_only_that_user() {
        let user = owner_socket::current_user().unwrap();
        assert!(user.starts_with("S-1-5-"), "{user}");
        let endpoint = unique_endpoint();
        assert!(endpoint.starts_with(r"\\.\pipe\perry-mcp-test-"));
        assert!(endpoint.contains(&format!("-{user}-")), "{endpoint}");
        let server = owner_socket::create_server(&endpoint, true).unwrap();
        assert_eq!(owner_socket::dacl_text(&server).unwrap(), format!("D:P(A;;FA;;;{user})"));
    }

    #[tokio::test]
    async fn test_a_pipe_someone_created_first_is_not_joined() {
        let endpoint = unique_endpoint();
        let _squatter = owner_socket::create_server(&endpoint, true).unwrap();
        assert!(owner_socket::create_server(&endpoint, true).is_err());
    }

    #[tokio::test]
    async fn test_the_bridge_hands_its_token_to_a_pipe_of_the_same_user() {
        let endpoint = unique_endpoint();
        let server = owner_socket::create_server(&endpoint, true).unwrap();
        let child = bridge(&endpoint);
        tokio::time::timeout(Duration::from_secs(10), server.connect()).await.unwrap().unwrap();
        assert_eq!(serve_one(server).await, "{\"token\":\"t0k\"}\n");
        assert_eq!(bridge_round_trip(child).await, "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n");
    }

    #[tokio::test]
    async fn test_a_pipe_served_by_another_user_gets_no_token() {
        let endpoint = unique_endpoint();
        let server = owner_socket::create_server(&endpoint, true).unwrap();
        let accepting = tokio::spawn(async move {
            server.connect().await.unwrap();
            server
        });
        let error = owner_socket::connect_served_by(&endpoint, &"S-1-5-18".to_owned()).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        let server = accepting.await.unwrap();
        let mut lines = BufReader::new(server);
        let mut received = String::new();
        let read = tokio::time::timeout(Duration::from_secs(2), lines.read_line(&mut received)).await;
        assert!(matches!(read, Ok(Ok(0)) | Ok(Err(_)) | Err(_)), "data reached a server of another user: {received:?}");
        assert!(received.is_empty());
    }

    #[tokio::test]
    async fn test_clients_on_other_machines_are_refused() {
        let control = format!(r"\\.\pipe\perry-mcp-test-remote-control-{}", uuid::Uuid::new_v4());
        let _open = tokio::net::windows::named_pipe::ServerOptions::new()
            .reject_remote_clients(false)
            .create(&control)
            .unwrap();
        let through_network = |name: &str| name.replacen(r"\\.\", r"\\localhost\", 1);
        assert!(
            tokio::net::windows::named_pipe::ClientOptions::new().open(through_network(&control)).is_ok(),
            "the loopback network path to pipes is unavailable, so remote rejection cannot be shown"
        );
        let endpoint = unique_endpoint();
        let _server = owner_socket::create_server(&endpoint, true).unwrap();
        let remote = tokio::net::windows::named_pipe::ClientOptions::new().open(through_network(&endpoint));
        assert!(remote.is_err(), "a network client reached Perry's pipe");
    }
}
