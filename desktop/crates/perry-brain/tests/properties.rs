use std::collections::{BTreeMap, BTreeSet};

use perry_brain::http::{SseEvent, SseParser};
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::authorization::McpOAuthCredential;
use perry_brain::oauth::form_encode;
use perry_brain::perrys::memory_files::MemoryFiles;
use perry_brain::perrys::perry_store::{RoutineSchedule, ScheduleKind};
use perry_brain::privacy::personal_details::Redactor;
use perry_brain::talk::inline_markup_parser::InlineMarkupParser;
use perry_brain::talk::sentence_chunker::SentenceChunker;
use perry_brain::tools::tool_consent::ToolConsentStore;
use proptest::prelude::*;

fn json_value() -> impl Strategy<Value = JsonValue> {
    let leaf = prop_oneof![
        Just(JsonValue::Null),
        any::<bool>().prop_map(JsonValue::Bool),
        any::<i32>().prop_map(|n| JsonValue::Number(f64::from(n))),
        (-1.0e12f64..1.0e12).prop_map(JsonValue::Number),
        any::<String>().prop_map(JsonValue::String),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(JsonValue::Array),
            prop::collection::btree_map(any::<String>(), inner, 0..6).prop_map(JsonValue::Object),
        ]
    })
}

fn split_points(len: usize) -> impl Strategy<Value = Vec<usize>> {
    prop::collection::vec(0..=len, 0..6).prop_map(|mut points| {
        points.sort_unstable();
        points
    })
}

fn pieces(text: &str, points: &[usize]) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    for &point in points {
        let point = point.min(chars.len());
        out.push(chars[start..point].iter().collect());
        start = point;
    }
    out.push(chars[start..].iter().collect());
    out
}

fn sse_line_text() -> impl Strategy<Value = String> {
    "[^\r\n]{0,20}"
}

fn sse_events() -> impl Strategy<Value = Vec<(Option<String>, Vec<String>)>> {
    prop::collection::vec((prop::option::of("[a-z]{1,8}"), prop::collection::vec(sse_line_text(), 1..4)), 0..6)
}

proptest! {
    #[test]
    fn json_values_survive_encoding(value in json_value()) {
        let encoded = value.data();
        prop_assert_eq!(JsonValue::parse(&encoded).unwrap(), value.clone());
        prop_assert_eq!(value.data(), encoded);
    }

    #[test]
    fn json_parsing_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..64)) {
        let _ = JsonValue::parse(&bytes);
    }

    #[test]
    fn sse_events_survive_the_wire(events in sse_events()) {
        let mut parser = SseParser::new();
        let mut received = Vec::new();
        for (name, lines) in &events {
            if let Some(name) = name {
                let line = format!("event: {name}");
                prop_assert!(parser.feed(&line).is_none());
            }
            for line in lines {
                let line = format!("data: {line}");
                prop_assert!(parser.feed(&line).is_none());
            }
            received.extend(parser.feed(""));
        }
        let expected: Vec<SseEvent> = events
            .iter()
            .map(|(name, lines)| SseEvent { event: name.clone(), data: lines.join("\n") })
            .collect();
        prop_assert_eq!(received, expected);
        prop_assert!(parser.finish().is_none());
    }

    #[test]
    fn sse_comments_never_dispatch(lines in prop::collection::vec(sse_line_text(), 0..8)) {
        let mut parser = SseParser::new();
        for line in &lines {
            let comment = format!(":{line}");
            prop_assert!(parser.feed(&comment).is_none());
        }
        prop_assert!(parser.feed("").is_none());
    }

    #[test]
    fn markup_output_does_not_depend_on_chunking(
        (text, points) in "[a-e ⟦⟧:|\"._-]{0,40}".prop_flat_map(|text| {
            let len = text.chars().count();
            (Just(text), split_points(len))
        })
    ) {
        let valid = BTreeSet::from(["a".to_owned(), "e1".to_owned(), "b.c".to_owned()]);
        let mut whole = InlineMarkupParser::new(valid.clone());
        let (mut whole_text, mut whole_commands) = whole.feed(&text);
        let (rest, more) = whole.finish();
        whole_text += &rest;
        whole_commands.extend(more);

        let mut split = InlineMarkupParser::new(valid);
        let mut split_text = String::new();
        let mut split_commands = Vec::new();
        for piece in pieces(&text, &points) {
            let (piece_text, commands) = split.feed(&piece);
            split_text += &piece_text;
            split_commands.extend(commands);
        }
        let (rest, more) = split.finish();
        split_text += &rest;
        split_commands.extend(more);

        prop_assert_eq!(split_text, whole_text);
        prop_assert_eq!(split_commands, whole_commands);
    }

    #[test]
    fn markup_free_text_passes_through(text in "[^⟦]{0,60}", points in split_points(60)) {
        let mut parser = InlineMarkupParser::new(BTreeSet::new());
        let mut out = String::new();
        for piece in pieces(&text, &points) {
            let (piece_text, commands) = parser.feed(&piece);
            prop_assert!(commands.is_empty());
            out += &piece_text;
        }
        out += &parser.finish().0;
        prop_assert_eq!(out, text);
    }

    #[test]
    fn sentence_chunks_keep_every_visible_character(
        (text, points) in "[A-Za-z ,.!?;:\n…]{0,80}".prop_flat_map(|text| {
            let len = text.chars().count();
            (Just(text), split_points(len))
        })
    ) {
        let mut chunker = SentenceChunker::new();
        let mut spoken = Vec::new();
        for piece in pieces(&text, &points) {
            spoken.extend(chunker.feed(&piece));
        }
        spoken.extend(chunker.finish());
        for sentence in &spoken {
            prop_assert!(!sentence.is_empty());
            prop_assert_eq!(sentence.trim(), sentence.as_str());
        }
        let visible = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        prop_assert_eq!(visible(&spoken.concat()), visible(&text));
    }

    #[test]
    fn redaction_restores_exactly(
        words in prop::collection::vec(
            prop_oneof![
                "[a-z]{1,8}",
                "[a-z]{1,6}@[a-z]{1,6}\\.(com|org)",
                "\\+1 \\(555\\) [0-9]{3}-[0-9]{4}",
                Just("Ada Lovelace".to_owned()),
                "[.,!? ]{1,2}",
            ],
            0..12,
        )
    ) {
        let text = words.join(" ");
        let redactor = Redactor::new(vec!["Ada Lovelace".into()]);
        let hidden = redactor.redact(&text);
        prop_assert_eq!(redactor.restore(&hidden), text.clone());
        for word in &words {
            if word.contains('@') {
                prop_assert!(!hidden.contains(word.as_str()), "{} leaked in {}", word, hidden);
            }
        }
        prop_assert_eq!(redactor.redact(&text), hidden);
    }

    #[test]
    fn form_encoding_is_reversible(pairs in prop::collection::vec((any::<String>(), any::<String>()), 0..5)) {
        let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let encoded = form_encode(&borrowed);
        prop_assert!(encoded.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~%=&".contains(&b)));
        let decoded: Vec<(String, String)> = if encoded.is_empty() {
            Vec::new()
        } else {
            encoded
                .split('&')
                .map(|pair| {
                    let (key, value) = pair.split_once('=').unwrap();
                    (percent_decode(key), percent_decode(value))
                })
                .collect()
        };
        let expected: Vec<(String, String)> = if pairs.is_empty() { Vec::new() } else { pairs.clone() };
        prop_assert_eq!(decoded, expected);
    }

    #[test]
    fn oauth_credentials_round_trip(
        access in any::<String>(),
        refresh in prop::option::of(any::<String>()),
        expires in prop::option::of(-1.0e9f64..1.0e10),
        scope in prop::option::of("[a-z ]{0,20}"),
    ) {
        let credential = McpOAuthCredential {
            access_token: access,
            refresh_token: refresh,
            expires_at: expires.map(perry_core::Date::from_unix),
            client_id: "client".into(),
            issuer: "https://issuer.example".into(),
            token_endpoint: url::Url::parse("https://issuer.example/token").unwrap(),
            resource: "https://mcp.example/mcp".into(),
            scope,
        };
        let encoded = serde_json::to_vec(&credential).unwrap();
        let decoded: McpOAuthCredential = serde_json::from_slice(&encoded).unwrap();
        prop_assert_eq!(decoded.access_token, credential.access_token);
        prop_assert_eq!(decoded.refresh_token, credential.refresh_token);
        prop_assert_eq!(decoded.scope, credential.scope);
        prop_assert_eq!(decoded.token_endpoint, credential.token_endpoint);
        match (decoded.expires_at, credential.expires_at) {
            (Some(a), Some(b)) => prop_assert!((a.unix() - b.unix()).abs() < 1e-3),
            (a, b) => prop_assert_eq!(a.is_some(), b.is_some()),
        }
    }

    #[test]
    fn routine_schedules_round_trip(
        kind in prop_oneof![
            (0i64..24, 0i64..60).prop_map(|(hour, minute)| ScheduleKind::Daily { hour, minute }),
            (1.0f64..1.0e7).prop_map(ScheduleKind::Interval),
            (0.0f64..2.0e9).prop_map(|seconds| ScheduleKind::Once(perry_core::Date::from_unix(seconds))),
        ],
        paused in any::<bool>(),
        failures in 0i64..5,
        last_run in prop::option::of(0.0f64..2.0e9),
    ) {
        let mut schedule = RoutineSchedule::new(kind);
        schedule.paused = paused;
        schedule.consecutive_failures = failures;
        schedule.last_run = last_run.map(perry_core::Date::from_unix);
        let encoded = serde_json::to_vec(&schedule).unwrap();
        let decoded: RoutineSchedule = serde_json::from_slice(&encoded).unwrap();
        prop_assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
    }

    #[test]
    fn consent_grants_survive_a_reload(grants in prop::collection::btree_map("[a-z]{1,6}", prop::collection::btree_set("[a-z]{1,5}\\.[a-z]{1,5}", 1..4), 0..4)) {
        let dir = tempfile::tempdir().unwrap();
        let store = ToolConsentStore::new(Some(dir.path().to_path_buf()));
        for (thread, tools) in &grants {
            for tool in tools {
                store.grant_always(tool, thread).unwrap();
            }
        }
        let reloaded = ToolConsentStore::new(Some(dir.path().to_path_buf()));
        let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (thread, tools) in &grants {
            for tool in tools {
                prop_assert!(reloaded.is_granted(tool, thread));
                seen.entry(thread.clone()).or_default().insert(tool.clone());
            }
        }
        prop_assert_eq!(seen, grants);
        prop_assert!(!reloaded.is_granted("never.granted", "nobody"));
    }

    #[test]
    fn profile_fields_read_back(fields in prop::collection::btree_map("[A-Z][a-z]{1,8}", "[A-Za-z0-9][A-Za-z0-9 .,]{0,20}[A-Za-z0-9]", 1..5)) {
        let dir = tempfile::tempdir().unwrap();
        let memory = MemoryFiles::new(dir.path());
        for (name, value) in &fields {
            memory.set_profile_field(name, value).unwrap();
        }
        for (name, value) in &fields {
            prop_assert_eq!(memory.profile_field(name), Some(value.clone()));
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            out.push(u8::from_str_radix(std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap(), 16).unwrap());
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).unwrap()
}
