//! `LocalBenchmark`: picks the largest local model that answers fast enough on this machine.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;

use perry_brain::model_fit::ThermalState;
use perry_platform::FileSystem;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conditions {
    pub on_battery: bool,
    pub low_power_mode: bool,
    pub thermal_state: ThermalState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Postponement {
    OnBattery,
    LowPowerMode,
    TooHot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rung {
    pub model: String,
    #[serde(rename = "activeGB")]
    pub active_gb: f64,
}

impl Rung {
    pub fn new(model: impl Into<String>, active_gb: f64) -> Self {
        Self { model: model.into(), active_gb }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub reference_turn_seconds: f64,
    pub decode_tokens_per_second: f64,
}

impl Limits {
    pub const INTERACTIVE: Limits = Limits { reference_turn_seconds: 6.0, decode_tokens_per_second: 15.0 };
    pub const DEEP: Limits = Limits { reference_turn_seconds: 20.0, decode_tokens_per_second: 8.0 };
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    pub load_seconds: f64,
    pub cold_turn_seconds: f64,
    pub reference_turn_seconds: f64,
    pub decode_tokens_per_second: f64,
    #[serde(rename = "peakMemoryGB")]
    pub peak_memory_gb: f64,
    pub tool_calls_passed: i64,
    pub new_page_outs: i64,
}

impl Measurement {
    pub fn prefix_cache_works(&self) -> bool {
        self.reference_turn_seconds <= self.cold_turn_seconds * 0.7
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub rung: Rung,
    pub measurement: Measurement,
    pub accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<Rung>,
    pub attempts: Vec<Attempt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub fingerprint: BTreeMap<String, String>,
    pub engine_version: String,
    pub model_hash: String,
    pub interactive: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep: Option<Outcome>,
    #[serde(default, rename = "useMTP", skip_serializing_if = "Option::is_none")]
    pub use_mtp: Option<bool>,
}

pub const TOOL_CALL_COUNT: i64 = 5;
pub const MAX_STEP_DOWNS: usize = 3;
pub const FIT_SHARE: f64 = 0.75;

pub fn postponement(conditions: Conditions) -> Option<Postponement> {
    if conditions.on_battery {
        return Some(Postponement::OnBattery);
    }
    if conditions.low_power_mode {
        return Some(Postponement::LowPowerMode);
    }
    if matches!(conditions.thermal_state, ThermalState::Serious | ThermalState::Critical) {
        return Some(Postponement::TooHot);
    }
    None
}

pub fn start_index(rungs: &[Rung], preferred: usize, working_set_gb: f64) -> Option<usize> {
    (preferred..rungs.len()).find(|index| rungs[*index].active_gb <= working_set_gb * FIT_SHARE)
}

pub fn accepts(measurement: &Measurement, limits: Limits, working_set_gb: f64) -> bool {
    measurement.reference_turn_seconds <= limits.reference_turn_seconds
        && measurement.decode_tokens_per_second >= limits.decode_tokens_per_second
        && measurement.peak_memory_gb <= working_set_gb * FIT_SHARE
        && measurement.new_page_outs == 0
        && measurement.tool_calls_passed == TOOL_CALL_COUNT
}

pub async fn run<F, Fut, E>(
    rungs: &[Rung],
    preferred: usize,
    limits: Limits,
    working_set_gb: f64,
    mut measure: F,
) -> Result<Outcome, E>
where
    F: FnMut(Rung) -> Fut,
    Fut: Future<Output = Result<Measurement, E>>,
{
    let Some(start) = start_index(rungs, preferred, working_set_gb) else {
        return Ok(Outcome { chosen: None, attempts: Vec::new() });
    };
    let mut attempts = Vec::new();
    for rung in rungs[start..].iter().take(MAX_STEP_DOWNS + 1) {
        let measurement = measure(rung.clone()).await?;
        let accepted = accepts(&measurement, limits, working_set_gb);
        attempts.push(Attempt { rung: rung.clone(), measurement, accepted });
        if accepted {
            return Ok(Outcome { chosen: Some(rung.clone()), attempts });
        }
    }
    Ok(Outcome { chosen: None, attempts })
}

pub fn keeps_mtp(plain: f64, with_mtp: f64) -> bool {
    with_mtp <= plain * 0.85
}

pub fn summary(outcome: &Outcome) -> Option<String> {
    let accepted = outcome.attempts.iter().rev().find(|attempt| attempt.accepted)?;
    let seconds = (accepted.measurement.reference_turn_seconds.round() as i64).max(1);
    Some(format!(
        "Perry answers screen questions in about {seconds} second{} on this {}.",
        if seconds == 1 { "" } else { "s" },
        perry_core::machine::COMPUTER
    ))
}

pub fn save(record: &Record, path: &Path) -> std::io::Result<()> {
    let data = perry_core::json::encode(record, perry_core::json::Format::PRETTY_SORTED)?;
    perry_platform::StdFileSystem.write_atomic(path, &data)
}

pub fn load(path: &Path) -> Option<Record> {
    let data = std::fs::read(path).ok()?;
    perry_core::json::decode(&data).ok()
}

pub fn needs_rerun(
    record: Option<&Record>,
    fingerprint: &BTreeMap<String, String>,
    engine_version: &str,
    model_hash: &str,
) -> bool {
    let Some(record) = record else { return true };
    record.fingerprint.get("osBuild") != fingerprint.get("osBuild")
        || record.engine_version != engine_version
        || record.model_hash != model_hash
}
