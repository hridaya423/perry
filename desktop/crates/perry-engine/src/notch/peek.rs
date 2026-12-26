//! `PeekRow.rows`: the two rows the closed notch shows on hover.

use perry_contract::card::{NotchEntry, NotchPriority};
use perry_contract::state::notch::{PeekRow, PeekRowKind};
use perry_core::date::Date;
use perry_guide::task_record::TaskRecord;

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
    setup_parked: bool,
    now: Date,
) -> Vec<PeekRow> {
    let running = background.iter().filter(|record| !record.is_terminal()).map(|record| {
        row(
            record.id.to_string(),
            PeekRowKind::Task { working: true },
            record.goal().to_owned(),
            "Working in the background",
        )
    });
    home.peek_rows(needs_you, setup_parked, running.take(2).collect(), now)
}
