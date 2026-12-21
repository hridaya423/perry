//! `PeekRow.rows`: the two rows the closed notch shows on hover.

use perry_contract::card::{NotchEntry, NotchPriority};
use perry_contract::state::notch::{PeekRow, PeekRowKind};
use perry_core::date::Date;
use perry_guide::task_record::TaskRecord;

use crate::home::model::HomeModel;

fn row(id: impl Into<String>, kind: PeekRowKind, title: impl Into<String>, status: impl Into<String>) -> PeekRow {
    PeekRow { id: id.into(), kind, title: title.into(), status: status.into(), brand: None }
}

/// `PeekRow.setup`.
pub fn setup_row() -> PeekRow {
    row("perry.setup", PeekRowKind::Setup, "Finish setup", "Pick up where you left off")
}

/// What needs the person first, then running work; Perrys and suggestions only when nothing does.
pub fn rows(
    needs_you: Option<PeekRow>,
    setup: Option<PeekRow>,
    tasks: Vec<PeekRow>,
    perrys: Vec<PeekRow>,
    suggestions: Vec<PeekRow>,
) -> Vec<PeekRow> {
    let urgent: Vec<PeekRow> = needs_you.into_iter().chain(setup).chain(tasks).take(2).collect();
    if urgent.is_empty() { perrys.into_iter().chain(suggestions).take(2).collect() } else { urgent }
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

fn last_line(text: &str) -> Option<String> {
    text.lines().rev().find(|line| !line.trim().is_empty()).map(str::to_owned)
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
    let state = home.state();
    let working = state.working_threads();
    let mut threads: Vec<_> = state
        .threads()
        .iter()
        .filter(|thread| working.contains(&thread.id) || now.seconds_since(thread.updated_at) < 86_400.0)
        .collect();
    threads.sort_by(|a, b| {
        (working.contains(&b.id), b.updated_at.since_reference)
            .partial_cmp(&(working.contains(&a.id), a.updated_at.since_reference))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let threads = threads.into_iter().map(|thread| {
        let is_working = working.contains(&thread.id);
        let last = thread.turns.last();
        let status = if is_working {
            state
                .streaming_answers
                .get(&thread.id)
                .and_then(|answer| last_line(answer))
                .unwrap_or_else(|| "Working…".into())
        } else {
            last.and_then(|turn| turn.failure_reason.clone().or_else(|| last_line(&turn.answer)))
                .unwrap_or_else(|| "No answer yet".into())
        };
        let title = if thread.title.is_empty() {
            last.map_or_else(|| "Conversation".to_owned(), |turn| turn.question.clone())
        } else {
            thread.title.clone()
        };
        row(thread.id.to_string().to_uppercase(), PeekRowKind::Task { working: is_working }, title, status)
    });
    let tasks = running.chain(threads).collect();
    let perrys = state
        .perrys
        .iter()
        .map(|perry| {
            row(perry.id.to_string().to_uppercase(), PeekRowKind::Perry, perry.name.clone(), perry.job.clone())
        })
        .collect();
    let suggestions = state
        .suggestions
        .iter()
        .map(|card| PeekRow {
            brand: card.source_service_id.clone(),
            ..row(card.id.to_string().to_uppercase(), PeekRowKind::Suggestion, card.title.clone(), card.body.clone())
        })
        .collect();
    rows(needs_you, setup_parked.then(setup_row), tasks, perrys, suggestions)
}
