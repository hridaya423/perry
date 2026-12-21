//! Text from PDF files, in place of PDFKit.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::child_process::{LaunchRequest, ProcessLauncher, SignalTarget, StopSignal, SystemProcessLauncher};
use crate::service::{ServiceError, ServiceResult};

pub trait PdfText: Send + Sync {
    fn text(&self, path: &Path) -> ServiceResult<String>;
    /// Loads the reader ahead of the first [`PdfText::text`] call. Blocks; call it off the main thread.
    fn warm_up(&self) -> ServiceResult<()> {
        Ok(())
    }
}

/// The largest text the helper may print, in bytes.
pub const MAX_OUTPUT: usize = 8 << 20;
/// How much of the helper's error output is kept, from its end, to explain a failure.
const STDERR_KEPT: usize = 4096;
/// The line the helper writes to its error output once pdfium is loaded and
/// before it opens the file; the read limit starts there.
pub const READY: &str = "perry-pdf-text: ready";
/// How long the helper may take to start and load pdfium. On Windows a cold
/// start was measured at 26 s for a launch that took 29 ms warm, so the
/// 20 s read limit cannot also cover it.
pub const STARTUP_LIMIT: Duration = Duration::from_secs(120);

/// `PDFDocument.page(at:).string` for every page, as `DocumentTools.openFileText` joins them:
/// `[Page n]` and the page's text, pages without text left out, joined by a blank line.
pub fn join_pages(pages: impl IntoIterator<Item = String>) -> String {
    pages
        .into_iter()
        .enumerate()
        .filter(|(_, text)| !text.is_empty())
        .map(|(index, text)| format!("[Page {}]\n{text}", index + 1))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Reads PDFs with pdfium in a separate process, the `perry-pdf-text` helper, so a hostile file
/// that crashes or hangs pdfium ends only the helper. The helper runs in its own process group
/// or job and may print at most `MAX_OUTPUT` bytes. It is killed `timeout` after it reports
/// [`READY`], when the file is the cause, or after [`STARTUP_LIMIT`] if it never does.
#[derive(Debug, Clone)]
pub struct PdfiumText {
    helper: PathBuf,
    leading_arguments: Vec<String>,
    environment: BTreeMap<String, String>,
    timeout: Duration,
    startup_limit: Duration,
}

impl PdfiumText {
    /// `helper` is the `perry-pdf-text` binary; `library_dir` holds the bundled pdfium library.
    pub fn new(helper: &Path, library_dir: &Path) -> Self {
        Self::with_helper(helper, vec![library_dir.to_string_lossy().into_owned()])
    }

    /// Runs `helper` with `leading_arguments` and then the PDF's path.
    pub fn with_helper(helper: &Path, leading_arguments: Vec<String>) -> Self {
        let environment = ["PATH", "SystemRoot", "SYSTEMROOT", "TMP", "TEMP", "TMPDIR", "LANG"]
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
            .collect();
        Self {
            helper: helper.to_owned(),
            leading_arguments,
            environment,
            timeout: Duration::from_secs(20),
            startup_limit: STARTUP_LIMIT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_startup_limit(mut self, limit: Duration) -> Self {
        self.startup_limit = limit;
        self
    }

    /// Starts the helper once with no file, so it and pdfium are loaded from
    /// disk and scanned before a person's first PDF. Call it at launch, off
    /// the main thread.
    pub fn warm_up(&self) -> ServiceResult<()> {
        let request = LaunchRequest {
            executable: self.helper.clone(),
            arguments: self.leading_arguments.clone(),
            working_directory: None,
            environment: self.environment.clone(),
        };
        let child = SystemProcessLauncher.launch(&request).map_err(|error| ServiceError::Failed(error.to_string()))?;
        let group = SignalTarget::Group(child.group().unwrap_or(child.id()));
        let deadline = Instant::now() + self.startup_limit;
        loop {
            match child.try_wait().map_err(|error| ServiceError::Failed(error.to_string()))? {
                Some(0) => return Ok(()),
                Some(status) => return Err(ServiceError::Failed(format!("the PDF reader exited with status {status}"))),
                None if Instant::now() >= deadline => {
                    let _ = child.send(group, StopSignal::Kill);
                    let _ = child.wait();
                    return Err(ServiceError::Failed("the PDF reader did not start in time".into()));
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

fn failed(path: &Path, why: impl std::fmt::Display) -> ServiceError {
    ServiceError::Failed(format!("{} is not a readable PDF: {why}", path.display()))
}

/// What the helper showed before it failed: when its first output came, and
/// the last line it wrote to its error output.
#[derive(Default)]
struct Witness {
    first_output: Mutex<Option<Duration>>,
    ready: Mutex<Option<Instant>>,
    stderr: Mutex<Vec<u8>>,
}

impl Witness {
    fn explain(&self, why: &str) -> String {
        let first = match *self.first_output.lock().unwrap_or_else(|poison| poison.into_inner()) {
            Some(after) => format!("first output after {} ms", after.as_millis()),
            None => "no output".to_owned(),
        };
        let first = match self.ready_at() {
            Some(_) => first,
            None => format!("{first}, pdfium never loaded"),
        };
        let stderr = self.stderr.lock().unwrap_or_else(|poison| poison.into_inner());
        let text = String::from_utf8_lossy(&stderr);
        match text.lines().map(str::trim).rfind(|line| !line.is_empty()) {
            Some(line) => format!("{why} ({first}; it said: {})", line.chars().take(200).collect::<String>()),
            None => format!("{why} ({first})"),
        }
    }

    fn keep_stderr(&self, mut stderr: impl Read) {
        let mut buffer = [0u8; 1024];
        while let Ok(read) = stderr.read(&mut buffer) {
            if read == 0 {
                return;
            }
            let mut kept = self.stderr.lock().unwrap_or_else(|poison| poison.into_inner());
            kept.extend_from_slice(&buffer[..read]);
            let mut ready = self.ready.lock().unwrap_or_else(|poison| poison.into_inner());
            if ready.is_none() && String::from_utf8_lossy(&kept).contains(READY) {
                *ready = Some(Instant::now());
            }
            let excess = kept.len().saturating_sub(STDERR_KEPT);
            kept.drain(..excess);
        }
    }

    fn ready_at(&self) -> Option<Instant> {
        *self.ready.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn read_stdout(&self, mut stdout: impl Read, started: Instant) -> std::io::Result<Vec<u8>> {
        let mut output = Vec::new();
        let mut buffer = [0u8; 8192];
        while output.len() <= MAX_OUTPUT {
            let read = stdout.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            self.first_output.lock().unwrap_or_else(|poison| poison.into_inner()).get_or_insert(started.elapsed());
            output.extend_from_slice(&buffer[..read]);
        }
        Ok(output)
    }
}

impl PdfText for PdfiumText {
    fn warm_up(&self) -> ServiceResult<()> {
        PdfiumText::warm_up(self)
    }

    fn text(&self, path: &Path) -> ServiceResult<String> {
        let mut arguments = self.leading_arguments.clone();
        arguments.push(path.to_string_lossy().into_owned());
        let request = LaunchRequest {
            executable: self.helper.clone(),
            arguments,
            working_directory: None,
            environment: self.environment.clone(),
        };
        let started = Instant::now();
        let child = SystemProcessLauncher.launch(&request).map_err(|error| failed(path, error))?;
        let group = SignalTarget::Group(child.group().unwrap_or(child.id()));
        let stdout = child.take_stdout().ok_or_else(|| failed(path, "no output"))?;
        let witness = Arc::new(Witness::default());
        let stderr_reader = child.take_stderr().map(|stderr| {
            let witness = witness.clone();
            std::thread::spawn(move || witness.keep_stderr(stderr))
        });
        let stdout_witness = witness.clone();
        let reader = std::thread::spawn(move || stdout_witness.read_stdout(stdout, started));
        let explain = |why: &str| {
            if let Some(stderr_reader) = &stderr_reader {
                let settle = Instant::now() + Duration::from_millis(200);
                while !stderr_reader.is_finished() && Instant::now() < settle {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            failed(path, witness.explain(why))
        };
        let mut output_closed: Option<Instant> = None;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|error| failed(path, error))? {
                break Some(status);
            }
            let now = Instant::now();
            if reader.is_finished() && output_closed.get_or_insert(now).elapsed() >= Duration::from_secs(1) {
                break None;
            }
            let (deadline, why) = match witness.ready_at() {
                Some(ready) => (ready + self.timeout, "reading it took too long"),
                None => (started + self.startup_limit, "the PDF reader did not start in time"),
            };
            if now >= deadline {
                let _ = child.send(group, StopSignal::Kill);
                let _ = child.wait();
                return Err(explain(why));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let _ = child.send(group, StopSignal::Kill);
        let _ = child.wait();
        let output = reader.join().map_err(|_| failed(path, "the reader thread panicked"))?.map_err(|error| failed(path, error))?;
        if output.len() > MAX_OUTPUT {
            return Err(failed(path, "its text is too long"));
        }
        match status {
            Some(0) => {}
            Some(status) => return Err(explain(&format!("the PDF reader exited with status {status}"))),
            None => return Err(explain("the PDF reader stopped printing but did not exit")),
        }
        String::from_utf8(output).map_err(|_| failed(path, "the PDF reader printed text that is not UTF-8"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> PdfiumText {
        if cfg!(windows) {
            PdfiumText::with_helper(
                Path::new("powershell.exe"),
                vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), format!("{script};#")],
            )
        } else {
            PdfiumText::with_helper(Path::new("/bin/sh"), vec!["-c".into(), script.into(), "sh".into()])
        }
    }

    fn script(windows: &str, unix: &str) -> PdfiumText {
        shell(if cfg!(windows) { windows } else { unix })
    }

    #[test]
    fn a_helper_that_crashes_hangs_floods_or_fails_gives_an_error_not_a_crash() {
        let pdf = Path::new("hostile.pdf");
        let crash = script("exit -1073741819", "kill -SEGV $$");
        assert!(matches!(crash.text(pdf), Err(ServiceError::Failed(_))));
        let started = Instant::now();
        let hang = script(
            "[Console]::Error.WriteLine('perry-pdf-text: ready'); Start-Sleep 60",
            "echo 'perry-pdf-text: ready' >&2; sleep 60",
        )
        .with_timeout(Duration::from_secs(3));
        let error = hang.text(pdf).unwrap_err();
        assert!(error.to_string().contains("took too long"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(30));
        let flood = script("[Console]::Out.Write('x' * 9000000)", "head -c 9000000 /dev/zero | tr '\\0' x");
        let error = flood.text(pdf).unwrap_err();
        assert!(error.to_string().contains("too long"), "{error}");
        assert!(matches!(script("exit 2", "exit 2").text(pdf), Err(ServiceError::Failed(_))));
        let complaint = script("[Console]::Error.WriteLine('pdfium: bad xref'); exit 3", "echo 'pdfium: bad xref' >&2; exit 3");
        let error = complaint.text(pdf).unwrap_err().to_string();
        assert!(error.contains("it said: pdfium: bad xref") && error.contains("no output"), "{error}");
        let never_starts = script("Start-Sleep 60", "sleep 60").with_startup_limit(Duration::from_secs(3));
        let error = never_starts.text(pdf).unwrap_err().to_string();
        assert!(error.contains("did not start in time") && error.contains("pdfium never loaded"), "{error}");
        let fine = script("[Console]::Out.Write(\"[Page 1]`nhello\")", "printf '[Page 1]\\nhello'");
        assert_eq!(fine.text(pdf).unwrap(), "[Page 1]\nhello");
    }

    #[test]
    fn a_slow_cold_start_does_not_count_against_the_read_limit() {
        let cold = script(
            "Start-Sleep 5; [Console]::Error.WriteLine('perry-pdf-text: ready'); [Console]::Out.Write(\"[Page 1]`nhello\")",
            "sleep 5; echo 'perry-pdf-text: ready' >&2; printf '[Page 1]\\nhello'",
        )
        .with_timeout(Duration::from_secs(2));
        assert_eq!(cold.text(Path::new("cold.pdf")).unwrap(), "[Page 1]\nhello");
    }

    #[test]
    fn pages_join_as_document_tools_joins_them() {
        let pages = ["First".to_owned(), String::new(), "Third\nline".to_owned()];
        assert_eq!(join_pages(pages), "[Page 1]\nFirst\n\n[Page 3]\nThird\nline");
        assert_eq!(join_pages(Vec::<String>::new()), "");
    }
}
