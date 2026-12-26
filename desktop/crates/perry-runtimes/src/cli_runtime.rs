//! `CLIRuntime`: launches coding-agent CLIs with a filtered environment, bounded output and a
//! deadline, and stops them together with every process they started.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use perry_platform::child_process::{
    ChildProcess, LaunchRequest, OutputStream, ProcessLauncher, SignalTarget, StopSignal, SystemProcessLauncher,
    is_executable_file,
};
use tokio_util::sync::CancellationToken;

use crate::BoxFuture;
use crate::errors::{CliUnavailableError, ExecutionError, RuntimeError};
use crate::runtime_status::RuntimeAuthenticationStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessProfile {
    Standard,
    Codex { runtime_home: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub const DEFAULT_MAXIMUM_OUTPUT_BYTES: usize = 16 * 1_024 * 1_024;

/// Seconds a CLI may take to report its login. Swift allows 3. Windows allows 60, because
/// Windows Defender scans a newly written executable on its first runs, and a fresh
/// `claude.exe` once took 26.6 s to answer. A prompt answer or a cancellation still returns
/// at once.
pub const LOGIN_STATUS_TIMEOUT: f64 = if cfg!(windows) { 60.0 } else { 3.0 };

#[derive(Debug, Default)]
struct PipeState {
    data: Vec<u8>,
    reached_eof: bool,
    exceeded_limit: bool,
}

/// Collects one output stream up to a byte limit.
#[derive(Debug)]
pub struct PipeBuffer {
    limit: usize,
    state: Mutex<PipeState>,
}

impl PipeBuffer {
    pub fn new(limit: usize) -> Self {
        Self { limit, state: Mutex::default() }
    }

    /// An empty chunk marks the end of the stream.
    pub fn append(&self, chunk: &[u8]) {
        let mut state = self.state.lock().unwrap();
        if chunk.is_empty() {
            state.reached_eof = true;
            return;
        }
        if state.exceeded_limit || chunk.len() > self.limit - state.data.len() {
            state.exceeded_limit = true;
            return;
        }
        state.data.extend_from_slice(chunk);
    }

    /// `(reached_eof, exceeded_limit)`.
    pub fn state(&self) -> (bool, bool) {
        let state = self.state.lock().unwrap();
        (state.reached_eof, state.exceeded_limit)
    }

    pub fn text(&self) -> Result<String, ExecutionError> {
        let state = self.state.lock().unwrap();
        if state.exceeded_limit {
            return Err(ExecutionError::new("CLI output exceeded its byte limit"));
        }
        if !state.reached_eof {
            return Err(ExecutionError::new("CLI output is incomplete"));
        }
        String::from_utf8(state.data.clone()).map_err(|_| ExecutionError::new("CLI output was not valid UTF-8"))
    }
}

fn drain(mut stream: OutputStream, buffer: Arc<PipeBuffer>) {
    std::thread::spawn(move || {
        let mut chunk = vec![0u8; 65_536];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    buffer.append(&[]);
                    return;
                }
                Ok(count) => buffer.append(&chunk[..count]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    buffer.append(&[]);
                    return;
                }
            }
        }
    });
}

fn check(cancel: &CancellationToken) -> Result<(), RuntimeError> {
    if cancel.is_cancelled() { Err(RuntimeError::Cancelled) } else { Ok(()) }
}

/// Runs `executable` and returns its exit status and both outputs once it has exited and both
/// streams have closed. Fails on cancellation, at the deadline, on output over the limit, and
/// on output that is not UTF-8; on failure the process and its group are stopped first.
pub async fn run_process(
    executable: &Path,
    arguments: &[String],
    timeout: f64,
    working_directory: Option<&Path>,
    profile: &ProcessProfile,
    maximum_output_bytes: usize,
    cancel: &CancellationToken,
) -> Result<ProcessOutput, RuntimeError> {
    run_process_with(
        &SystemProcessLauncher,
        executable,
        arguments,
        timeout,
        working_directory,
        profile,
        maximum_output_bytes,
        cancel,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn run_process_with(
    launcher: &dyn ProcessLauncher,
    executable: &Path,
    arguments: &[String],
    timeout: f64,
    working_directory: Option<&Path>,
    profile: &ProcessProfile,
    maximum_output_bytes: usize,
    cancel: &CancellationToken,
) -> Result<ProcessOutput, RuntimeError> {
    check(cancel)?;
    if !timeout.is_finite() || timeout <= 0.0 || maximum_output_bytes == 0 {
        return Err(RuntimeError::execution("CLI timeout and output limit must be positive"));
    }
    let deadline = Instant::now().checked_add(Duration::from_secs_f64(timeout.min(1e9)));
    let current: HashMap<String, String> = std::env::vars().collect();
    let request = LaunchRequest {
        executable: executable.to_path_buf(),
        arguments: arguments.to_vec(),
        working_directory: working_directory.map(Path::to_path_buf),
        environment: process_environment(&current, profile),
    };
    let stdout = Arc::new(PipeBuffer::new(maximum_output_bytes));
    let stderr = Arc::new(PipeBuffer::new(maximum_output_bytes));
    check(cancel)?;
    let child = launcher.launch(&request).map_err(|_| RuntimeError::execution("CLI could not be launched"))?;
    let group = child.group();
    for (stream, buffer) in [(child.take_stdout(), &stdout), (child.take_stderr(), &stderr)] {
        match stream {
            Some(stream) => drain(stream, buffer.clone()),
            None => buffer.append(&[]),
        }
    }

    let outcome = async {
        loop {
            check(cancel)?;
            let (stdout_eof, stdout_exceeded) = stdout.state();
            let (stderr_eof, stderr_exceeded) = stderr.state();
            if stdout_exceeded || stderr_exceeded {
                return Err(RuntimeError::execution("CLI output exceeded its byte limit"));
            }
            let running = child.is_running();
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err(RuntimeError::execution(if running {
                    "CLI execution exceeded its timeout"
                } else {
                    "CLI output did not close before the timeout"
                }));
            }
            if !running && stdout_eof && stderr_eof {
                break;
            }
            tokio::select! {
                () = cancel.cancelled() => return Err(RuntimeError::Cancelled),
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }
        check(cancel)?;
        let exit_code = child.wait().map_err(|_| RuntimeError::execution("CLI exit status is unavailable"))?;
        Ok(ProcessOutput { exit_code, stdout: stdout.text()?, stderr: stderr.text()? })
    }
    .await;
    match outcome {
        Ok(output) => Ok(output),
        Err(error) => {
            stop_process(child.as_ref(), group, &mut |target, signal| child.send(target, signal))?;
            Err(error)
        }
    }
}

/// Asks the group (or the process, without a group) to stop, waits up to 250 ms, then kills
/// whatever is left. Fails when a target whose signal failed is still alive.
pub fn stop_process(
    child: &dyn ChildProcess,
    group: Option<u32>,
    send_signal: &mut dyn FnMut(SignalTarget, StopSignal) -> io::Result<()>,
) -> Result<(), RuntimeError> {
    let mut failed_targets: HashSet<SignalTarget> = HashSet::new();
    let group_is_running = || group.is_some_and(|group| child.target_exists(SignalTarget::Group(group)));
    let mut signal = |target: SignalTarget, value: StopSignal| match send_signal(target, value) {
        Ok(()) => {
            failed_targets.remove(&target);
        }
        Err(_) => {
            failed_targets.insert(target);
        }
    };
    if !child.is_running() && !group_is_running() {
        return Ok(());
    }
    let process = SignalTarget::Process(child.id());
    if let Some(group) = group {
        signal(SignalTarget::Group(group), StopSignal::Terminate);
    } else if child.is_running() {
        let _ = child.send(process, StopSignal::Terminate);
    }
    let deadline = Instant::now() + Duration::from_millis(250);
    while (child.is_running() || group_is_running()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(group) = group
        && group_is_running()
    {
        signal(SignalTarget::Group(group), StopSignal::Kill);
    }
    if child.is_running() {
        signal(process, StopSignal::Kill);
    }
    if failed_targets.iter().any(|target| child.target_exists(*target)) {
        return Err(RuntimeError::execution("Perry could not stop the CLI process"));
    }
    if child.is_running() {
        let _ = child.wait();
    }
    Ok(())
}

const ALLOWED_VARIABLES: [&str; 11] = [
    "HOME",
    "USER",
    "LOGNAME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
];

/// Variables a Windows process cannot run without, or that locate the user's folders.
const WINDOWS_VARIABLES: [&str; 22] = [
    "SystemRoot",
    "SystemDrive",
    "windir",
    "USERPROFILE",
    "USERNAME",
    "USERDOMAIN",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "TEMP",
    "TMP",
    "PATHEXT",
    "ComSpec",
    "OS",
    "PROCESSOR_ARCHITECTURE",
    "CLAUDE_CODE_GIT_BASH_PATH",
];

/// The environment a CLI child sees: an allow-list of the parent's variables, a fixed `PATH`,
/// a shell, and `DISABLE_AUTOUPDATER=1`. Nothing else, so API keys in Perry's environment
/// never reach the child.
///
/// macOS sets `PATH=/usr/bin:/bin:/usr/sbin:/sbin` and `SHELL=/bin/zsh`. Linux keeps that
/// `PATH` and sets `SHELL=/bin/bash`, because zsh is often absent and Claude Code needs bash
/// or zsh. Windows also keeps the variables processes need to start, sets `PATH` to the system
/// folders under `SystemRoot`, and sets no `SHELL`.
pub fn process_environment(
    environment: &HashMap<String, String>,
    profile: &ProcessProfile,
) -> BTreeMap<String, String> {
    let lookup = |key: &str| -> Option<(String, String)> {
        let exact = environment.get(key);
        let value = if cfg!(windows) {
            exact.or_else(|| {
                let mut matches: Vec<(&String, &String)> =
                    environment.iter().filter(|(name, _)| name.eq_ignore_ascii_case(key)).collect();
                matches.sort();
                matches.first().map(|(_, value)| *value)
            })
        } else {
            exact
        };
        value.map(|value| (key.to_owned(), value.clone()))
    };
    let mut filtered: BTreeMap<String, String> = ALLOWED_VARIABLES.iter().filter_map(|key| lookup(key)).collect();
    if cfg!(windows) {
        filtered.extend(WINDOWS_VARIABLES.iter().filter_map(|key| lookup(key)));
        let root = lookup("SystemRoot").map_or_else(|| r"C:\Windows".to_owned(), |(_, value)| value);
        filtered.insert(
            "PATH".into(),
            format!(r"{root}\System32;{root};{root}\System32\Wbem;{root}\System32\WindowsPowerShell\v1.0"),
        );
    } else {
        filtered.insert("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into());
        filtered.insert("SHELL".into(), if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" }.into());
    }
    filtered.insert("DISABLE_AUTOUPDATER".into(), "1".into());
    if let ProcessProfile::Codex { runtime_home } = profile {
        filtered.insert("CODEX_HOME".into(), runtime_home.to_string_lossy().into_owned());
    }
    filtered
}

/// Runs a CLI and returns its standard output, or fails.
pub type CommandRunner = Arc<
    dyn Fn(PathBuf, Vec<String>, CancellationToken) -> BoxFuture<'static, Result<String, RuntimeError>> + Send + Sync,
>;

pub type ExecutableLocator = Arc<dyn Fn() -> Result<PathBuf, RuntimeError> + Send + Sync>;

/// The Claude Code CLI.
pub struct CliRuntime {
    locate_executable: ExecutableLocator,
    invoke_command: CommandRunner,
}

impl CliRuntime {
    pub const ID: &'static str = "cli.claude-code";
    pub const DEFAULT_TIMEOUT: f64 = 120.0;

    pub fn new(
        executable_locator: Option<ExecutableLocator>,
        command_runner: Option<CommandRunner>,
        timeout: f64,
        working_directory: Option<PathBuf>,
    ) -> Self {
        let locate_executable =
            executable_locator.unwrap_or_else(|| Arc::new(|| standard_locator().map_err(RuntimeError::from)));
        let invoke_command = command_runner.unwrap_or_else(|| {
            Arc::new(move |executable: PathBuf, arguments: Vec<String>, cancel: CancellationToken| {
                let working_directory = working_directory.clone();
                Box::pin(async move {
                    let result = run_process(
                        &executable,
                        &arguments,
                        timeout,
                        working_directory.as_deref(),
                        &ProcessProfile::Standard,
                        DEFAULT_MAXIMUM_OUTPUT_BYTES,
                        &cancel,
                    )
                    .await?;
                    if result.exit_code != 0 {
                        return Err(RuntimeError::execution(format!(
                            "CLI exited {}: {}",
                            result.exit_code, result.stderr
                        )));
                    }
                    Ok(perry_core::text::trim(&result.stdout).to_owned())
                }) as BoxFuture<'static, Result<String, RuntimeError>>
            })
        });
        Self { locate_executable, invoke_command }
    }

    pub async fn invoke(&self, arguments: &[&str], cancel: &CancellationToken) -> Result<String, RuntimeError> {
        let executable = (self.locate_executable)()?;
        (self.invoke_command)(
            executable,
            arguments.iter().map(|argument| argument.to_string()).collect(),
            cancel.clone(),
        )
        .await
    }

    /// Asks the CLI whether its official login is in place. Cancellation is the only error.
    pub async fn authentication_status(
        executable: &Path,
        cancel: &CancellationToken,
    ) -> Result<RuntimeAuthenticationStatus, RuntimeError> {
        let result = async {
            check(cancel)?;
            let arguments = ["auth".to_owned(), "status".to_owned()];
            let output = run_process(
                executable,
                &arguments,
                LOGIN_STATUS_TIMEOUT,
                None,
                &ProcessProfile::Standard,
                DEFAULT_MAXIMUM_OUTPUT_BYTES,
                cancel,
            )
            .await?;
            check(cancel)?;
            Ok(Self::authentication_status_from(&output.stdout, output.exit_code))
        }
        .await;
        match result {
            Err(RuntimeError::Cancelled) => Err(RuntimeError::Cancelled),
            Err(_) => Ok(RuntimeAuthenticationStatus::unknown("Claude Code could not verify its official login state")),
            Ok(status) => Ok(status),
        }
    }

    pub fn authentication_status_from(stdout: &str, exit_code: i32) -> RuntimeAuthenticationStatus {
        let logged_in = serde_json::from_str::<serde_json::Value>(stdout)
            .ok()
            .and_then(|value| value.as_object()?.get("loggedIn")?.as_bool());
        match logged_in {
            None => RuntimeAuthenticationStatus::unknown("Claude Code returned an unrecognized login status"),
            Some(true) if exit_code == 0 => RuntimeAuthenticationStatus::Authenticated,
            Some(false) if exit_code == 1 => RuntimeAuthenticationStatus::Missing,
            Some(_) => RuntimeAuthenticationStatus::unknown("Claude Code returned an inconsistent login status"),
        }
    }
}

fn home(environment: &HashMap<String, String>) -> String {
    let named = |key: &str| environment.get(key).filter(|value| !value.is_empty()).cloned();
    named("HOME")
        .or_else(|| if cfg!(windows) { named("USERPROFILE") } else { None })
        .or_else(|| std::env::home_dir().map(|path| path.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

/// The places Claude Code installs itself, in search order.
pub fn executable_candidates(environment: &HashMap<String, String>) -> Vec<String> {
    let home = home(environment);
    if cfg!(windows) {
        let appdata = environment
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("APPDATA"))
            .map_or_else(|| format!(r"{home}\AppData\Roaming"), |(_, value)| value.clone());
        let shim = format!(r"{appdata}\npm\claude.cmd");
        let mut candidates =
            vec![format!(r"{home}\.claude\local\claude.exe"), format!(r"{home}\.local\bin\claude.exe")];
        // The program npm's `claude.cmd` runs. The shim itself is unsigned and takes no line breaks in arguments.
        // Without the shim, the program is a leftover of an install that is gone.
        if is_executable_file(Path::new(&shim)) {
            candidates.push(format!(r"{appdata}\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe"));
        }
        candidates.push(shim);
        candidates
    } else if cfg!(target_os = "macos") {
        vec![
            format!("{home}/.claude/local/claude"),
            "/opt/homebrew/bin/claude".into(),
            "/usr/local/bin/claude".into(),
            format!("{home}/.local/bin/claude"),
        ]
    } else {
        vec![
            format!("{home}/.claude/local/claude"),
            "/home/linuxbrew/.linuxbrew/bin/claude".into(),
            "/usr/local/bin/claude".into(),
            format!("{home}/.local/bin/claude"),
        ]
    }
}

pub fn locate_executable(environment: &HashMap<String, String>) -> Result<PathBuf, CliUnavailableError> {
    let searched = executable_candidates(environment);
    searched
        .iter()
        .map(PathBuf::from)
        .find(|candidate| is_executable_file(candidate))
        .ok_or(CliUnavailableError { searched_paths: searched })
}

pub fn standard_locator() -> Result<PathBuf, CliUnavailableError> {
    locate_executable(&std::env::vars().collect())
}
