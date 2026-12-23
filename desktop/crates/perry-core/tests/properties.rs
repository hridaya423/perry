use perry_core::action_policy::IdempotencyPolicy;
use perry_core::dictation_learning;
use perry_core::network_endpoint_policy::{require_safe, scheme_and_host};
use perry_core::transcript_store::{TranscriptEntry, TranscriptOutcome};
use perry_core::voice_configuration::{Dictionary, normalize};
use perry_core::{Date, json, text};
use proptest::prelude::*;

fn finite() -> impl Strategy<Value = f64> {
    prop_oneof![any::<f64>().prop_filter("finite", |value| value.is_finite()), -1e10f64..1e10]
}

fn transcript() -> impl Strategy<Value = TranscriptEntry> {
    (
        any::<u128>(),
        any::<u128>(),
        any::<String>(),
        proptest::option::of(any::<String>()),
        any::<String>(),
        prop_oneof![
            Just(TranscriptOutcome::Completed),
            Just(TranscriptOutcome::Stopped),
            Just(TranscriptOutcome::Failed)
        ],
        (finite(), finite()),
        proptest::collection::vec(any::<String>(), 0..4),
        proptest::option::of(any::<bool>()),
        proptest::option::of(any::<String>()),
    )
        .prop_map(|(id, session, request, app, summary, outcome, (started, finished), steps, verified, route)| {
            TranscriptEntry {
                id: uuid::Uuid::from_u128(id),
                session_id: uuid::Uuid::from_u128(session),
                request,
                app_bundle_id: app,
                summary,
                outcome,
                started_at: Date::from_reference(started),
                finished_at: Date::from_reference(finished),
                steps,
                verified,
                provider_route: route,
            }
        })
}

proptest! {
    #[test]
    fn swift_doubles_round_trip(value in finite()) {
        let written = json::swift_double(value);
        prop_assert_eq!(written.parse::<f64>().unwrap().to_bits(), value.to_bits(), "{}", written);
        prop_assert!(!written.ends_with(".0"));
    }

    #[test]
    fn transcript_entries_round_trip_through_json(entry in transcript(), pretty in any::<bool>(), sorted in any::<bool>()) {
        let data = json::encode(&entry, json::Format { pretty, sorted_keys: sorted }).unwrap();
        let decoded: TranscriptEntry = json::decode(&data).unwrap();
        prop_assert_eq!(decoded, entry);
    }

    #[test]
    fn encoded_strings_are_valid_json_that_decodes_back(value in any::<String>()) {
        let data = json::encode(&value, json::Format::COMPACT).unwrap();
        prop_assert_eq!(serde_json::from_slice::<String>(&data).unwrap(), value);
        prop_assert!(!data.contains(&b'/'.to_owned()) || data.windows(2).all(|pair| pair[1] != b'/' || pair[0] == b'\\'));
    }

    #[test]
    fn iso8601_round_trips_whole_seconds(seconds in -62_135_596_800i64..253_402_300_799) {
        let date = Date::from_unix(seconds as f64);
        prop_assert_eq!(Date::parse_iso8601(&date.iso8601()), Some(date));
    }

    #[test]
    fn iso8601_parser_never_panics(input in ".{0,40}") {
        let _ = Date::parse_iso8601(&input);
    }

    #[test]
    fn idempotency_policies_round_trip(key in ".*") {
        let policy = IdempotencyPolicy::Keyed(key.clone());
        let decoded = json::decode::<IdempotencyPolicy>(&json::encode(&policy, json::Format::COMPACT).unwrap());
        prop_assert_eq!(decoded.is_ok(), !text::trim(&key).is_empty());
        if let Ok(decoded) = decoded {
            prop_assert_eq!(decoded, policy);
        }
    }

    #[test]
    fn endpoint_parser_never_panics_and_https_hosts_pass(input in ".{0,60}", host in "[a-z][a-z0-9.-]{0,20}") {
        let _ = scheme_and_host(&input);
        let _ = require_safe(&input);
        prop_assert_eq!(require_safe(&format!("https://{host}/path")), Ok(()));
    }

    #[test]
    fn tokens_are_trimmed_lowercase_words(input in any::<String>()) {
        let tokens = dictation_learning::tokens(&input);
        for token in &tokens {
            prop_assert!(!token.is_empty());
            prop_assert!(!token.starts_with(['\'', '’']) && !token.ends_with(['\'', '’']));
            prop_assert!(token.chars().all(|c| text::is_alphanumeric(c) || c == '\'' || c == '’'));
        }
        prop_assert_eq!(dictation_learning::tokens(&tokens.join(" ")), tokens);
    }

    #[test]
    fn normalize_without_a_dictionary_only_trims(input in any::<String>()) {
        prop_assert_eq!(normalize(&input, None, &Dictionary::new()), text::trim(&input));
    }

    #[test]
    fn replacement_removes_every_case_variant(prefix in "[0-9 ]{0,5}", word in "[a-z]{1,6}", upper in any::<bool>(), suffix in "[0-9 ]{0,5}") {
        let spoken = if upper { word.to_uppercase() } else { word.clone() };
        let replaced = text::replace_insensitive(&format!("{prefix}{spoken}{suffix}"), &word, "#");
        prop_assert_eq!(replaced, format!("{prefix}#{suffix}"));
    }
}
