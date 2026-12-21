use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_platform::child_process::is_executable_file;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::BoxFuture;
use crate::cli_runtime::{
    CommandRunner, DEFAULT_MAXIMUM_OUTPUT_BYTES, ExecutableLocator, LOGIN_STATUS_TIMEOUT, ProcessProfile, run_process,
};
use crate::errors::{CliUnavailableError, RuntimeError};
use crate::runtime_status::RuntimeAuthenticationStatus;
use crate::swift_text::same_text;

const API_KEY_PREFIX: &str = "Logged in using an API key - ";

fn check(cancel: &CancellationToken) -> Result<(), RuntimeError> {
    if cancel.is_cancelled() { Err(RuntimeError::Cancelled) } else { Ok(()) }
}

/// The Codex CLI that ships inside Perry.
pub struct CodexRuntime {
    locate_executable: ExecutableLocator,
    invoke_command: CommandRunner,
    working_directory: Option<PathBuf>,
}

impl CodexRuntime {
    pub const ID: &'static str = "cli.codex";
    pub const PINNED_VERSION: &'static str = "0.158.0";
    pub const PINNED_BINARY_SHA256: &'static str = "788a818fbb9596869c7a487554507cb8bdca17584b8671112b23f9e225ba35c8";
    pub const DEFAULT_TIMEOUT: f64 = 300.0;

    pub fn new(
        executable_locator: ExecutableLocator,
        command_runner: Option<CommandRunner>,
        timeout: f64,
        working_directory: Option<PathBuf>,
        runtime_home: Option<PathBuf>,
    ) -> Self {
        let directory = working_directory.clone();
        let invoke_command = command_runner.unwrap_or_else(|| {
            Arc::new(move |executable: PathBuf, arguments: Vec<String>, cancel: CancellationToken| {
                let directory = directory.clone();
                let profile = runtime_home
                    .clone()
                    .map_or(ProcessProfile::Standard, |runtime_home| ProcessProfile::Codex { runtime_home });
                Box::pin(async move {
                    let result = run_process(
                        &executable,
                        &arguments,
                        timeout,
                        directory.as_deref(),
                        &profile,
                        DEFAULT_MAXIMUM_OUTPUT_BYTES,
                        &cancel,
                    )
                    .await?;
                    if result.exit_code != 0 {
                        return Err(RuntimeError::execution(format!(
                            "codex exited {}: {}",
                            result.exit_code, result.stderr
                        )));
                    }
                    Ok(result.stdout)
                }) as BoxFuture<'static, Result<String, RuntimeError>>
            })
        });
        Self { locate_executable: executable_locator, invoke_command, working_directory }
    }

    pub async fn authentication_status(
        executable: &Path,
        runtime_home: Option<&Path>,
        cancel: &CancellationToken,
    ) -> Result<RuntimeAuthenticationStatus, RuntimeError> {
        check(cancel)?;
        let Some(runtime_home) = runtime_home else {
            return Ok(RuntimeAuthenticationStatus::unknown("Perry could not prepare its Codex runtime directory"));
        };
        let profile = ProcessProfile::Codex { runtime_home: runtime_home.to_path_buf() };
        let arguments = ["login".to_owned(), "status".to_owned()];
        let result = async {
            let output = run_process(
                executable,
                &arguments,
                LOGIN_STATUS_TIMEOUT,
                None,
                &profile,
                DEFAULT_MAXIMUM_OUTPUT_BYTES,
                cancel,
            )
            .await?;
            check(cancel)?;
            Ok(Self::authentication_status_from(&output.stderr, output.exit_code))
        }
        .await;
        match result {
            Err(RuntimeError::Cancelled) => Err(RuntimeError::Cancelled),
            Err(_) => Ok(RuntimeAuthenticationStatus::unknown("Codex could not verify its official login state")),
            Ok(status) => Ok(status),
        }
    }

    pub fn authentication_status_from(stderr: &str, exit_code: i32) -> RuntimeAuthenticationStatus {
        let lines: Vec<&str> =
            stderr.split(is_newline).filter(|line| !line.is_empty()).map(perry_core::text::trim).collect();
        let signed_in = lines
            .iter()
            .filter(|line| {
                same_text(line, "Logged in using ChatGPT")
                    || same_text(line, "Logged in using access token")
                    || (perry_core::text::has_prefix(line, API_KEY_PREFIX)
                        && perry_core::text::character_count(line) > perry_core::text::character_count(API_KEY_PREFIX))
            })
            .count();
        let signed_out = lines.iter().filter(|line| same_text(line, "Not logged in")).count();
        if exit_code == 0 && signed_in == 1 && signed_out == 0 {
            return RuntimeAuthenticationStatus::Authenticated;
        }
        if exit_code == 1 && signed_out == 1 && signed_in == 0 {
            return RuntimeAuthenticationStatus::Missing;
        }
        RuntimeAuthenticationStatus::unknown("Codex returned an unrecognized login status")
    }

    pub async fn run_coding_task(&self, prompt: &str, cancel: &CancellationToken) -> Result<String, RuntimeError> {
        if self.working_directory.is_none() {
            return Err(RuntimeError::execution("delegated execution requires an explicit workspace boundary"));
        }
        let output = self
            .invoke(
                &[
                    "exec",
                    "--json",
                    "--skip-git-repo-check",
                    "-s",
                    "workspace-write",
                    "--ephemeral",
                    "--ignore-user-config",
                    prompt,
                ],
                cancel,
            )
            .await?;
        Ok(Self::final_message(&output).unwrap_or(output))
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

    /// The text of the last `agent_message` item in `codex exec --json` output.
    pub fn final_message(jsonl_output: &str) -> Option<String> {
        jsonl_output.split(is_line_separator).rev().find_map(agent_message)
    }

    /// The Codex binary bundled in Perry's resources. No override or `PATH` lookup is honored.
    pub fn bundled_locator(resources: &Path) -> Result<PathBuf, CliUnavailableError> {
        let name = if cfg!(windows) { "codex.exe" } else { "codex" };
        let bundled = resources.join("CodexRuntime").join("bin").join(name);
        if is_executable_file(&bundled) {
            return Ok(bundled);
        }
        Err(CliUnavailableError { searched_paths: vec![bundled.to_string_lossy().into_owned()] })
    }
}

fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

fn is_line_separator(c: char) -> bool {
    is_newline(c)
}

fn optional_string(object: &serde_json::Map<String, Value>, key: &str) -> Result<Option<String>, ()> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(()),
    }
}

/// `CodexJSONLEvent`: `Ok(None)` when the line decodes but holds no agent message,
/// `Err` when the line does not decode.
fn decode_event(line: &str) -> Result<Option<String>, ()> {
    let value: Value = serde_json::from_str(line).map_err(|_| ())?;
    let top = value.as_object().ok_or(())?;
    let Some(message) = top.get("msg").and_then(Value::as_object) else { return Ok(None) };
    if optional_string(message, "type")?.as_deref() != Some("item.completed") {
        return Ok(None);
    }
    let Some(payload) = message.get("payload").and_then(Value::as_object) else { return Ok(None) };
    if optional_string(payload, "type")?.as_deref() != Some("agent_message") {
        return Ok(None);
    }
    if let Some(text) = optional_string(payload, "text")?
        && !text.is_empty()
    {
        return Ok(Some(text));
    }
    let blocks = match payload.get("content") {
        Some(Value::Array(blocks)) => blocks,
        _ => return Ok(None),
    };
    let mut joined = String::new();
    for block in blocks {
        let Some(block) = block.as_object() else { return Ok(None) };
        match optional_string(block, "text") {
            Ok(Some(text)) => joined.push_str(&text),
            Ok(None) => {}
            Err(()) => return Ok(None),
        }
    }
    Ok(Some(joined))
}

fn agent_message(line: &str) -> Option<String> {
    decode_event(line).ok().flatten()
}
