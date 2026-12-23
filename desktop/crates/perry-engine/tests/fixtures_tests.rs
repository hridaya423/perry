use std::path::PathBuf;

use perry_contract::fixtures::{StateFixture, activity_fixture};
use perry_contract::state::AppState;
use perry_core::date::Date;
use perry_engine::fixtures::app_state;
use perry_engine::preferences::set_wake_gesture;
use perry_engine::shortcuts::gesture::WINDOWS_DEFAULTS;
use perry_engine::tasks::activity::AgentActivityStripState;
use perry_platform::defaults::MemoryDefaults;

const NOW: f64 = 1_700_000_000.0;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/fixtures")
}

/// The fixtures are laid out for Windows on every system, so they carry Windows' wake default,
/// which no other system's fallback gives.
fn state(fixture: StateFixture) -> AppState {
    let defaults = MemoryDefaults::default();
    set_wake_gesture(&defaults, WINDOWS_DEFAULTS.wake);
    app_state(fixture, Date::from_unix(NOW), &defaults)
}

#[test]
fn every_fixture_state_round_trips() {
    for fixture in StateFixture::ALL {
        let state = state(fixture);
        let json = serde_json::to_string(&state).unwrap();
        let decoded: AppState = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, state, "{}", fixture.raw_value());
    }
}

#[test]
fn checked_in_fixture_states_match_the_engine() {
    let update = std::env::var_os("PERRY_UPDATE_CONTRACT").is_some();
    let mut stale = Vec::new();
    for fixture in StateFixture::ALL {
        let path = fixtures_dir().join(format!("{}.json", fixture.raw_value()));
        let fresh = serde_json::to_string_pretty(&state(fixture)).unwrap() + "\n";
        if update {
            std::fs::write(&path, &fresh).unwrap();
        }
        let saved = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        if saved != fresh {
            stale.push(fixture.raw_value());
        }
    }
    assert!(
        stale.is_empty(),
        "desktop/ui/fixtures is stale for {stale:?}; if intended, run PERRY_UPDATE_CONTRACT=1 cargo test -p perry-engine --test fixtures_tests"
    );
}

#[test]
fn the_activity_fixture_flags_agree_with_the_strip() {
    let fixture = activity_fixture(NOW);
    let strip = AgentActivityStripState { slice: fixture.clone() };
    assert_eq!(strip.to_slice(), fixture);
}

#[test]
fn fixture_sessions_drive_the_strip_the_way_the_mac_does() {
    let running = state(StateFixture::Running);
    assert_eq!(running.activity.title, "Step 2 of 5");
    assert_eq!(running.activity.detail, "Located the destination folder");
    let paused = state(StateFixture::Paused);
    assert_eq!(paused.activity.title, "Paused");
    let failed = state(StateFixture::Failed);
    assert_eq!(failed.activity.detail, "The target window closed before the second step.");
    assert!(failed.activity.retry_available);
    let orange = state(StateFixture::ApprovalOrange);
    assert_eq!(orange.notch.entries.len(), 1);
    assert_eq!(orange.notch.current, Some(perry_contract::fixtures::FIXTURE_APPROVAL_ID));
}
