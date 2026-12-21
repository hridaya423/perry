use perry_contract::state::notch::{PeekRow, PeekRowKind};
use perry_engine::home::model::choose_peek_rows;

fn row(id: &str, kind: PeekRowKind, title: &str, status: &str) -> PeekRow {
    PeekRow { id: id.into(), kind, title: title.into(), status: status.into(), brand: None }
}

#[test]
fn test_peek_rows_put_the_approval_first_then_one_task() {
    let approval = row("a", PeekRowKind::NeedsYou, "Perry needs your OK", "Open it to continue");
    let tasks: Vec<PeekRow> = (1..=3)
        .map(|n| row(&format!("t{n}"), PeekRowKind::Task { working: true }, &format!("Task {n}"), "Working…"))
        .collect();
    let perry = row("p", PeekRowKind::Perry, "Morning brief", "Summarize newsletters");
    let ids: Vec<String> = choose_peek_rows(Some(approval), None, tasks, vec![perry.clone()], vec![])
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(ids, ["a", "t1"]);
    assert_eq!(choose_peek_rows(None, None, vec![], vec![perry.clone(), perry.clone()], vec![perry]).len(), 2);
}
