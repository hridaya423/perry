mod common;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::Utc;
use common::*;
use perry_core::activity_log::{ActivityEntry, ActivityLog, ActivityOutcome};
use perry_core::dictation_backup::{DictationBackupStore, Entry};
use perry_core::end_of_turn_detector::{EndOfTurnDetector, Event, Parameters};
use perry_core::integration_descriptor::{CredentialReference, IntegrationDescriptor};
use perry_core::transcript_store::{TranscriptEntry, TranscriptExportFormat, TranscriptOutcome, TranscriptStore};
use perry_core::trust_guard::{ActionDescriptor, ActionKind, GuardDecision, TrustGuard, WindowContext};
use perry_core::voice_configuration::{
    DictationLanguageMode, DictationPreferences, Dictionary, SpeechPreferences, VoiceDictionaryStore, insertion_text,
    normalize,
};
use perry_core::{Date, TrustTier, action_policy, dictation_learning, json, network_endpoint_policy, task_id};
use serde_json::{Map, Value};

const TRICKY: &str =
    "a/b \"q\" \\ tab\t nl\n cr\r bs\u{8} ff\u{c} c1\u{1} us\u{1f} del\u{7f} ls\u{2028} ps\u{2029} é 😀 \u{0}";

fn golden() -> PathBuf {
    fixtures().join("swift-golden")
}

fn golden_text(name: &str) -> String {
    String::from_utf8(read(&golden().join(name))).unwrap()
}

fn canonical(data: &[u8]) -> String {
    let value: Value = serde_json::from_slice(data).unwrap();
    String::from_utf8(json::encode(&value, json::Format::PRETTY_SORTED).unwrap()).unwrap()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

fn single_markdown(directory: &Path) -> Vec<u8> {
    let files: Vec<PathBuf> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    read(&files[0])
}

fn activity_entries() -> [ActivityEntry; 2] {
    [
        ActivityEntry {
            timestamp: Date::from_unix(1_724_700_000.75),
            ..ActivityEntry::new(
                "renamed 3 files in Finder",
                Some("com.apple.finder"),
                TrustTier::Yellow,
                ActivityOutcome::Allowed,
                true,
            )
        },
        ActivityEntry {
            timestamp: Date::from_unix(-1_000.25),
            verified: Some(true),
            ..ActivityEntry::new(TRICKY, None, TrustTier::Red, ActivityOutcome::Denied, false)
        },
    ]
}

#[test]
fn rust_writes_the_activity_log_byte_for_byte_like_swift() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("activity");
    let mut log = ActivityLog::new(Some(&directory));
    for entry in activity_entries() {
        assert!(log.record(entry));
    }
    assert_eq!(read(&directory.join("activity-log.json")), read(&golden().join("activity/activity-log.json")));
    assert_eq!(
        read(&directory.join("activity-log.json.backup")),
        read(&golden().join("activity/activity-log.json.backup"))
    );
    assert_eq!(log.export_data().unwrap(), read(&golden().join("activity-export.json")));

    let empty_directory = temp.path().join("activity-empty");
    assert!(ActivityLog::new(Some(&empty_directory)).wipe());
    assert_eq!(
        read(&empty_directory.join("activity-log.json")),
        read(&golden().join("activity-empty/activity-log.json"))
    );
}

#[test]
fn rust_loads_the_activity_log_swift_wrote() {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&golden().join("activity"), temp.path());
    let log = ActivityLog::new(Some(temp.path()));
    assert_eq!(log.last_persistence_error(), None);
    let mut expected = activity_entries();
    expected[0].timestamp = Date::from_unix(1_724_700_000.0);
    expected[1].timestamp = Date::from_unix(-1_001.0);
    assert_eq!(log.snapshot(), expected);
}

fn transcript_entries() -> [TranscriptEntry; 3] {
    let id = |text: &str| uuid::Uuid::parse_str(text).unwrap();
    [
        TranscriptEntry {
            id: id("11111111-2222-3333-4444-555555555555"),
            session_id: id("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"),
            request: "rename a file".into(),
            app_bundle_id: Some("com.apple.finder".into()),
            summary: "Renamed one file and verified it.".into(),
            outcome: TranscriptOutcome::Completed,
            started_at: Date::from_unix(1_724_700_000.0),
            finished_at: Date::from_unix(1_724_700_000.125),
            steps: vec!["rename notes.txt".into(), "verify".into()],
            verified: Some(true),
            provider_route: Some("claudeCode/claude-sonnet-5-5".into()),
        },
        TranscriptEntry {
            id: id("66666666-7777-8888-9999-000000000000"),
            session_id: id("BBBBBBBB-CCCC-DDDD-EEEE-FFFFFFFFFFFF"),
            request: TRICKY.into(),
            app_bundle_id: None,
            summary: "Stopped, \"quoted\", with, commas".into(),
            outcome: TranscriptOutcome::Stopped,
            started_at: Date::from_unix(1_724_700_010.5),
            finished_at: Date::from_unix(1_724_700_013.875),
            steps: vec![],
            verified: Some(false),
            provider_route: None,
        },
        TranscriptEntry {
            id: id("12345678-90AB-CDEF-1234-567890ABCDEF"),
            session_id: id("FEDCBA09-8765-4321-FEDC-BA0987654321"),
            request: "time travel".into(),
            app_bundle_id: Some("com.example.app".into()),
            summary: "Finished before it started.".into(),
            outcome: TranscriptOutcome::Failed,
            started_at: Date::from_unix(1_724_700_020.0),
            finished_at: Date::from_unix(1_724_700_019.995),
            steps: vec!["one".into()],
            verified: None,
            provider_route: None,
        },
    ]
}

#[test]
fn rust_writes_transcripts_like_swift() {
    let temp = tempfile::tempdir().unwrap();
    let mut store =
        TranscriptStore::with_file_system(Some(temp.path()), std::sync::Arc::new(perry_platform::StdFileSystem), Utc);
    for entry in transcript_entries() {
        assert!(store.append(entry));
    }
    let ours = temp.path().join("Transcripts");
    let theirs = golden().join("transcripts/Transcripts");
    assert_eq!(canonical(&read(&ours.join("index.json"))), canonical(&read(&theirs.join("index.json"))));
    assert_eq!(canonical(&read(&ours.join("index.json.backup"))), canonical(&read(&theirs.join("index.json.backup"))));
    assert_eq!(single_markdown(&ours), single_markdown(&theirs));

    let ids: HashSet<uuid::Uuid> = transcript_entries().iter().map(|entry| entry.id).collect();
    assert_eq!(store.export(&ids, TranscriptExportFormat::Markdown), read(&golden().join("transcripts-export.md")));
    assert_eq!(store.export(&ids, TranscriptExportFormat::Csv), read(&golden().join("transcripts-export.csv")));
}

#[test]
fn rust_loads_the_transcripts_swift_wrote() {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(&golden().join("transcripts"), temp.path());
    let store = TranscriptStore::new(Some(temp.path()));
    assert_eq!(store.last_persistence_error(), None);
    let mut expected = transcript_entries().to_vec();
    expected.reverse();
    assert_eq!(store.snapshot(), expected);
}

fn voice_saves() -> [Dictionary; 2] {
    let pairs = [
        ("B", "1"),
        ("a", "2"),
        ("A", "3"),
        ("a10", "4"),
        ("a2", "5"),
        ("_u", "6"),
        ("Z", "7"),
        ("é", "8"),
        ("e", "9"),
        ("f", "10"),
        ("x/y", "11"),
        ("Ä", "12"),
        ("1", "13"),
        ("10", "14"),
        ("9", "15"),
        (" ", "16"),
    ];
    [
        Dictionary::from([("perry".into(), "Perry".into())]),
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    ]
}

#[test]
fn rust_writes_and_reads_the_voice_dictionary_like_swift() {
    let temp = tempfile::tempdir().unwrap();
    let store = VoiceDictionaryStore::new(Some(temp.path()));
    for save in voice_saves() {
        store.save(&save).unwrap();
    }
    assert_eq!(read(&temp.path().join("voice-dictionary.json")), read(&golden().join("voice/voice-dictionary.json")));
    assert_eq!(
        read(&temp.path().join("voice-dictionary.json.backup")),
        read(&golden().join("voice/voice-dictionary.json.backup"))
    );

    let swift_store = VoiceDictionaryStore::new(Some(&golden().join("voice")));
    let mut expected = voice_saves()[1].clone();
    expected.remove(" ");
    assert_eq!(swift_store.entries().unwrap(), expected);
}

#[test]
fn rust_writes_and_reads_dictation_backups_like_swift() {
    let temp = tempfile::tempdir().unwrap();
    let store = DictationBackupStore::new(temp.path(), Utc);
    store.record("  first  ", None, Date::from_unix(1_789_900_000.5)).unwrap();
    store.record(TRICKY, Some("en-GB"), Date::from_unix(1_789_900_060.0)).unwrap();
    let ours = String::from_utf8(read(&temp.path().join("2026-09-20.jsonl"))).unwrap();
    let theirs = golden_text("dictation-backup/2026-09-20.jsonl");
    let lines = |text: &str| text.lines().map(|line| canonical(line.as_bytes())).collect::<Vec<_>>();
    assert_eq!(lines(&ours), lines(&theirs));
    assert!(ours.ends_with('\n') && theirs.ends_with('\n'));

    let swift_store = DictationBackupStore::new(golden().join("dictation-backup"), Utc);
    assert_eq!(
        swift_store.entries(),
        vec![
            Entry { at: Date::from_unix(1_789_900_000.5), text: "first".into(), language: None },
            Entry { at: Date::from_unix(1_789_900_060.0), text: TRICKY.into(), language: Some("en-GB".into()) },
        ]
    );
}

#[test]
fn rust_codable_values_match_swift() {
    let codable: Map<String, Value> = serde_json::from_slice(&read(&golden().join("codable.json"))).unwrap();
    let swift = |key: &str| codable[key].as_str().unwrap().to_owned();
    let same = |key: &str, ours: Vec<u8>| assert_eq!(canonical(&ours), canonical(swift(key).as_bytes()), "{key}");
    let compact = |value: &dyn erased::Encode| value.encode();

    let fixed = DictationPreferences::new(
        DictationLanguageMode::Fixed { identifier: "en-GB".into() },
        ["zeta", "Perry", "perry", " ", "alpha", "Émile", "eagle", "Zulu"],
        Some(42),
    );
    same("dictationPreferencesDefault", compact(&DictationPreferences::default()));
    same("dictationPreferencesFixed", compact(&fixed));
    same("speechPreferencesDefault", compact(&SpeechPreferences::default()));
    same("speechPreferencesClamped", compact(&SpeechPreferences::new(false, 9.0, Some("com.apple.voice.Ava".into()))));
    let descriptor = IntegrationDescriptor {
        id: "gmail".into(),
        display_name: "Gmail".into(),
        credential_reference: Some(CredentialReference { service: "dev.perry.keys".into(), account: "gmail".into() }),
    };
    same("integrationDescriptor", compact(&descriptor));
    let bare = IntegrationDescriptor { id: "x".into(), display_name: "X".into(), credential_reference: None };
    same("integrationDescriptorBare", compact(&bare));
    assert_eq!(compact(&action_policy::ActionId::new("click/ok")), swift("actionID").into_bytes());
    let scopes = vec![
        action_policy::ApprovalScope::None,
        action_policy::ApprovalScope::Action,
        action_policy::ApprovalScope::Plan,
    ];
    assert_eq!(compact(&scopes), swift("approvalScopes").into_bytes());
    let policies = vec![
        action_policy::IdempotencyPolicy::Idempotent,
        action_policy::IdempotencyPolicy::NonIdempotent,
        action_policy::IdempotencyPolicy::Keyed("k:1".into()),
    ];
    assert_eq!(compact(&policies), swift("idempotency").into_bytes());
    assert_eq!(compact(&task_id::TaskId::new("t-1")), swift("taskID").into_bytes());
    let doubles = vec![
        0.1,
        1e16,
        1e15,
        123456789012345680.0,
        1e-7,
        0.0001,
        123456789.125,
        5e-324,
        1.7976931348623157e308,
        -0.0,
        100.0,
        1e21,
        2.5e-5,
        0.3,
        746392800.125,
        -1.5,
    ];
    assert_eq!(compact(&doubles), swift("doubles").into_bytes());
    let nested = serde_json::json!({"b": {}, "a": {"z": 1, "Y": 2}, "c": {}});
    assert_eq!(
        json::encode(&nested, json::Format { pretty: false, sorted_keys: true }).unwrap(),
        swift("sortedNested").into_bytes()
    );

    assert_eq!(json::decode::<DictationPreferences>(swift("dictationPreferencesFixed").as_bytes()).unwrap(), fixed);
    assert_eq!(json::decode::<IntegrationDescriptor>(swift("integrationDescriptor").as_bytes()).unwrap(), descriptor);
    assert_eq!(
        json::decode::<Vec<action_policy::IdempotencyPolicy>>(swift("idempotency").as_bytes()).unwrap(),
        policies
    );
    assert_eq!(json::decode::<Vec<f64>>(swift("doubles").as_bytes()).unwrap(), doubles);
}

mod erased {
    pub trait Encode {
        fn encode(&self) -> Vec<u8>;
    }

    impl<T: serde::Serialize> Encode for T {
        fn encode(&self) -> Vec<u8> {
            perry_core::json::encode(self, perry_core::json::Format::COMPACT).unwrap()
        }
    }
}

#[test]
fn rust_pretty_printing_matches_swift() {
    let value = serde_json::json!({
        "emptyArray": [],
        "emptyObject": {},
        "numbers": [1.0, 0.5, -2.0],
        "nested": [{"x": [1, 2]}],
        "flag": true,
    });
    assert_eq!(json::encode(&value, json::Format::PRETTY_SORTED).unwrap(), read(&golden().join("pretty-mixed.json")));
}

#[test]
fn rust_dates_and_number_formats_match_swift() {
    let formats: Map<String, Value> = serde_json::from_slice(&read(&golden().join("formats.json"))).unwrap();
    for (key, expected) in formats {
        let expected = expected.as_str().unwrap();
        let (kind, input) = key.split_once(':').unwrap();
        let ours = match kind {
            "iso" => Date::from_unix(input.parse().unwrap()).iso8601(),
            "fixed2" => format!("{:.2}", input.parse::<f64>().unwrap()),
            "parse" => Date::parse_iso8601(input).map_or("nil".into(), |date| format!("{:.1}", date.unix())),
            _ => unreachable!("{key}"),
        };
        assert_eq!(ours, expected, "{key}");
    }
}

const DIVERGENCES: [(&str, &str); 8] = [
    ("endpoint", "http://127.0.0.1.evil.com"),
    ("endpoint", "http://%31%32%37.0.0.1.evil.com"),
    ("endpoint", "http://127.1"),
    ("endpoint", "ws://[0:0:0:0:0:0:0:1]"),
    ("tokens", "emoji😀word"),
    ("backup-lines", "{\"at\":1,\"text\":\"a\"}\r\n{\"at\":2,\"text\":\"b\"}\r\n"),
    ("backup-prune", "9223372036854775807-01-01"),
    ("backup-prune", "2020-01-9223372036854775807"),
];

#[test]
fn rust_prunes_and_reads_dictation_backup_files_like_swift() {
    let swift: Map<String, Value> =
        serde_json::from_slice(&read(&golden().join("dictation-backup-behavior.json"))).unwrap();
    let strings = |value: &Value| -> Vec<String> {
        value.as_array().unwrap().iter().map(|item| item.as_str().unwrap().to_owned()).collect()
    };

    let temp = tempfile::tempdir().unwrap();
    for name in strings(&swift["pruneNames"]) {
        write(&temp.path().join(format!("{name}.jsonl")), b"");
    }
    DictationBackupStore::new(temp.path(), Utc).prune(Date::from_unix(swift["pruneNow"].as_f64().unwrap())).unwrap();
    let swift_survivors = strings(&swift["pruneSurvivors"]);
    for name in strings(&swift["pruneNames"]) {
        let ours = temp.path().join(format!("{name}.jsonl")).exists();
        let theirs = swift_survivors.contains(&name);
        let diverges = DIVERGENCES.contains(&("backup-prune", name.as_str()));
        assert_eq!(ours == theirs, !diverges, "{name}: Rust kept {ours}, Swift kept {theirs}");
    }

    let lines = swift["lines"].as_array().unwrap();
    for case in lines {
        let content = case["content"].as_str().unwrap();
        let temp = tempfile::tempdir().unwrap();
        write(&temp.path().join("2024-01-01.jsonl"), content.as_bytes());
        let texts: Vec<String> =
            DictationBackupStore::new(temp.path(), Utc).entries().into_iter().map(|entry| entry.text).collect();
        let diverges = DIVERGENCES.contains(&("backup-lines", content));
        assert_eq!(texts == strings(&case["texts"]), !diverges, "{content:?}: {texts:?}");
    }
    assert_eq!(lines.len(), 6);
}

fn swift_decision(decision: &GuardDecision) -> String {
    let tier = |tier: &TrustTier| format!("PerryCore.TrustTier.{}", tier.raw_value());
    match decision {
        GuardDecision::AllowAutonomous { tier: t } => format!("allowAutonomous(tier: {})", tier(t)),
        GuardDecision::RequireConfirmation { tier: t, reason } => {
            format!("requireConfirmation(tier: {}, reason: \"{reason}\")", tier(t))
        }
        GuardDecision::Deny { reason } => format!("deny(reason: \"{reason}\")"),
    }
}

#[test]
fn rust_text_and_policy_logic_matches_swift() {
    let dictionary: Dictionary = [
        ("perry", "Perry"),
        ("perry workspace", "PerryDemo"),
        ("cafe", "Café"),
        ("STRASSE", "street"),
        ("naïve", "naive"),
        ("ﬁle", "file"),
        ("e\u{301}clair", "eclair"),
        ("Ω", "ohm"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let cases: Vec<Map<String, Value>> = serde_json::from_slice(&read(&golden().join("logic.json"))).unwrap();
    let mut checked = 0;
    for case in &cases {
        let kind = case["kind"].as_str().unwrap();
        let input = case.get("input").and_then(Value::as_str).unwrap_or_default();
        let diverges = DIVERGENCES.contains(&(kind, input));
        let output = &case["output"];
        let matched = match kind {
            "normalize" => {
                let bundle = case["bundle"].as_str();
                let option = |value: Option<String>| value.map_or(Value::Null, Value::String);
                Value::String(normalize(input, bundle, &dictionary)) == *output
                    && option(insertion_text(input, bundle, &dictionary, true)) == case["insertion"]
                    && option(insertion_text(input, bundle, &dictionary, false)) == case["insertionNoPrefix"]
            }
            "tokens" => serde_json::to_value(dictation_learning::tokens(input)).unwrap() == *output,
            "learn" => {
                let at = Date::from_unix(1_800_000_000.0);
                let learned = dictation_learning::learn(
                    case["inserted"].as_str().unwrap(),
                    case["observed"].as_str().unwrap(),
                    at,
                    at.adding(5.0),
                );
                serde_json::to_value(learned).unwrap() == *output
            }
            "silence" => {
                let mut detector = EndOfTurnDetector::new(0.0, None, Parameters::default());
                let _ = detector.transcript(1.0, input, 0.5);
                Some(detector.required_silence()) == output.as_f64()
            }
            "guard" => {
                let action = ActionKind::ALL
                    .into_iter()
                    .find(|kind| kind.raw_value() == case["action"].as_str().unwrap())
                    .unwrap();
                let window = WindowContext::new(case["bundle"].as_str().unwrap(), case["title"].as_str().unwrap());
                let decision = TrustGuard::default().decide(&ActionDescriptor::new(action, "s"), Some(&window));
                Some(swift_decision(&decision).as_str()) == output.as_str()
            }
            "endpoint" => {
                let ours = network_endpoint_policy::require_safe(input)
                    .map_or_else(|error| error.to_string(), |()| "ok".into());
                Some(ours.as_str()) == output.as_str()
            }
            _ => unreachable!("{kind}"),
        };
        assert_eq!(matched, !diverges, "{case:?}");
        checked += 1;
    }
    assert_eq!(checked, cases.len());
    assert!(checked > 150);
}

fn swift_double_description(value: f64) -> String {
    if value.fract() == 0.0 { format!("{value:.1}") } else { format!("{value}") }
}

#[test]
fn rust_end_of_turn_replays_match_swift_event_for_event() {
    let swift: Vec<Map<String, Value>> = serde_json::from_slice(&read(&golden().join("turns.json"))).unwrap();
    let fixtures = turn_fixtures();
    assert_eq!(swift.len(), fixtures.len());
    for (fixture, expected) in fixtures.iter().zip(&swift) {
        assert_eq!(expected["name"].as_str(), Some(fixture.name.as_str()));
        let mut detector = EndOfTurnDetector::new(0.0, None, Parameters::default());
        let mut pending = fixture.transcripts.iter().peekable();
        let mut events = Vec::new();
        let describe = |event: Event| match event {
            Event::SpeechStarted => "speechStarted".to_owned(),
            Event::Commit(reason) => {
                format!("commit(PerryCore.EndOfTurnDetector.CommitReason.{})", lower_first(&format!("{reason:?}")))
            }
            Event::Abort(reason) => {
                format!("abort(PerryCore.EndOfTurnDetector.AbortReason.{})", lower_first(&format!("{reason:?}")))
            }
            Event::Silence { .. } => unreachable!(),
        };
        for frame in &fixture.frames {
            while let Some(next) = pending.next_if(|next| next.t <= frame[0]) {
                if let Some(event) = detector.transcript(next.t, &next.text, next.last_word_end) {
                    events.push(format!("transcript@{}:{}", swift_double_description(next.t), describe(event)));
                }
            }
            match detector.frame(frame[0], frame[1]) {
                Some(Event::Silence { .. }) | None => {}
                Some(event) => events.push(format!("frame@{}:{}", swift_double_description(frame[0]), describe(event))),
            }
        }
        assert_eq!(serde_json::to_value(&events).unwrap(), expected["events"], "{}", fixture.name);
        assert_eq!(Some(u64::from(detector.widenings())), expected["widenings"].as_u64(), "{}", fixture.name);
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

#[test]
fn rust_custom_word_order_matches_localized_compare_samples() {
    let sorted = |words: &[&str]| {
        DictationPreferences::new(DictationLanguageMode::Automatic, words.iter().copied(), None).custom_words
    };
    assert_eq!(sorted(&["b", "a", "é", "f", "E"]), vec!["a", "b", "E", "é", "f"]);
    assert_eq!(
        sorted(&["a_b", "ab", "a b", "a-b", "a1", "resume", "résumé", "x10", "x9"]),
        vec!["a b", "a_b", "a-b", "a1", "ab", "resume", "résumé", "x10", "x9"]
    );
}
