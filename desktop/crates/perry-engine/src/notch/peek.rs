//! `PeekRow.rows`: the two rows the closed notch shows on hover.

use perry_contract::card::{NotchEntry, NotchPriority};
use perry_contract::state::notch::{PeekRow, PeekRowKind};
use perry_core::date::Date;
use perry_core::task_id::TaskId;
use perry_guide::task_record::{TaskLifecycleState, TaskRecord};

use crate::background::recovery_notice::BackgroundTaskRecoveryNotice;
use crate::home::model::HomeModel;

fn row(id: impl Into<String>, kind: PeekRowKind, title: impl Into<String>, status: impl Into<String>) -> PeekRow {
    PeekRow { id: id.into(), kind, title: title.into(), status: status.into(), brand: None }
}

/// The current notch entry as a row, unless it is activity or already open.
pub fn needs_you(current: Option<&NotchEntry>, shows_interaction: bool) -> Option<PeekRow> {
    let entry = current?;
    if entry.priority == NotchPriority::Activity || shows_interaction {
        return None;
    }
    let title = match entry.priority {
        NotchPriority::Voice => "Listening".to_owned(),
        NotchPriority::Approval => entry.title.clone().unwrap_or_else(|| "Needs your OK".into()),
        NotchPriority::Guide => "Guide needs you".to_owned(),
        NotchPriority::Routine => "Routine needs you".to_owned(),
        NotchPriority::Activity => String::new(),
    };
    let status = match (entry.priority, &entry.title) {
        (NotchPriority::Approval, None) => "Open to review",
        (NotchPriority::Approval, Some(_)) => "Needs your OK",
        _ => "Open to continue",
    };
    Some(row(entry.id.to_string().to_uppercase(), PeekRowKind::NeedsYou, title, status))
}

/// `PeekRow.rows(model:presentation:setupParked:now:)`.
pub fn build(
    home: &HomeModel,
    needs_you: Option<PeekRow>,
    background: &[TaskRecord],
    is_running: impl Fn(&TaskId) -> bool,
    setup_parked: bool,
    now: Date,
) -> Vec<PeekRow> {
    let mut attention = Vec::new();
    let mut ordinary = Vec::new();
    for record in background {
        let owned = is_running(&record.id);
        let (rows, status, working) = if let Some(notice) = BackgroundTaskRecoveryNotice::new(record, owned) {
            (&mut attention, notice.title(), false)
        } else if record.is_terminal() {
            continue;
        } else if record.workspace_action_to_approve().is_some() || record.checkpoint.is_awaiting_approval() {
            (&mut attention, "Needs your OK", false)
        } else {
            if ordinary.len() == 2 {
                continue;
            }
            let status = match record.state {
                TaskLifecycleState::Queued => "Queued",
                TaskLifecycleState::Ready => "Ready",
                TaskLifecycleState::Paused => "Paused",
                TaskLifecycleState::Running if owned => "Working in the background",
                TaskLifecycleState::Running => "Saved",
                _ => continue,
            };
            (&mut ordinary, status, owned && record.state == TaskLifecycleState::Running)
        };
        rows.push(row(record.id.to_string(), PeekRowKind::Task { working }, record.goal(), status));
        if attention.len() == 2 {
            break;
        }
    }
    attention.extend(ordinary.into_iter().take(2 - attention.len()));
    home.peek_rows(needs_you, setup_parked, attention, now)
}
