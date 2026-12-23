//! `DiagnosticsReporter`: a redacted JSON summary of Perry's state for a bug report. It counts
//! activity, transcripts and memories; it never includes their text.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use perry_core::activity_log::ActivityEntry;
use perry_core::date::Date;
use perry_core::permission_probe::PermissionSnapshot;
use perry_core::transcript_store::TranscriptEntry;
use perry_guide::memory_store::{Category, MemoryConfiguration, MemoryRecord};
use serde::Serialize;

pub struct DiagnosticsInputs<'a> {
    pub version: &'a str,
    pub build: &'a str,
    pub operating_system: String,
    pub activity: &'a [ActivityEntry],
    pub transcripts: &'a [TranscriptEntry],
    pub memory_configuration: &'a MemoryConfiguration,
    pub memory_records: &'a [MemoryRecord],
    pub permissions: PermissionSnapshot,
    pub codex_bundled: bool,
    pub claude_installed: bool,
    pub codex_log: Option<&'a Path>,
    pub home: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    generated_at: String,
    app: AppInfo,
    permissions: PermissionInfo,
    runtimes: RuntimeInfo,
    activity: ActivityInfo,
    transcripts: TranscriptInfo,
    memory: MemoryInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex_log_tail: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    build: String,
    operating_system: String,
    architecture: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionInfo {
    accessibility: bool,
    screen_recording: &'static str,
    microphone: &'static str,
    input_monitoring: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeInfo {
    bundled_codex: bool,
    installed_claude_code: bool,
    private_local_planner: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ActivityInfo {
    total: usize,
    outcomes: BTreeMap<&'static str, usize>,
    tiers: BTreeMap<&'static str, usize>,
    verified: usize,
    needs_checking: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TranscriptInfo {
    total: usize,
    outcomes: BTreeMap<&'static str, usize>,
    verified: usize,
    needs_checking: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MemoryInfo {
    enabled: bool,
    enabled_categories: Vec<&'static str>,
    record_counts: BTreeMap<&'static str, usize>,
}

fn counts(values: impl Iterator<Item = &'static str>) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for value in values {
        *counts.entry(value).or_default() += 1;
    }
    counts
}

fn verification(values: impl Iterator<Item = Option<bool>> + Clone) -> (usize, usize) {
    (values.clone().filter(|value| *value == Some(true)).count(), values.filter(|value| *value == Some(false)).count())
}

const fn architecture() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        "unknown"
    }
}

/// `DiagnosticsReporter.makeData`: pretty JSON with sorted keys.
pub fn report(inputs: &DiagnosticsInputs<'_>) -> serde_json::Result<String> {
    let (activity_verified, activity_unchecked) = verification(inputs.activity.iter().map(|entry| entry.verified));
    let (transcripts_verified, transcripts_unchecked) =
        verification(inputs.transcripts.iter().map(|entry| entry.verified));
    let report = Report {
        generated_at: Date::now().iso8601(),
        app: AppInfo {
            version: inputs.version.to_owned(),
            build: inputs.build.to_owned(),
            operating_system: inputs.operating_system.clone(),
            architecture: architecture(),
        },
        permissions: PermissionInfo {
            accessibility: inputs.permissions.accessibility,
            screen_recording: inputs.permissions.screen_recording.raw_value(),
            microphone: inputs.permissions.microphone.raw_value(),
            input_monitoring: inputs.permissions.input_monitoring,
        },
        runtimes: RuntimeInfo {
            bundled_codex: inputs.codex_bundled,
            installed_claude_code: inputs.claude_installed,
            private_local_planner: true,
        },
        activity: ActivityInfo {
            total: inputs.activity.len(),
            outcomes: counts(inputs.activity.iter().map(|entry| entry.outcome.raw_value())),
            tiers: counts(inputs.activity.iter().map(|entry| entry.tier.raw_value())),
            verified: activity_verified,
            needs_checking: activity_unchecked,
        },
        transcripts: TranscriptInfo {
            total: inputs.transcripts.len(),
            outcomes: counts(inputs.transcripts.iter().map(|entry| entry.outcome.raw_value())),
            verified: transcripts_verified,
            needs_checking: transcripts_unchecked,
        },
        memory: MemoryInfo {
            enabled: inputs.memory_configuration.enabled,
            enabled_categories: Category::ALL
                .into_iter()
                .filter(|category| inputs.memory_configuration.category_toggles.get(category) == Some(&true))
                .map(Category::raw_value)
                .collect(),
            record_counts: counts(inputs.memory_records.iter().map(|record| record.category.raw_value())),
        },
        codex_log_tail: inputs.codex_log.and_then(|path| redacted_log_tail(path, inputs.home, 32 * 1024)),
    };
    let mut value = serde_json::to_value(&report)?;
    value.sort_all_objects();
    serde_json::to_string_pretty(&value)
}

/// The last `byte_limit` bytes of the log from its first whole line, with the home folder as `~`
/// and secrets after `bearer `, `sk-`, `api_key=` or `token=` replaced.
pub fn redacted_log_tail(path: &Path, home: &str, byte_limit: u64) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let size = file.seek(SeekFrom::End(0)).ok()?;
    let start = size.saturating_sub(byte_limit);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let mut text = String::from_utf8(bytes).ok()?;
    if text.is_empty() {
        return None;
    }
    if start > 0
        && let Some(newline) = text.find('\n')
    {
        text = text[newline + 1..].to_owned();
    }
    if !home.is_empty() {
        text = text.replace(home, "~");
    }
    Some(redact(&text))
}

fn secret_prefix(rest: &str) -> Option<usize> {
    let lower = rest.to_ascii_lowercase();
    if let Some(after) = lower.strip_prefix("bearer") {
        let spaces = after.len() - after.trim_start().len();
        return (spaces > 0).then_some(6 + spaces);
    }
    if lower.starts_with("sk-") {
        return Some(3);
    }
    let keyed = |name_len: usize| -> Option<usize> {
        let after = &lower[name_len..];
        let separator = after.chars().next().filter(|c| *c == '=' || *c == ':')?;
        let after = &after[separator.len_utf8()..];
        Some(name_len + 1 + (after.len() - after.trim_start().len()))
    };
    for name in ["api_key", "api-key", "apikey", "token"] {
        if lower.starts_with(name) {
            return keyed(name.len());
        }
    }
    None
}

fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if let Some(prefix) = secret_prefix(rest) {
            let secret = rest[prefix..].find(char::is_whitespace).unwrap_or(rest.len() - prefix);
            if secret > 0 {
                out.push_str(&rest[..prefix]);
                out.push_str("⟨redacted⟩");
                index += prefix + secret;
                continue;
            }
        }
        let next = rest.chars().next().map_or(1, char::len_utf8);
        out.push_str(&rest[..next]);
        index += next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn test_secrets_in_the_log_tail_are_redacted() {
        assert_eq!(
            redact("auth Bearer abc.def ok sk-123 api_key= xyz TOKEN:t1 tokens"),
            "auth Bearer ⟨redacted⟩ ok sk-⟨redacted⟩ api_key= ⟨redacted⟩ TOKEN:⟨redacted⟩ tokens"
        );
    }
}
