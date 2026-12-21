#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use perry_drivers::cua::client::{CuaClientOptions, CuaDriverClient};
use perry_drivers::cua::configuration::CuaDriverConfiguration;
use perry_drivers::cua::manifest::CapabilityApp;
use perry_drivers::models::computer_action::ComputerAction;
use perry_drivers::models::screen::{
    DriverError, ScreenCapturedWindow, ScreenDriverHealth, ScreenTargetHint, ScreenWindowTarget,
};
use perry_platform::image_codec::{ImageCodec, RustImageCodec};
use perry_platform::process::ProcessTree;
use perry_runtimes::cli_runtime::{ProcessProfile, run_process};
use perry_runtimes::runtime_types::StepResult;
use tokio_util::sync::CancellationToken;

pub const HOST_BUNDLE_ID: &str = "dev.perry.Perry";

pub fn required(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}; live/run.sh sets it"))
}

pub fn log_directory() -> PathBuf {
    let directory = std::env::var_os("PERRY_LIVE_LOG_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

pub fn live_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("live")
}

pub async fn helper(program: &str, arguments: &[&str]) -> String {
    let arguments: Vec<String> = arguments.iter().map(|argument| (*argument).to_owned()).collect();
    let output = run_process(
        Path::new(program),
        &arguments,
        60.0,
        None,
        &ProcessProfile::Standard,
        4 * 1_048_576,
        &CancellationToken::new(),
    )
    .await
    .unwrap_or_else(|error| panic!("{program} failed: {error}"));
    output.stdout
}

pub async fn powershell(script: &str) -> String {
    helper("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]).await
}

pub fn live_apps() -> Vec<CapabilityApp> {
    if cfg!(windows) {
        ["powershell.exe", "notepad.exe", "Notepad.exe", "CalculatorApp.exe", "calc.exe"]
            .into_iter()
            .map(CapabilityApp::named)
            .collect()
    } else {
        let python = which("python3");
        vec![
            CapabilityApp { bundle_id: "perry-fixture.desktop".into(), executables: python.into_iter().collect() },
            CapabilityApp {
                bundle_id: "org.gnome.Calculator.desktop".into(),
                executables: which("gnome-calculator").into_iter().collect(),
            },
            CapabilityApp {
                bundle_id: "org.gnome.gedit.desktop".into(),
                executables: which("gedit").into_iter().collect(),
            },
        ]
    }
}

fn which(program: &str) -> Option<String> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(program))
        .find(|candidate| candidate.is_file())
        .map(|path| std::fs::canonicalize(&path).unwrap_or(path).to_string_lossy().into_owned())
}

/// The real cua-driver at `PERRY_CUA_DRIVER`, with a manifest generated for this machine's apps
/// plus the live fixtures.
pub fn cua_configuration() -> CuaDriverConfiguration {
    let support = log_directory().join(format!("cua-{}", uuid::Uuid::new_v4().simple()));
    #[allow(unused_mut)]
    let mut configuration =
        CuaDriverConfiguration::new(required("PERRY_CUA_DRIVER"), support.join("none.yaml"), HOST_BUNDLE_ID)
            .with_installed_apps(&support, &live_apps());
    #[cfg(target_os = "linux")]
    {
        let workspace = perry_platform::workspace::SystemWorkspace::connect().expect("the live display's workspace");
        configuration.bundle_identifier = Some(perry_drivers::cua::configuration::running_app_identifier(
            std::sync::Arc::new(workspace),
        ));
    }
    assert!(configuration.capability_manifest.exists(), "no capability manifest was generated");
    configuration
}

/// `TortureDriver`: the cua client.
#[derive(Clone)]
pub struct Driver(CuaDriverClient);

impl Driver {
    pub fn cua(foreground: bool) -> Self {
        Self(CuaDriverClient::new(
            Some(cua_configuration()),
            CuaClientOptions {
                allows_restart: true,
                allows_foreground_input: foreground,
                ..CuaClientOptions::default()
            },
        ))
    }

    pub async fn health(&self) -> ScreenDriverHealth {
        self.0.health().await
    }

    pub async fn capture(&self, hint: &ScreenTargetHint, session: &str) -> Result<ScreenCapturedWindow, DriverError> {
        self.0.capture(Some(hint), session).await
    }

    pub async fn execute(&self, action: &ComputerAction, session: &str) -> Result<StepResult, DriverError> {
        self.0.execute(action, session).await
    }

    pub async fn insert_text(
        &self,
        text: &str,
        hint: &ScreenTargetHint,
        session: &str,
    ) -> Result<ScreenWindowTarget, DriverError> {
        self.0.insert_text(text, hint, session).await
    }

    pub async fn shutdown(&self) {
        self.0.shutdown().await
    }
}

pub fn command_key() -> &'static str {
    if cfg!(target_os = "macos") { "cmd" } else { "ctrl" }
}

/// One fixture app from `live/fixtures`, owned through a process tree. It writes
/// `client <dx> <dy> <width> <height>` (its content's offset in the captured window and the
/// window's size) and `ready <pid> <window id>` to its log.
pub struct Fixture {
    tree: ProcessTree,
    _child: tokio::process::Child,
    pub log: PathBuf,
    pub hint: ScreenTargetHint,
    pub client_offset: (f64, f64),
    pub frame_width: f64,
}

impl Fixture {
    pub async fn launch(kind: &str, title: &str) -> Fixture {
        let log = log_directory().join(format!("fixture-{kind}-{}.log", uuid::Uuid::new_v4().simple()));
        let fixtures = live_directory().join("fixtures");
        let mut command = if cfg!(windows) {
            let mut command = tokio::process::Command::new("powershell.exe");
            command
                .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-STA", "-File"])
                .arg(fixtures.join("torture.ps1"));
            command
        } else {
            let mut command = tokio::process::Command::new("python3");
            command.arg(fixtures.join("torture.py"));
            command
        };
        command
            .arg(&log)
            .arg(title)
            .arg(kind)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::inherit());
        let (child, tree) = ProcessTree::spawn(&mut command).expect("the fixture starts");
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            let lines = read(&log);
            let ready = lines.iter().find_map(|line| line.strip_prefix("ready "));
            if let Some(ready) = ready {
                let ready: Vec<&str> = ready.split(' ').collect();
                let client: Vec<f64> = lines
                    .iter()
                    .find_map(|line| line.strip_prefix("client "))
                    .map(|client| client.split(' ').filter_map(|part| part.parse().ok()).collect())
                    .unwrap_or_default();
                tokio::time::sleep(Duration::from_millis(700)).await;
                return Fixture {
                    tree,
                    _child: child,
                    hint: ScreenTargetHint {
                        bundle_id: None,
                        process_id: Some(ready[0].parse().unwrap()),
                        window_id: Some(ready[1].parse().unwrap()),
                        window_title: None,
                    },
                    client_offset: (client.first().copied().unwrap_or(0.0), client.get(1).copied().unwrap_or(0.0)),
                    frame_width: client.get(2).copied().unwrap_or(0.0),
                    log,
                };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = tree.kill();
        panic!("fixture never became ready: {:?}", read(&log));
    }

    pub fn all_lines(&self) -> Vec<String> {
        read(&self.log)
    }

    pub fn lines(&self) -> Vec<String> {
        read(&self.log).into_iter().filter(|line| !line.starts_with("ready ") && !line.starts_with("client ")).collect()
    }

    pub fn lines_with(&self, prefix: &str) -> Vec<String> {
        self.lines().into_iter().filter(|line| line == prefix || line.starts_with(&format!("{prefix} "))).collect()
    }

    pub fn last(&self, prefix: &str) -> Option<String> {
        self.lines_with(prefix).last().map(|line| line.get(prefix.len() + 1..).unwrap_or_default().to_owned())
    }

    pub fn decoded_last(&self, prefix: &str) -> Option<String> {
        use base64::Engine;
        let encoded = self.last(prefix)?;
        String::from_utf8(base64::engine::general_purpose::STANDARD.decode(encoded).ok()?).ok()
    }

    pub async fn wait_for(&self, prefix: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !self.lines_with(prefix).is_empty() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    pub async fn wait_for_line(&self, matches: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Some(line) = self.lines().into_iter().find(|line| matches(line)) {
                return line;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("fixture timeout: {:?}", self.lines());
    }

    pub fn force_terminate(&self) {
        let _ = self.tree.kill();
    }

    pub fn pixels(&self, capture: &ScreenCapturedWindow, x: f64, y: f64) -> (f64, f64) {
        let image = RustImageCodec.decode(&capture.screenshot_data).expect("capture had no screenshot");
        let scale = if self.frame_width > 0.0 { f64::from(image.width) / self.frame_width } else { 1.0 };
        ((x + self.client_offset.0) * scale, (y + self.client_offset.1) * scale)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.tree.kill();
    }
}

pub fn read(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .split('\n')
        .map(|line| line.trim_end_matches('\r').to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

pub async fn settle(seconds: f64) {
    tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
}

/// `observeUser`: the pointer position and the frontmost app, which background input must
/// leave alone.
pub async fn observe_user() -> String {
    if cfg!(windows) {
        powershell(
            "Add-Type -Namespace Perry -Name Desk -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool GetCursorPos(out System.Drawing.Point p); [DllImport(\"user32.dll\")] public static extern System.IntPtr GetForegroundWindow(); [DllImport(\"user32.dll\")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint p);' -ReferencedAssemblies System.Drawing; $p = New-Object System.Drawing.Point; [void][Perry.Desk]::GetCursorPos([ref]$p); $id = 0; [void][Perry.Desk]::GetWindowThreadProcessId([Perry.Desk]::GetForegroundWindow(), [ref]$id); \"$($p.X),$($p.Y) $id\"",
        )
        .await
        .trim()
        .to_owned()
    } else {
        let pointer = helper("xdotool", &["getmouselocation", "--shell"]).await;
        let focus = helper("xdotool", &["getwindowfocus"]).await;
        format!("{} {}", pointer.split_whitespace().take(2).collect::<Vec<_>>().join(","), focus.trim())
    }
}

pub async fn command_lines() -> String {
    if cfg!(windows) {
        powershell("Get-CimInstance Win32_Process | ForEach-Object { $_.CommandLine }").await
    } else {
        helper("ps", &["-axww", "-o", "command="]).await
    }
}

/// Text OCR reads in an image: Windows.Media.Ocr through `live/ocr.ps1`, or tesseract.
pub async fn recognized_text(image: &[u8]) -> String {
    let path = log_directory().join(format!("ocr-{}.png", uuid::Uuid::new_v4().simple()));
    std::fs::write(&path, image).unwrap();
    let path_text = path.to_string_lossy().into_owned();
    let text = if cfg!(windows) {
        let script = live_directory().join("ocr.ps1");
        helper(
            "powershell.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script.to_string_lossy(),
                &path_text,
            ],
        )
        .await
    } else {
        helper("tesseract", &[&path_text, "stdout"]).await
    };
    let _ = std::fs::remove_file(path);
    text
}
