//! `SoundPlayer` cue logic: which session change plays which cue, and when to stay quiet.

use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use perry_contract::ui::Cue;
use perry_platform::defaults::Defaults;
use perry_platform::focus_mode::FocusMode;
use tokio::time::Instant;

use crate::preferences::SOUNDS_ENABLED;
use crate::session::controller::{ExecutionPhase, ReportOutcome, SessionState};
use crate::shell::Shell;

pub const SUBTLE_VOLUME: f32 = 0.45;
const QUIET_HOURS_CACHE: Duration = Duration::from_secs(30);

pub fn cue(old: &SessionState, new: &SessionState) -> Option<Cue> {
    match (old, new) {
        (SessionState::Reporting(before), SessionState::Reporting(after)) if before.task_id == after.task_id => None,
        (_, SessionState::Reporting(report)) => (report.outcome == ReportOutcome::Completed).then_some(Cue::Done),
        (SessionState::Failed(_), SessionState::Failed(_)) => None,
        (_, SessionState::Failed(_)) => Some(Cue::Fail),
        (SessionState::Executing(before), SessionState::Executing(after)) => {
            (after.phase() == ExecutionPhase::AwaitingApproval && before.phase() != ExecutionPhase::AwaitingApproval)
                .then_some(Cue::Receive)
        }
        (_, SessionState::Executing(execution)) => {
            (execution.phase() == ExecutionPhase::AwaitingApproval).then_some(Cue::Receive)
        }
        _ => None,
    }
}

/// `QuietHours`: the system's do-not-disturb state, read at most every 30 seconds.
pub struct QuietHours {
    focus: Arc<dyn FocusMode>,
    cached: Cell<Option<(bool, Instant)>>,
}

impl QuietHours {
    pub fn new(focus: Arc<dyn FocusMode>) -> Self {
        Self { focus, cached: Cell::new(None) }
    }

    pub fn is_active(&self) -> bool {
        let now = Instant::now();
        if let Some((value, read_at)) = self.cached.get()
            && now.duration_since(read_at) < QUIET_HOURS_CACHE
        {
            return value;
        }
        let value = self.focus.is_quiet();
        self.cached.set(Some((value, now)));
        value
    }
}

/// Plays cues through the shell unless sounds are off or the system is quiet.
pub struct SoundPlayer {
    defaults: Arc<dyn Defaults>,
    quiet: QuietHours,
}

impl SoundPlayer {
    pub fn new(defaults: Arc<dyn Defaults>, focus: Arc<dyn FocusMode>) -> Self {
        Self { defaults, quiet: QuietHours::new(focus) }
    }

    pub fn play(&self, shell: &dyn Shell, cue: Cue) -> bool {
        if !SOUNDS_ENABLED.get(self.defaults.as_ref()) || self.quiet.is_active() {
            return false;
        }
        shell.play_cue(cue);
        true
    }
}
