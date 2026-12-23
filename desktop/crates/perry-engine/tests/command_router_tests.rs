mod common;

use common::make_execution;
use perry_core::date::Date;
use perry_engine::session::command_router::{Route, decide};
use perry_engine::session::controller::{AskSessionState, ExecutionLifecycle, SessionState};
use uuid::Uuid;

const TASK_ID: Uuid = common::TASK_ID;

fn executing(lifecycle: ExecutionLifecycle) -> SessionState {
    SessionState::Executing(make_execution(lifecycle))
}

fn asking() -> SessionState {
    SessionState::Asking(AskSessionState::new(Uuid::new_v4(), Date::now(), "first"))
}

#[track_caller]
fn expect(text: Option<&str>, state: SessionState, scope: Option<Uuid>, route: Route) {
    assert_eq!(decide(text, &state, scope), route);
}

#[test]
fn test_routes_todays_commands() {
    let moved =
        || Route::Status("That task already moved on. Hold the shortcut again to steer the current one.".into());
    let busy = Route::Status("A task started while you were speaking. Hold the shortcut again to steer it.".into());
    let locked = Route::Status("I can’t take direction right now. Use the task controls, or say “stop”.".into());
    expect(None, SessionState::Idle, None, Route::ShowPanel);
    expect(Some(""), SessionState::Idle, None, Route::ShowPanel);
    expect(Some("what can you help me with"), SessionState::Idle, None, Route::Ask("what can you help me with".into()));
    expect(Some("how do I export a PDF"), SessionState::Idle, None, Route::Guide("export a PDF".into()));
    expect(Some("help me write a poem"), SessionState::Idle, None, Route::Ask("help me write a poem".into()));
    expect(
        Some("show me everything for invoices"),
        SessionState::Idle,
        None,
        Route::ShowEverything("for invoices".into()),
    );
    expect(Some("take over and rename these"), SessionState::Idle, None, Route::DoTask("and rename these".into()));
    expect(Some("do this for me: tidy Downloads"), SessionState::Idle, None, Route::DoTask("tidy Downloads".into()));
    expect(Some("cancel"), SessionState::Idle, None, Route::Dismiss);
    expect(
        Some("show me how to share"),
        asking(),
        None,
        Route::AskInGuide { request: "show me how to share".into(), full: false },
    );
    expect(
        Some("show me everything"),
        asking(),
        None,
        Route::AskInGuide { request: "show me everything".into(), full: true },
    );
    expect(Some("take over"), asking(), None, Route::OfferTask("first".into()));
    expect(Some("do this for me: archive the report"), asking(), None, Route::OfferTask("archive the report".into()));
    expect(Some("and the second one?"), asking(), None, Route::Ask("and the second one?".into()));
    expect(Some("stop"), asking(), None, Route::Dismiss);
    expect(Some("make it blue"), executing(ExecutionLifecycle::Running), None, busy);
    expect(
        Some("make it blue"),
        executing(ExecutionLifecycle::Running),
        Some(TASK_ID),
        Route::Steer("make it blue".into()),
    );
    expect(
        Some("make it blue"),
        executing(ExecutionLifecycle::Paused),
        Some(TASK_ID),
        Route::Steer("make it blue".into()),
    );
    expect(Some("stop"), executing(ExecutionLifecycle::Running), Some(TASK_ID), Route::Dismiss);
    expect(Some("make it blue"), executing(ExecutionLifecycle::Verifying), Some(TASK_ID), locked);
    expect(Some("make it blue"), executing(ExecutionLifecycle::Running), Some(Uuid::new_v4()), moved());
    expect(Some("make it blue"), SessionState::Idle, Some(TASK_ID), moved());
}
