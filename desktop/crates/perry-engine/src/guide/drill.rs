//! `GuideDrillRecorder`: with `--perry-guide-drill` or `--perry-guide-live`, each guide step,
//! status and finish is written to `PERRY_GUIDE_DRILL_STATE` (and appended to its `.log`) for
//! the lab's guide drill to read.

use std::io::Write;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use perry_guide::guide_engine::GuidePresentation;
use serde_json::{Value, json};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::args().any(|argument| argument == "--perry-guide-drill" || argument == "--perry-guide-live")
    })
}

fn state_path() -> std::path::PathBuf {
    std::env::var_os("PERRY_GUIDE_DRILL_STATE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("perry-guide-drill-state.json"))
}

fn next() -> u64 {
    SEQUENCE.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn presented(presentation: &GuidePresentation) {
    if !enabled() {
        return;
    }
    let target = presentation.target.as_ref();
    write(&json!({
        "seq": next(),
        "instruction": presentation.step.instruction,
        "done": false,
        "hasTarget": target.is_some(),
        "targetLabel": target.and_then(|target| target.label.clone()).unwrap_or_default(),
        "targetRole": target.map(|target| target.role.raw_value().to_owned()).unwrap_or_default(),
        "x": target.map_or(0.0, |target| target.frame.x),
        "y": target.map_or(0.0, |target| target.frame.y),
        "w": target.map_or(0.0, |target| target.frame.width),
        "h": target.map_or(0.0, |target| target.frame.height),
        "targetID": target.map(|target| target.stable_id.clone()).unwrap_or_default(),
        "postcondition": presentation.step.postcondition.as_ref().map(|postcondition| postcondition.to_json().to_string()).unwrap_or_default(),
    }));
}

pub fn status(status: &str) {
    if enabled() {
        write(&json!({ "seq": next(), "status": status }));
    }
}

pub fn finished() {
    if enabled() {
        write(&json!({ "seq": next(), "instruction": "", "done": true }));
    }
}

fn write(record: &Value) {
    let data = record.to_string();
    let path = state_path();
    let _ = std::fs::write(&path, &data);
    let mut log = path.into_os_string();
    log.push(".log");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(file, "{data}");
    }
}
