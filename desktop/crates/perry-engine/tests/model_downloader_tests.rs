mod brain_support;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use perry_engine::brain::local::downloader::{DownloadError, ModelDownloader, ModelFile};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
struct Request {
    target: String,
    range: Option<String>,
}

struct StubServer {
    body: Mutex<Vec<u8>>,
    honours_range: AtomicBool,
    tree: Mutex<Vec<u8>>,
    requests: Mutex<Vec<Request>>,
}

impl StubServer {
    fn start(body: Vec<u8>) -> (Arc<Self>, String) {
        let server = Arc::new(Self {
            body: Mutex::new(body),
            honours_range: AtomicBool::new(true),
            tree: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let handler = Arc::downgrade(&server);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let Some(server) = handler.upgrade() else { return };
                server.answer(&mut stream);
            }
        });
        (server, host)
    }

    fn answer(&self, stream: &mut std::net::TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let target = line.split_whitespace().nth(1).unwrap_or_default().to_owned();
        let mut range = None;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':')
                && name.eq_ignore_ascii_case("range")
            {
                range = Some(value.trim().to_owned());
            }
        }
        self.requests.lock().unwrap().push(Request { target: target.clone(), range: range.clone() });
        let body = self.body.lock().unwrap().clone();
        let (status, data) = if target.starts_with("/api/models/") {
            (200, self.tree.lock().unwrap().clone())
        } else if self.honours_range.load(Ordering::SeqCst)
            && let Some(start) = range
                .as_deref()
                .and_then(|range| range.strip_prefix("bytes="))
                .and_then(|range| range.strip_suffix('-'))
                .and_then(|start| start.parse::<usize>().ok())
        {
            (206, body[start..].to_vec())
        } else {
            (200, body)
        };
        let reason = if status == 206 { "Partial Content" } else { "OK" };
        let head = format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len());
        let _ = stream.write_all(head.as_bytes());
        let (first, second) = data.split_at(data.len() / 2);
        let _ = stream.write_all(first);
        let _ = stream.flush();
        let _ = stream.write_all(second);
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

fn body() -> Vec<u8> {
    (0..10_000u32).map(|index| (index % 251) as u8).collect()
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn file() -> ModelFile {
    let body = body();
    ModelFile {
        repo: "unsloth/Qwen".into(),
        path: "sub/model.gguf".into(),
        revision: "main".into(),
        size: body.len() as i64,
        sha256: hex(&body),
    }
}

struct Fixture {
    server: Arc<StubServer>,
    downloader: ModelDownloader,
    _parent: tempfile::TempDir,
    directory: std::path::PathBuf,
}

fn fixture() -> Fixture {
    let (server, host) = StubServer::start(body());
    let downloader = ModelDownloader { host, free_space: Arc::new(|_| Some(100 << 30)), ..ModelDownloader::default() };
    let parent = brain_support::temp_dir();
    let directory = parent.path().join(uuid::Uuid::new_v4().to_string());
    Fixture { server, downloader, _parent: parent, directory }
}

fn ignore_progress() -> perry_engine::brain::local::downloader::Progress {
    Arc::new(|_, _| {})
}

fn write_part(directory: &Path) {
    std::fs::create_dir_all(directory).unwrap();
    std::fs::write(directory.join("model.gguf.part"), &body()[..4_000]).unwrap();
}

#[tokio::test]
async fn test_the_tree_listing_supplies_size_and_checksum() {
    let fixture = fixture();
    *fixture.server.tree.lock().unwrap() = br#"[{"type":"file","path":"README.md","size":12},{"type":"file","path":"sub/model.gguf","size":10000,"lfs":{"oid":"abc","size":10000,"pointerSize":134}}]"#.to_vec();
    let files = fixture.downloader.files("unsloth/Qwen", "main", &["sub/model.gguf".into()]).await.unwrap();
    assert_eq!(
        files,
        [ModelFile {
            repo: "unsloth/Qwen".into(),
            path: "sub/model.gguf".into(),
            revision: "main".into(),
            size: 10000,
            sha256: "abc".into(),
        }]
    );
    assert_eq!(
        fixture.server.requests().first().map(|request| request.target.clone()).as_deref(),
        Some("/api/models/unsloth/Qwen/tree/main?recursive=true")
    );
    assert_eq!(
        ModelDownloader::default().tree_url("unsloth/Qwen", "main"),
        "https://huggingface.co/api/models/unsloth/Qwen/tree/main?recursive=true"
    );
    match fixture.downloader.files("unsloth/Qwen", "main", &["README.md".into()]).await {
        Ok(_) => panic!("A file without a checksum was accepted"),
        Err(error) => assert_eq!(error, DownloadError::NotInRepository("README.md".into())),
    }
}

#[tokio::test]
async fn test_a_fresh_download_is_verified_and_reports_full_progress() {
    let fixture = fixture();
    let seen: Arc<Mutex<Vec<i64>>> = Arc::default();
    let recorder = seen.clone();
    let paths = fixture
        .downloader
        .download(&[file()], &fixture.directory, Arc::new(move |received, _| recorder.lock().unwrap().push(received)))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&paths[0]).unwrap(), body());
    assert_eq!(paths[0].file_name().unwrap(), "model.gguf");
    assert_eq!(seen.lock().unwrap().last().copied(), Some(body().len() as i64));
    assert_eq!(fixture.server.requests().first().and_then(|request| request.range.clone()), None);
    assert!(!fixture.directory.join("model.gguf.part").exists());
}

#[tokio::test]
async fn test_an_interrupted_download_resumes_from_the_part_file() {
    let fixture = fixture();
    write_part(&fixture.directory);
    let paths = fixture.downloader.download(&[file()], &fixture.directory, ignore_progress()).await.unwrap();
    assert_eq!(
        fixture.server.requests().first().and_then(|request| request.range.clone()).as_deref(),
        Some("bytes=4000-")
    );
    assert_eq!(std::fs::read(&paths[0]).unwrap(), body());
}

#[tokio::test]
async fn test_a_server_that_ignores_the_range_restarts_the_file() {
    let fixture = fixture();
    fixture.server.honours_range.store(false, Ordering::SeqCst);
    write_part(&fixture.directory);
    let paths = fixture.downloader.download(&[file()], &fixture.directory, ignore_progress()).await.unwrap();
    assert_eq!(std::fs::read(&paths[0]).unwrap(), body());
}

#[tokio::test]
async fn test_a_checksum_mismatch_rejects_the_file() {
    let fixture = fixture();
    let mut corrupt = body();
    corrupt[10] ^= 0xFF;
    *fixture.server.body.lock().unwrap() = corrupt;
    match fixture.downloader.download(&[file()], &fixture.directory, ignore_progress()).await {
        Ok(_) => panic!("A corrupt file was accepted"),
        Err(error) => assert_eq!(error, DownloadError::ChecksumMismatch("sub/model.gguf".into())),
    }
    assert_eq!(std::fs::read_dir(&fixture.directory).unwrap().count(), 0);
}

#[tokio::test]
async fn test_too_little_free_space_stops_before_any_request() {
    let mut fixture = fixture();
    fixture.downloader.free_space = Arc::new(|_| Some(1 << 30));
    match fixture.downloader.download(&[file()], &fixture.directory, ignore_progress()).await {
        Ok(_) => panic!("The download started without room"),
        Err(error) => assert_eq!(
            error,
            DownloadError::NotEnoughSpace { needed: 10_000 + ModelDownloader::HEADROOM, available: 1 << 30 }
        ),
    }
    assert!(fixture.server.requests().is_empty());
}

#[tokio::test]
async fn test_a_complete_file_is_not_fetched_again() {
    let mut fixture = fixture();
    fixture.downloader.download(&[file()], &fixture.directory, ignore_progress()).await.unwrap();
    fixture.server.requests.lock().unwrap().clear();
    fixture.downloader.free_space = Arc::new(|_| Some(0));
    fixture.downloader.download(&[file()], &fixture.directory, ignore_progress()).await.unwrap();
    assert!(fixture.server.requests().is_empty());
}
