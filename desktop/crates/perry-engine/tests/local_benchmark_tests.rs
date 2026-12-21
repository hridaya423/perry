mod brain_support;

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Mutex;

use perry_brain::model_fit::ThermalState;
use perry_engine::brain::local::benchmark::{
    self, Attempt, Conditions, Limits, Measurement, Outcome, Postponement, Record, Rung,
};

fn rungs() -> Vec<Rung> {
    vec![
        Rung::new("Qwen3.6-35B-A3B UD-Q6_K", 32.3),
        Rung::new("Qwen3.6-35B-A3B UD-Q4_K_XL", 25.4),
        Rung::new("Qwen3.6-35B-A3B UD-IQ4_XS", 20.8),
        Rung::new("Qwen3.5-9B UD-Q6_K_XL", 12.0),
        Rung::new("Qwen3.5-4B UD-Q4_K_XL", 5.9),
        Rung::new("Qwen3.5-2B UD-Q4_K_XL", 3.0),
    ]
}

fn passing(change: impl FnOnce(&mut Measurement)) -> Measurement {
    let mut measurement = Measurement {
        load_seconds: 8.0,
        cold_turn_seconds: 6.0,
        reference_turn_seconds: 3.6,
        decode_tokens_per_second: 40.0,
        peak_memory_gb: 20.0,
        tool_calls_passed: 5,
        new_page_outs: 0,
    };
    change(&mut measurement);
    measurement
}

fn pass() -> Measurement {
    passing(|_| {})
}

#[test]
fn test_the_benchmark_waits_for_power_cool_and_full_speed() {
    let ready = Conditions { on_battery: false, low_power_mode: false, thermal_state: ThermalState::Fair };
    assert_eq!(benchmark::postponement(ready), None);
    assert_eq!(benchmark::postponement(Conditions { on_battery: true, ..ready }), Some(Postponement::OnBattery));
    assert_eq!(benchmark::postponement(Conditions { low_power_mode: true, ..ready }), Some(Postponement::LowPowerMode));
    assert_eq!(
        benchmark::postponement(Conditions { thermal_state: ThermalState::Serious, ..ready }),
        Some(Postponement::TooHot)
    );
}

#[test]
fn test_the_start_rung_skips_models_that_do_not_fit() {
    let rungs = rungs();
    assert_eq!(benchmark::start_index(&rungs, 0, 36.0), Some(1));
    assert_eq!(benchmark::start_index(&rungs, 2, 36.0), Some(2));
    assert_eq!(benchmark::start_index(&rungs, 0, 5.3), Some(5));
    assert_eq!(benchmark::start_index(&rungs, 0, 3.0), None);
}

#[test]
fn test_each_condition_can_reject_a_rung() {
    let limits = Limits::INTERACTIVE;
    assert!(benchmark::accepts(&pass(), limits, 36.0));
    assert!(!benchmark::accepts(&passing(|m| m.reference_turn_seconds = 6.1), limits, 36.0));
    assert!(!benchmark::accepts(&passing(|m| m.decode_tokens_per_second = 14.9), limits, 36.0));
    assert!(!benchmark::accepts(&passing(|m| m.peak_memory_gb = 27.1), limits, 36.0));
    assert!(!benchmark::accepts(&passing(|m| m.new_page_outs = 1), limits, 36.0));
    assert!(!benchmark::accepts(&passing(|m| m.tool_calls_passed = 4), limits, 36.0));
    assert!(benchmark::accepts(
        &passing(|m| {
            m.reference_turn_seconds = 18.0;
            m.decode_tokens_per_second = 9.0;
        }),
        Limits::DEEP,
        36.0
    ));
}

#[tokio::test]
async fn test_the_run_steps_down_until_a_rung_passes() {
    let rungs = rungs();
    let recorded = BTreeMap::from([
        (rungs[1].model.clone(), passing(|m| m.reference_turn_seconds = 9.0)),
        (rungs[2].model.clone(), passing(|m| m.decode_tokens_per_second = 12.0)),
        (rungs[3].model.clone(), pass()),
    ]);
    let measured = Mutex::new(Vec::new());
    let outcome = benchmark::run(&rungs, 1, Limits::INTERACTIVE, 36.0, |rung| {
        measured.lock().unwrap().push(rung.model.clone());
        let measurement = recorded[&rung.model].clone();
        async move { Ok::<_, Infallible>(measurement) }
    })
    .await
    .unwrap();
    assert_eq!(outcome.chosen, Some(rungs[3].clone()));
    assert_eq!(*measured.lock().unwrap(), [rungs[1].model.clone(), rungs[2].model.clone(), rungs[3].model.clone()]);
    assert_eq!(outcome.attempts.iter().map(|attempt| attempt.accepted).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!(
        benchmark::summary(&outcome),
        Some(format!("Perry answers screen questions in about 4 seconds on this {}.", perry_core::machine::COMPUTER))
    );
}

#[tokio::test]
async fn test_the_run_gives_up_after_three_step_downs() {
    let mut measured = 0;
    let outcome = benchmark::run(&rungs(), 0, Limits::INTERACTIVE, 64.0, |_| {
        measured += 1;
        async { Ok::<_, Infallible>(passing(|m| m.tool_calls_passed = 3)) }
    })
    .await
    .unwrap();
    assert_eq!(outcome.chosen, None);
    assert_eq!(measured, 4);
    assert_eq!(benchmark::summary(&outcome), None);
}

#[test]
fn test_the_prefix_cache_and_mtp_rules() {
    assert!(
        passing(|m| {
            m.cold_turn_seconds = 10.0;
            m.reference_turn_seconds = 7.0;
        })
        .prefix_cache_works()
    );
    assert!(
        !passing(|m| {
            m.cold_turn_seconds = 10.0;
            m.reference_turn_seconds = 7.1;
        })
        .prefix_cache_works()
    );
    assert!(benchmark::keeps_mtp(20.0, 17.0));
    assert!(!benchmark::keeps_mtp(20.0, 17.1));
}

#[test]
fn test_the_record_round_trips_and_re_runs_only_when_something_changed() {
    let directory = brain_support::temp_dir();
    let path = directory.path().join(format!("bench-{}.json", uuid::Uuid::new_v4()));
    let rungs = rungs();
    let fingerprint =
        BTreeMap::from([("chip".to_owned(), "Apple M4 Pro".to_owned()), ("osBuild".to_owned(), "27A100".to_owned())]);
    let record = Record {
        fingerprint: fingerprint.clone(),
        engine_version: "b11871".into(),
        model_hash: "abc".into(),
        interactive: Outcome {
            chosen: Some(rungs[1].clone()),
            attempts: vec![Attempt { rung: rungs[1].clone(), measurement: pass(), accepted: true }],
        },
        deep: None,
        use_mtp: None,
    };
    benchmark::save(&record, &path).unwrap();
    let loaded = benchmark::load(&path);
    assert_eq!(loaded.as_ref(), Some(&record));
    let other_build = BTreeMap::from([("osBuild".to_owned(), "27A200".to_owned())]);
    assert!(!benchmark::needs_rerun(loaded.as_ref(), &fingerprint, "b11871", "abc"));
    assert!(benchmark::needs_rerun(loaded.as_ref(), &other_build, "b11871", "abc"));
    assert!(benchmark::needs_rerun(loaded.as_ref(), &fingerprint, "b11900", "abc"));
    assert!(benchmark::needs_rerun(loaded.as_ref(), &fingerprint, "b11871", "def"));
    assert!(benchmark::needs_rerun(None, &fingerprint, "b11871", "abc"));
}

#[test]
fn the_saved_record_uses_the_swift_keys() {
    let directory = brain_support::temp_dir();
    let path = directory.path().join("bench.json");
    let record = Record {
        fingerprint: BTreeMap::new(),
        engine_version: "b11927".into(),
        model_hash: "abc".into(),
        interactive: Outcome {
            chosen: None,
            attempts: vec![Attempt { rung: Rung::new("m", 1.0), measurement: pass(), accepted: false }],
        },
        deep: None,
        use_mtp: Some(true),
    };
    benchmark::save(&record, &path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for key in
        ["\"engineVersion\"", "\"modelHash\"", "\"activeGB\"", "\"peakMemoryGB\"", "\"useMTP\"", "\"toolCallsPassed\""]
    {
        assert!(text.contains(key), "{key} missing from {text}");
    }
    assert!(!text.contains("\"chosen\""));
}
