//! `PerformanceSampleLog` and `PerfMark`: latency markers and samples appended as JSON lines to the
//! file `PERRY_PERFORMANCE_EVENT_LOG` names, for `scripts/lab/latency-report.py`.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PerformanceSample {
    pub metric_id: String,
    pub collector: String,
    pub unit: String,
    pub value: f64,
    pub scenario: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RealtimeTaskSnapshot {
    pub sequence: i64,
    pub session_generation: i64,
    pub utterance_generation: i64,
    pub active: i64,
    pub started: i64,
    pub finished: i64,
    pub active_by_role: BTreeMap<String, i64>,
    pub started_by_role: BTreeMap<String, i64>,
    pub finished_by_role: BTreeMap<String, i64>,
}

#[derive(Serialize)]
struct Stamped<'a, T: Serialize> {
    #[serde(flatten)]
    entry: &'a T,
    captured_at: String,
}

#[derive(Serialize)]
struct Marker<'a> {
    name: &'a str,
}

pub struct PerformanceSampleLog {
    file: PathBuf,
    markers: PathBuf,
    tasks: PathBuf,
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn whole_seconds(date: DateTime<Utc>) -> String {
    date.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn fractional(date: DateTime<Utc>) -> String {
    date.to_rfc3339_opts(SecondsFormat::Millis, true)
}

impl PerformanceSampleLog {
    /// Refuses a relative path, as Swift does.
    pub fn new(file: impl Into<PathBuf>) -> std::io::Result<Self> {
        let file = file.into();
        if !file.is_absolute() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the log path must be absolute"));
        }
        Ok(Self { markers: with_suffix(&file, ".markers.jsonl"), tasks: with_suffix(&file, ".tasks.jsonl"), file })
    }

    /// The log `PERRY_PERFORMANCE_EVENT_LOG` names, or `None` when it is unset or blank.
    pub fn configured(variable: Option<&str>) -> std::io::Result<Option<Self>> {
        match variable.map(str::trim).filter(|path| !path.is_empty()) {
            Some(path) => Self::new(path).map(Some),
            None => Ok(None),
        }
    }

    pub fn append_sample(&self, sample: &PerformanceSample, at: DateTime<Utc>) -> std::io::Result<()> {
        append(&self.file, &Stamped { entry: sample, captured_at: whole_seconds(at) })
    }

    pub fn append_marker(&self, name: &str, at: DateTime<Utc>) -> std::io::Result<()> {
        append(&self.markers, &Stamped { entry: &Marker { name }, captured_at: fractional(at) })
    }

    pub fn append_task(&self, snapshot: &RealtimeTaskSnapshot, at: DateTime<Utc>) -> std::io::Result<()> {
        append(&self.tasks, &Stamped { entry: snapshot, captured_at: fractional(at) })
    }
}

fn append(path: &Path, entry: &impl Serialize) -> std::io::Result<()> {
    let mut value = serde_json::to_value(entry).map_err(std::io::Error::other)?;
    value.sort_all_objects();
    let mut line = serde_json::to_vec(&value).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&line)?;
    file.sync_all()
}

type Mark = (String, DateTime<Utc>);

fn writer() -> Option<&'static Sender<Mark>> {
    static WRITER: OnceLock<Option<Sender<Mark>>> = OnceLock::new();
    WRITER
        .get_or_init(|| {
            let log = PerformanceSampleLog::configured(std::env::var("PERRY_PERFORMANCE_EVENT_LOG").ok().as_deref())
                .ok()??;
            let (sender, receiver) = channel::<Mark>();
            std::thread::Builder::new()
                .name("perry-perf-log".into())
                .spawn(move || {
                    for (name, at) in receiver {
                        let _ = log.append_marker(&name, at);
                    }
                })
                .ok()?;
            Some(sender)
        })
        .as_ref()
}

/// `PerfMark.mark`: appends `name` to the marker log when one is configured, in order, on one writer
/// thread, as Swift's log actor does.
pub fn mark(name: &str) {
    if let Some(writer) = writer() {
        let _ = writer.send((name.to_owned(), Utc::now()));
    }
}

/// Marks `begin` now and `end` when dropped, as Swift's `PerfMark.mark` paired with `defer`.
pub fn span(begin: &str, end: &'static str) -> Span {
    mark(begin);
    Span(end)
}

pub struct Span(&'static str);

impl Drop for Span {
    fn drop(&mut self) {
        mark(self.0);
    }
}
