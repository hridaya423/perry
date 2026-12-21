#![allow(dead_code)]

use std::io;
use std::path::{Path, PathBuf};

use perry_core::Date;
use perry_core::transcript_store::{TranscriptEntry, TranscriptOutcome};
use perry_platform::{FileSystem, StdFileSystem};

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

pub fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

pub fn write(path: &Path, data: &[u8]) {
    std::fs::write(path, data).unwrap();
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}

pub fn json_object(path: &Path) -> serde_json::Map<String, serde_json::Value> {
    match serde_json::from_slice(&read(path)).unwrap() {
        serde_json::Value::Object(object) => object,
        other => panic!("expected a JSON object, got {other}"),
    }
}

pub fn prefix_half(data: &[u8]) -> Vec<u8> {
    data[..std::cmp::max(1, data.len() / 2)].to_vec()
}

pub fn transcript(
    request: &str,
    summary: &str,
    outcome: TranscriptOutcome,
    started_at: Date,
    finished_at: Date,
    steps: &[&str],
    verified: Option<bool>,
) -> TranscriptEntry {
    TranscriptEntry {
        id: uuid::Uuid::new_v4(),
        session_id: uuid::Uuid::new_v4(),
        request: request.into(),
        app_bundle_id: None,
        summary: summary.into(),
        outcome,
        started_at,
        finished_at,
        steps: steps.iter().map(|step| step.to_string()).collect(),
        verified,
        provider_route: None,
    }
}

#[derive(Debug, Default)]
pub struct RejectingMoveFileSystem;

impl FileSystem for RejectingMoveFileSystem {
    fn exists(&self, path: &Path) -> bool {
        StdFileSystem.exists(path)
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        StdFileSystem.read(path)
    }
    fn write_atomic(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        StdFileSystem.write_atomic(path, data)
    }
    fn append(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        StdFileSystem.append(path, data)
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        StdFileSystem.create_dir_all(path)
    }
    fn move_item(&self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::Error::other("RejectingMoveFileSystem"))
    }
    fn copy_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdFileSystem.copy_file(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        StdFileSystem.remove(path)
    }
    fn list_dir(&self, path: &Path) -> io::Result<Vec<PathBuf>> {
        StdFileSystem.list_dir(path)
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct TurnTranscript {
    pub t: f64,
    pub text: String,
    #[serde(rename = "lastWordEnd")]
    pub last_word_end: f64,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct TurnFixture {
    pub name: String,
    pub frames: Vec<Vec<f64>>,
    pub transcripts: Vec<TurnTranscript>,
    #[serde(rename = "speechEnd")]
    pub speech_end: Option<f64>,
}

pub fn turn_fixtures() -> Vec<TurnFixture> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(fixtures().join("turns"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .collect();
    paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    paths.iter().map(|path| serde_json::from_slice(&read(path)).unwrap()).collect()
}
