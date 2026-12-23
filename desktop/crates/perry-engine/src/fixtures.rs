//! The session state of each `DebugStateFixture`, and the whole `AppState`
//! a visual test loads for it.

use perry_contract::card::NotchPriority;
use perry_contract::fixtures::{FIXTURE_APPROVAL_ID, FIXTURE_TASK_ID, StateFixture};
use perry_contract::state::AppState;
use perry_contract::state::settings::{MicMeter, SettingsSlice, ShortcutCheckResult, VoiceKeyState};
use perry_core::date::Date;
use perry_core::trust_guard::TrustTier;
use perry_platform::defaults::Defaults;
use uuid::Uuid;

use crate::notch::presentation::{NotchPresentation, Present};
use crate::preferences;
use crate::session::controller::{
    ExecutionLifecycle, ExecutionParts, ExecutionSessionState, ExecutionStepEvidence, InvocationState, ReportOutcome,
    ReportState, SessionFailure, SessionState,
};
use crate::session::projection;
use crate::tasks::activity::AgentActivityStripState;

fn execution(
    now: Date,
    lifecycle: ExecutionLifecycle,
    total_steps: i64,
    evidence: Vec<ExecutionStepEvidence>,
) -> ExecutionSessionState {
    let mut parts = ExecutionParts::new(
        FIXTURE_TASK_ID,
        "Move the two named files into Archive",
        now.adding(-20.0),
        Some("com.apple.finder".into()),
        "/tmp/perry-fixture-workspace",
        lifecycle,
    );
    parts.step_evidence = evidence;
    parts.total_steps = total_steps;
    ExecutionSessionState::new(parts)
}

fn step(now: Date, id: &str, summary: &str, index: i64) -> ExecutionStepEvidence {
    ExecutionStepEvidence::new(id, summary).with(TrustTier::Green, true, now.adding(-10.0), index)
}

/// `DebugStateFixture.sessionState` at `now`. `invocation_id` stands in for the fresh UUID Swift makes.
pub fn session_state(fixture: StateFixture, now: Date, invocation_id: Uuid) -> Option<SessionState> {
    Some(match fixture {
        StateFixture::Loading => SessionState::Invoking(InvocationState { id: invocation_id, started_at: now }),
        StateFixture::Planning => SessionState::Executing(execution(now, ExecutionLifecycle::Starting, 5, Vec::new())),
        StateFixture::Running => SessionState::Executing(execution(
            now,
            ExecutionLifecycle::Running,
            5,
            vec![
                step(now, "fixture-step-1", "Opened the sample document", 0),
                step(now, "fixture-step-2", "Located the destination folder", 1),
            ],
        )),
        StateFixture::Paused => SessionState::Executing(execution(
            now,
            ExecutionLifecycle::Paused,
            5,
            vec![step(now, "fixture-step-1", "Copied the first sample", 0)],
        )),
        StateFixture::Verified => SessionState::Reporting(ReportState::new(
            FIXTURE_TASK_ID,
            "Checked: both files moved and contents unchanged.",
            ReportOutcome::Completed,
        )),
        StateFixture::Unverified => SessionState::Reporting(ReportState::new(
            FIXTURE_TASK_ID,
            "Finished, but the result could not be verified.",
            ReportOutcome::Completed,
        )),
        StateFixture::Failed => SessionState::Failed(SessionFailure {
            task_id: Some(FIXTURE_TASK_ID),
            goal: Some("Move the two named files".into()),
            message: "The target window closed before the second step.".into(),
        }),
        StateFixture::Recovered => SessionState::Reporting(ReportState::new(
            FIXTURE_TASK_ID,
            "Recovered the interrupted task after relaunch; no step replayed.",
            ReportOutcome::Completed,
        )),
        StateFixture::Empty | StateFixture::Erased | StateFixture::RuntimeMissing => SessionState::Idle,
        StateFixture::PermissionDenied | StateFixture::ApprovalOrange | StateFixture::ApprovalRed => return None,
    })
}

/// The recorder rows at rest, laid out for Windows so the fixture files are the same on every
/// system.
fn shortcut_rows(defaults: &dyn Defaults) -> Vec<perry_contract::state::settings::ShortcutRow> {
    use crate::shortcuts::gesture::KeyboardSystem;
    use crate::shortcuts::role::ShortcutRole;
    let gestures = ShortcutRole::current(defaults);
    ShortcutRole::ALL
        .into_iter()
        .map(|role| {
            let capture = role.capture(&gestures, Vec::new(), KeyboardSystem::Windows);
            crate::shortcuts::recorder::row(role, &capture, KeyboardSystem::Windows)
        })
        .collect()
}

/// The settings slice with every preference read from `defaults`.
pub fn settings(defaults: &dyn Defaults) -> SettingsSlice {
    SettingsSlice {
        screen_status: None,
        skills: Vec::new(),
        replacements: Vec::new(),
        pronunciations: Vec::new(),
        calendar: Default::default(),
        preferences: preferences::snapshot(defaults),
        mic_meter: MicMeter::default(),
        shortcut_check: ShortcutCheckResult::Idle,
        voice_key_capture: VoiceKeyState::Idle,
        shortcuts: shortcut_rows(defaults),
        shortcut_error: None,
        memory: Default::default(),
        permissions: None,
        wayland: false,
        voice_keys: Vec::new(),
        voices: Vec::new(),
        realtime_key_saved: false,
    }
}

/// What the app shows for `fixture`: its session, the activity strip built
/// from it, its status line and its intent card.
pub fn app_state(fixture: StateFixture, now: Date, defaults: &dyn Defaults) -> AppState {
    let mut state = AppState::new(settings(defaults));
    if let Some(session) = session_state(fixture, now, Uuid::from_u128(0x10AD)) {
        state.session.state = projection::session(&session);
        let mut activity = AgentActivityStripState::new();
        activity.apply(&session);
        state.activity = activity.to_slice();
    }
    if let Some(status) = fixture.status_text() {
        state.session.status_line = status.into();
    }
    if let Some(card) = fixture.intent_card() {
        let presentation = NotchPresentation::new();
        presentation.present(Present::new(FIXTURE_APPROVAL_ID, NotchPriority::Approval, card));
        presentation.write_slice(&mut state.notch);
    }
    state
}
