mod brain_support;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;

use perry_brain::model_fit::ModelRung;
use perry_contract::state::brain::{CodexDownload, LocalPhase, ModelChoice, SetupState};
use perry_engine::brain::controller::BrainController;
use perry_engine::brain::local::brain::{EngineSource, LocalBrain};
use perry_engine::brain::local::downloader::{DownloadError, ModelDownloader};
use perry_engine::brain::local::engine::binary_name;
use perry_engine::brain::runtime_install::{
    InstallError, PinnedArchive, RuntimeInstaller, codex_program, codex_program_name, stays_inside,
};
use perry_engine::brain::runtimes::{
    CODEX_RUNTIME_VERSION, RuntimeSetupRecord, RuntimeSetupSnapshot, codex_executable,
};
use sha2::{Digest, Sha256};
use url::Url;

struct Server {
    routes: Mutex<HashMap<String, Vec<u8>>>,
    cut_after: Mutex<Option<usize>>,
    requests: Mutex<Vec<(String, Option<String>)>>,
}

impl Server {
    fn start() -> (Arc<Self>, String) {
        let server =
            Arc::new(Self { routes: Mutex::default(), cut_after: Mutex::default(), requests: Mutex::default() });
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

    fn serve(&self, path: &str, body: Vec<u8>) {
        self.routes.lock().unwrap().insert(path.into(), body);
    }

    fn requests(&self) -> Vec<(String, Option<String>)> {
        self.requests.lock().unwrap().clone()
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
        self.requests.lock().unwrap().push((target.clone(), range.clone()));
        let path = target.split('?').next().unwrap_or_default();
        let Some(body) = self.routes.lock().unwrap().get(path).cloned() else {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        let start = range
            .as_deref()
            .and_then(|range| range.strip_prefix("bytes="))
            .and_then(|range| range.strip_suffix('-'))
            .and_then(|start| start.parse::<usize>().ok());
        let (status, data) = match start {
            Some(start) => ("206 Partial Content", body[start..].to_vec()),
            None => ("200 OK", body),
        };
        let sent = match self.cut_after.lock().unwrap().take() {
            Some(cut) => &data[..cut],
            None => &data[..],
        };
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len());
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(sent);
    }
}

enum Entry<'a> {
    File(&'a str, &'a [u8]),
    #[cfg(unix)]
    Link(&'a str, &'a str),
}

fn tar(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        let (name, kind, data, link): (&str, u8, &[u8], &str) = match entry {
            Entry::File(name, data) => (*name, b'0', *data, ""),
            #[cfg(unix)]
            Entry::Link(name, target) => (*name, b'2', &[] as &[u8], *target),
        };
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000755\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = kind;
        header[157..157 + link.len()].copy_from_slice(link.as_bytes());
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.extend_from_slice(&[0u8; 1024]);
    out
}

fn hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Engine,
    Codex,
}

const KINDS: [Kind; 2] = [Kind::Engine, Kind::Codex];

impl Kind {
    fn version(self) -> &'static str {
        match self {
            Kind::Engine => "b11927",
            Kind::Codex => CODEX_RUNTIME_VERSION,
        }
    }

    fn root(self, data: &Path) -> std::path::PathBuf {
        data.join(match self {
            Kind::Engine => "Engine",
            Kind::Codex => "Codex",
        })
    }

    fn folder(self) -> &'static str {
        match self {
            Kind::Engine => "llama-b11927/",
            Kind::Codex => "",
        }
    }

    fn entry_name(self) -> &'static str {
        match self {
            Kind::Engine => binary_name(),
            Kind::Codex if cfg!(windows) => "codex-x86_64-pc-windows-msvc.exe",
            Kind::Codex => "codex-x86_64-unknown-linux-musl",
        }
    }

    fn entry(self) -> String {
        format!("{}{}", self.folder(), self.entry_name())
    }

    fn program(self) -> &'static str {
        match self {
            Kind::Engine => binary_name(),
            Kind::Codex => codex_program_name(),
        }
    }

    fn good_archive(self) -> Vec<u8> {
        let entry = self.entry();
        let license = format!("{}LICENSE", self.folder());
        tar(&[Entry::File(&entry, PROGRAM), Entry::File(&license, b"MIT")])
    }

    fn installer(self, host: &str, data: &Path, archive: &[u8]) -> RuntimeInstaller {
        RuntimeInstaller {
            archive: PinnedArchive {
                version: self.version().into(),
                asset: "runtime.tar".into(),
                url: format!("{host}/runtime.tar"),
                sha256: hex(archive),
                entry: self.entry_name().into(),
                entry_sha256: matches!(self, Kind::Codex).then(|| hex(PROGRAM)),
            },
            root: self.root(data),
            program: self.program().into(),
            downloader: ModelDownloader { free_space: Arc::new(|_| None), ..ModelDownloader::default() },
        }
    }

    fn leftovers(self, data: &Path) -> Vec<String> {
        std::fs::read_dir(self.root(data))
            .map(|entries| entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default()
    }
}

const PROGRAM: &[u8] = b"#!/bin/sh\nexit 0\n";

fn good_archive() -> Vec<u8> {
    Kind::Engine.good_archive()
}

fn installer(host: &str, root: &Path, archive: &[u8]) -> RuntimeInstaller {
    Kind::Engine.installer(host, root, archive)
}

#[tokio::test]
async fn test_the_pinned_archive_unpacks_into_the_data_folder_and_reports_progress() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let (server, host) = Server::start();
        let archive = kind.good_archive();
        server.serve("/runtime.tar", archive.clone());
        let installer = kind.installer(&host, directory.path(), &archive);
        let seen = Mutex::new(Vec::new());
        let program = installer.install(|received, total| seen.lock().unwrap().push((received, total))).await.unwrap();
        assert_eq!(program, kind.root(directory.path()).join(kind.version()).join(kind.program()), "{kind:?}");
        assert_eq!(installer.installed(), Some(program.clone()), "{kind:?}");
        assert_eq!(std::fs::read(&program).unwrap(), PROGRAM, "{kind:?}");
        assert_eq!(seen.lock().unwrap().last().copied(), Some((archive.len() as i64, archive.len() as i64)));
        assert_eq!(kind.leftovers(directory.path()), [kind.version()], "{kind:?}");
    }
}

#[tokio::test]
async fn test_an_archive_already_downloaded_still_reports_its_size_before_unpacking() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let archive = kind.good_archive();
        let installer = kind.installer("http://127.0.0.1:9", directory.path(), &archive);
        std::fs::create_dir_all(&installer.root).unwrap();
        std::fs::write(installer.root.join(&installer.archive.asset), &archive).unwrap();
        let seen = Mutex::new(Vec::new());
        installer.install(|received, total| seen.lock().unwrap().push((received, total))).await.unwrap();
        let size = archive.len() as i64;
        assert_eq!(*seen.lock().unwrap(), [(size, size)], "{kind:?}");
    }
}

#[tokio::test]
async fn test_an_install_dropped_while_unpacking_does_not_spoil_the_next_one() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let archive = kind.good_archive();
        let installer = kind.installer("http://127.0.0.1:9", directory.path(), &archive);
        std::fs::create_dir_all(&installer.root).unwrap();
        std::fs::write(installer.root.join(&installer.archive.asset), &archive).unwrap();
        {
            let mut dropped = std::pin::pin!(installer.install(|_, _| {}));
            assert!(futures::poll!(dropped.as_mut()).is_pending(), "{kind:?}");
        }
        let program = installer.install(|_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), PROGRAM, "{kind:?}");
        assert_eq!(kind.leftovers(directory.path()), [kind.version()], "{kind:?}");
    }
}

#[tokio::test]
async fn test_a_hash_mismatch_is_refused_and_nothing_is_kept() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let (server, host) = Server::start();
        let archive = kind.good_archive();
        let mut tampered = archive.clone();
        tampered[600] ^= 0xFF;
        server.serve("/runtime.tar", tampered);
        let installer = kind.installer(&host, directory.path(), &archive);
        match installer.install(|_, _| {}).await {
            Err(InstallError::Download(DownloadError::ChecksumMismatch(_))) => {}
            other => panic!("{kind:?}: a tampered archive was not refused: {other:?}"),
        }
        assert_eq!(installer.installed(), None);
        assert!(kind.leftovers(directory.path()).is_empty(), "{kind:?}");
    }
}

#[tokio::test]
async fn test_a_codex_program_that_is_not_the_pinned_build_is_refused() {
    let directory = brain_support::temp_dir();
    let (server, host) = Server::start();
    let entry = Kind::Codex.entry();
    let archive = tar(&[Entry::File(&entry, b"#!/bin/sh\necho other\n")]);
    server.serve("/runtime.tar", archive.clone());
    let installer = Kind::Codex.installer(&host, directory.path(), &archive);
    match installer.install(|_, _| {}).await {
        Err(InstallError::ProgramMismatch) => {}
        other => panic!("A Codex that is not the pinned build was installed: {other:?}"),
    }
    assert_eq!(installer.installed(), None);
    assert!(!Kind::Codex.leftovers(directory.path()).iter().any(|name| name == CODEX_RUNTIME_VERSION));
    assert!(codex_executable(Some(directory.path()), None).is_err());
}

#[tokio::test]
async fn test_an_entry_that_leaves_the_folder_is_refused_before_unpacking() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let (server, host) = Server::start();
        let entry = kind.entry();
        let escaping = format!("{}../../escaped", kind.folder());
        let archive = tar(&[Entry::File(&entry, PROGRAM), Entry::File(&escaping, b"x")]);
        server.serve("/runtime.tar", archive.clone());
        let installer = kind.installer(&host, directory.path(), &archive);
        match installer.install(|_, _| {}).await {
            Err(InstallError::UnsafeArchive(name)) => assert!(name.contains("escaped"), "{name}"),
            other => panic!("{kind:?}: an escaping entry was not refused: {other:?}"),
        }
        assert!(!directory.path().join("escaped").exists());
        assert_eq!(installer.installed(), None);
        assert!(
            !kind.leftovers(directory.path()).iter().any(|name| name.ends_with(".unpacking") || name == kind.version())
        );
    }
}

#[test]
fn test_entry_names_must_stay_inside() {
    assert!(stays_inside("llama-b11927/libllama.so.0"));
    assert!(stays_inside("./llama-server.exe"));
    assert!(!stays_inside("/etc/passwd"));
    assert!(!stays_inside("a/../../b"));
    assert!(!stays_inside("..\\b"));
    assert!(!stays_inside("C:\\Windows\\b"));
}

#[cfg(unix)]
#[tokio::test]
async fn test_a_link_that_points_outside_the_folder_is_refused() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let (server, host) = Server::start();
        let entry = kind.entry();
        let inside = format!("{}libinside.so", kind.folder());
        let outside = format!("{}outside", kind.folder());
        let archive = tar(&[
            Entry::File(&entry, PROGRAM),
            Entry::Link(&inside, kind.entry_name()),
            Entry::Link(&outside, "../../../../etc"),
        ]);
        server.serve("/runtime.tar", archive.clone());
        let installer = kind.installer(&host, directory.path(), &archive);
        match installer.install(|_, _| {}).await {
            Err(InstallError::UnsafeArchive(name)) => assert!(name.contains("outside"), "{name}"),
            other => panic!("{kind:?}: an escaping link was not refused: {other:?}"),
        }
        assert_eq!(installer.installed(), None);
    }
}

#[tokio::test]
async fn test_an_interrupted_download_is_not_installed_and_the_retry_resumes() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let (server, host) = Server::start();
        let archive = kind.good_archive();
        server.serve("/runtime.tar", archive.clone());
        *server.cut_after.lock().unwrap() = Some(700);
        let installer = kind.installer(&host, directory.path(), &archive);
        let stale = kind.root(directory.path()).join(format!("{}.unpacking", kind.version())).join(kind.entry());
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, b"x").unwrap();

        assert!(installer.install(|_, _| {}).await.is_err());
        assert_eq!(installer.installed(), None);
        assert!(!kind.root(directory.path()).join(kind.version()).exists());

        let program = installer.install(|_, _| {}).await.unwrap();
        assert_eq!(installer.installed(), Some(program));
        assert_eq!(server.requests().last().and_then(|(_, range)| range.clone()).as_deref(), Some("bytes=700-"));
        assert_eq!(kind.leftovers(directory.path()), [kind.version()], "{kind:?}");
    }
}

#[tokio::test]
async fn test_an_installed_runtime_is_not_downloaded_again() {
    for kind in KINDS {
        let directory = brain_support::temp_dir();
        let (server, host) = Server::start();
        let archive = kind.good_archive();
        server.serve("/runtime.tar", archive.clone());
        let installer = kind.installer(&host, directory.path(), &archive);
        installer.install(|_, _| {}).await.unwrap();
        let before = server.requests().len();
        installer.install(|_, _| {}).await.unwrap();
        assert_eq!(server.requests().len(), before, "{kind:?}");
    }
}

#[test]
fn test_the_downloaded_codex_comes_before_the_bundled_one() {
    let directory = brain_support::temp_dir();
    let data = directory.path().join("data");
    let resources = directory.path().join("resources");
    let bundled = resources.join("CodexRuntime").join("bin").join(codex_program_name());
    let downloaded = codex_program(&data);
    assert_eq!(downloaded, data.join("Codex").join(CODEX_RUNTIME_VERSION).join(codex_program_name()));
    let missing = codex_executable(Some(&data), Some(&resources)).unwrap_err();
    assert_eq!(
        missing.searched_paths,
        [downloaded.to_string_lossy().into_owned(), bundled.to_string_lossy().into_owned()],
        "only Perry's own folders are searched, never PATH"
    );

    std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
    std::fs::write(&bundled, b"x").unwrap();
    make_executable(&bundled);
    assert_eq!(codex_executable(Some(&data), Some(&resources)).unwrap(), bundled);

    std::fs::create_dir_all(downloaded.parent().unwrap()).unwrap();
    std::fs::write(&downloaded, b"x").unwrap();
    make_executable(&downloaded);
    assert_eq!(codex_executable(Some(&data), Some(&resources)).unwrap(), downloaded);
}

#[test]
fn test_the_downloaded_engine_comes_before_a_bundled_one() {
    let directory = brain_support::temp_dir();
    let storage = directory.path().join("data");
    let resources = directory.path().join("resources");
    assert!(matches!(
        LocalBrain::find_engine(Some(&resources), &storage, ModelDownloader::default()),
        EngineSource::Download { .. }
    ));
    let bundled = resources.join("LocalEngine").join(binary_name());
    std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
    std::fs::write(&bundled, b"x").unwrap();
    make_executable(&bundled);
    let EngineSource::Ready(engine) = LocalBrain::find_engine(Some(&resources), &storage, ModelDownloader::default())
    else {
        panic!("The bundled engine was not used");
    };
    assert_eq!(engine.binary(), bundled);
    let downloaded = storage.join("Engine").join("b11927").join(binary_name());
    std::fs::create_dir_all(downloaded.parent().unwrap()).unwrap();
    std::fs::write(&downloaded, b"x").unwrap();
    make_executable(&downloaded);
    let EngineSource::Ready(engine) = LocalBrain::find_engine(Some(&resources), &storage, ModelDownloader::default())
    else {
        panic!("No engine was found");
    };
    assert_eq!(engine.binary(), downloaded);
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[tokio::test]
async fn test_setting_up_downloads_the_engine_then_the_model_and_is_ready() {
    let directory = brain_support::temp_dir();
    let (server, host) = Server::start();
    let archive = good_archive();
    server.serve("/runtime.tar", archive.clone());
    let rung = ModelRung::gui_owl15_2b_q4km();
    let bodies: Vec<Vec<u8>> = rung.files.iter().map(|file| file.as_bytes().repeat(50)).collect();
    let tree: Vec<serde_json::Value> = rung
        .files
        .iter()
        .zip(&bodies)
        .map(|(file, body)| serde_json::json!({"path": file, "lfs": {"oid": hex(body), "size": body.len()}}))
        .collect();
    server.serve(&format!("/api/models/{}/tree/main", rung.repo), serde_json::to_vec(&tree).unwrap());
    for (file, body) in rung.files.iter().zip(&bodies) {
        server.serve(&format!("/{}/resolve/main/{file}", rung.repo), body.clone());
    }
    let downloader =
        ModelDownloader { host: host.clone(), free_space: Arc::new(|_| None), ..ModelDownloader::default() };
    let source = EngineSource::Download {
        installer: Box::new(installer(&host, directory.path(), &archive)),
        runtime: directory.path().join("LocalEngine"),
    };
    let local = LocalBrain::with_source(
        source,
        downloader,
        directory.path().join("Models"),
        directory.path().join("bench.json"),
        brain_support::defaults(),
    );
    assert_eq!(local.phase(), LocalPhase::NotSetUp);
    assert!(local.provider().is_none());

    let mut phases = local.subscribe();
    let totals = Arc::new(AtomicUsize::new(0));
    let watcher = {
        let totals = totals.clone();
        tokio::spawn(async move {
            while phases.changed().await.is_ok() {
                if let LocalPhase::Downloading { total, .. } = *phases.borrow() {
                    totals.fetch_max(total as usize, Ordering::SeqCst);
                }
            }
        })
    };
    local.set_up(&rung).await;
    assert_eq!(local.phase(), LocalPhase::Ready);
    assert!(local.provider().is_some());
    let expected = archive.len() + bodies.iter().map(Vec::len).sum::<usize>();
    assert_eq!(totals.load(Ordering::SeqCst), expected);
    watcher.abort();
    assert!(local.engine().is_some());
}

#[test]
fn test_a_model_without_its_engine_waits_for_setup_at_launch() {
    let directory = brain_support::temp_dir();
    let rung = ModelRung::gui_owl15_2b_q4km();
    let folder = directory.path().join("Models").join(rung.id());
    std::fs::create_dir_all(&folder).unwrap();
    for file in &rung.files {
        std::fs::write(folder.join(file), [1u8]).unwrap();
    }
    let local = LocalBrain::with_source(
        LocalBrain::find_engine(None, directory.path(), ModelDownloader::default()),
        ModelDownloader::default(),
        directory.path().join("Models"),
        directory.path().join("bench.json"),
        brain_support::defaults(),
    );
    assert_eq!(local.phase(), LocalPhase::NotSetUp);
    assert!(local.provider().is_none());
}

type Stages = Arc<Mutex<Vec<Option<CodexDownload>>>>;

fn chat_gpt_brain(
    data: &Path,
    installer: RuntimeInstaller,
    codex_home: &Path,
) -> (BrainController, Arc<tokio::sync::Notify>, Stages) {
    let opened = Arc::new(tokio::sync::Notify::new());
    let stages: Stages = Arc::default();
    type Watched = tokio::sync::watch::Receiver<Option<CodexDownload>>;
    let watched: Arc<Mutex<Option<Watched>>> = Arc::default();
    let stage = {
        let watched = watched.clone();
        move || watched.lock().unwrap().as_ref().and_then(|stages: &Watched| stages.borrow().clone())
    };
    let mut options = brain_support::options(brain_support::defaults());
    options.support_directory = Some(data.to_path_buf());
    options.codex_installer = Some(installer);
    options.codex_factory = {
        let (data, home, stages, stage) = (data.to_path_buf(), codex_home.to_path_buf(), stages.clone(), stage.clone());
        Some(Arc::new(move || {
            codex_executable(Some(&data), None).ok().map(|_| {
                stages.lock().unwrap().push(stage());
                brain_support::fake_codex(&home, "b").0
            })
        }))
    };
    options.open_authentication_url = {
        let (opened, stages) = (opened.clone(), stages.clone());
        Arc::new(move |_: &Url| {
            stages.lock().unwrap().push(stage());
            opened.notify_one();
            true
        })
    };
    let brain = BrainController::new(options);
    *watched.lock().unwrap() = Some(brain.subscribe_codex_download());
    (brain, opened, stages)
}

#[tokio::test]
async fn test_connecting_chat_gpt_downloads_codex_then_signs_in() {
    let directory = brain_support::temp_dir();
    let data = directory.path().join("data");
    let (server, host) = Server::start();
    let archive = Kind::Codex.good_archive();
    server.serve("/runtime.tar", archive.clone());
    let installer = Kind::Codex.installer(&host, &data, &archive);
    let (brain, opened, stages) = chat_gpt_brain(&data, installer, &directory.path().join("codex"));
    brain.sign_in_with_chat_gpt(Box::new(|_| {}));
    tokio::time::timeout(Duration::from_secs(10), opened.notified()).await.expect("Sign-in reached the browser");
    assert!(brain.is_signing_in());
    assert_eq!(brain.sign_in_error(), None);
    assert_eq!(
        stages.lock().unwrap()[..],
        [Some(CodexDownload::Starting), None],
        "Codex starts while the stage says Starting, and the stage clears when the sign-in page opens"
    );
    assert_eq!(codex_executable(Some(&data), None).unwrap(), codex_program(&data));
    assert_eq!(server.requests().len(), 1);
    brain.stop_setup().await;
}

#[tokio::test]
async fn test_a_failed_codex_download_says_so_and_connecting_again_retries() {
    let directory = brain_support::temp_dir();
    let data = directory.path().join("data");
    let (server, host) = Server::start();
    let archive = Kind::Codex.good_archive();
    let mut tampered = archive.clone();
    tampered[600] ^= 0xFF;
    server.serve("/runtime.tar", tampered);
    let installer = Kind::Codex.installer(&host, &data, &archive);
    let (brain, opened, _) = chat_gpt_brain(&data, installer, &directory.path().join("codex"));
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let sender = Mutex::new(Some(sender));
    brain.sign_in_with_chat_gpt(Box::new(move |succeeded| {
        if let Some(sender) = sender.lock().unwrap().take() {
            let _ = sender.send(succeeded);
        }
    }));
    tokio::time::timeout(Duration::from_secs(10), brain.sign_in_settled()).await.expect("the sign-in settled");
    assert!(!brain.is_signing_in(), "a settled sign-in is shown as over");
    assert_eq!(brain.slice().codex_download, None, "a failed download leaves no progress showing");
    assert!(!receiver.await.unwrap());
    assert_eq!(
        brain.sign_in_error().as_deref(),
        Some(
            "The ChatGPT connection download didn’t match the build Perry expects, so I deleted it. Choose Connect ChatGPT to try again."
        )
    );
    assert!(codex_executable(Some(&data), None).is_err());

    server.serve("/runtime.tar", archive);
    brain.sign_in_with_chat_gpt(Box::new(|_| {}));
    tokio::time::timeout(Duration::from_secs(10), opened.notified()).await.expect("The retry reached the browser");
    assert_eq!(brain.sign_in_error(), None);
    brain.stop_setup().await;
}

#[tokio::test]
async fn test_cancelling_connect_before_the_download_starts_leaves_no_progress_showing() {
    let directory = brain_support::temp_dir();
    let data = directory.path().join("data");
    let installer = Kind::Codex.installer("http://127.0.0.1:9", &data, b"");
    let (brain, _opened, _) = chat_gpt_brain(&data, installer, &directory.path().join("codex"));
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let sender = Mutex::new(Some(sender));
    brain.sign_in_with_chat_gpt(Box::new(move |succeeded| {
        if let Some(sender) = sender.lock().unwrap().take() {
            let _ = sender.send(succeeded);
        }
    }));
    brain.cancel_sign_in();
    let succeeded = tokio::time::timeout(Duration::from_secs(10), receiver).await.expect("the attempt ended").unwrap();
    assert!(!succeeded);
    assert_eq!(brain.slice().codex_download, None, "a cancelled download leaves no progress showing");
    assert!(!brain.is_signing_in());
    assert_eq!(brain.sign_in_error(), None);
    brain.stop_setup().await;
}

#[tokio::test]
async fn test_a_slow_look_for_coding_agents_does_not_replace_a_newer_one() {
    let directory = brain_support::temp_dir();
    let data = directory.path().join("data");
    let installer = Kind::Codex.installer("http://127.0.0.1:9", &data, b"");
    let (brain, _opened, _) = chat_gpt_brain(&data, installer, &directory.path().join("codex"));
    let snapshot = |summary: &str| RuntimeSetupSnapshot { summary: summary.into(), records: Vec::new(), looked: true };
    let (release, held) = tokio::sync::oneshot::channel::<()>();
    let held = held.shared();
    let mut slow = brain.runtime_catalog(Some(&data), std::path::PathBuf::new());
    slow.setup_loader = Some(Arc::new(move || {
        let (held, older) = (held.clone(), snapshot("older"));
        async move {
            let _ = held.await;
            Ok(older)
        }
        .boxed()
    }));
    let mut prompt = brain.runtime_catalog(Some(&data), std::path::PathBuf::new());
    prompt.setup_loader = Some(Arc::new(move || async move { Ok(snapshot("newer")) }.boxed()));

    let first = brain.refresh_setup_states(&slow);
    let second = async {
        brain.refresh_setup_states(&prompt).await;
        release.send(()).unwrap();
    };
    futures::join!(first, second);

    assert_eq!(brain.slice().runtime_summary, "newer");
}

#[tokio::test]
async fn test_chat_gpt_asks_for_sign_in_rather_than_an_install_while_codex_can_be_downloaded() {
    let directory = brain_support::temp_dir();
    let data = directory.path().join("data");
    let installer = Kind::Codex.installer("http://127.0.0.1:9", &data, b"");
    let (brain, _opened, _) = chat_gpt_brain(&data, installer, &directory.path().join("codex"));
    let snapshot = RuntimeSetupSnapshot {
        summary: String::new(),
        records: vec![RuntimeSetupRecord {
            id: "cli.claude-code".into(),
            name: "Claude Code".into(),
            status: String::new(),
            is_ready: false,
            authentication: None,
            sign_in_command: None,
            sign_out_command: None,
            authenticates_in_app: false,
        }],
        looked: true,
    };
    let mut catalog = brain.runtime_catalog(Some(&data), std::path::PathBuf::new());
    catalog.setup_loader = Some(Arc::new(move || {
        let snapshot = snapshot.clone();
        async move { Ok(snapshot) }.boxed()
    }));
    brain.refresh_setup_states(&catalog).await;
    assert_eq!(brain.setup_states().get(&ModelChoice::ChatGpt), Some(&SetupState::NeedsSignIn));
    assert_eq!(brain.setup_states().get(&ModelChoice::ClaudeCode), Some(&SetupState::NotInstalled));

    catalog.setup_loader = Some(Arc::new(|| {
        async { Ok(RuntimeSetupSnapshot { summary: String::new(), records: Vec::new(), looked: true }) }.boxed()
    }));
    brain.refresh_setup_states(&catalog).await;
    assert_eq!(
        brain.setup_states().get(&ModelChoice::ChatGpt),
        Some(&SetupState::NeedsSignIn),
        "with no coding agent installed at all, ChatGPT still offers sign-in"
    );
    assert_eq!(
        brain.setup_states().get(&ModelChoice::ClaudeCode),
        Some(&SetupState::NotInstalled),
        "a finished look that found no coding agent shows Claude Code as not installed"
    );
}
